//! Modular SYLA runtime values, standard library modules, JSON engine, and capability sandbox.

use std::cell::RefCell;
use std::collections::{BTreeMap, HashSet, VecDeque};
use std::fmt;
use std::fs;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, Weak};
use std::thread::JoinHandle;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use syla_types::Capability;

pub mod ffi;

/// Runtime security policy governing capability checks during execution.
#[derive(Debug, Clone)]
pub struct RuntimePolicy {
    pub allowed: HashSet<Capability>,
    pub denied: HashSet<Capability>,
    pub cli_args: Vec<String>,
}

impl Default for RuntimePolicy {
    fn default() -> Self {
        Self {
            allowed: HashSet::from([Capability::Console]),
            denied: HashSet::new(),
            cli_args: Vec::new(),
        }
    }
}

impl RuntimePolicy {
    pub fn check(&self, cap: Capability) -> Result<(), String> {
        if self.denied.contains(&cap) {
            return Err(format!(
                "Security error [E0403]: Capability `{}` was explicitly denied by the runtime sandbox.",
                cap.canonical_name()
            ));
        }
        if !self.allowed.contains(&cap) {
            return Err(format!(
                "Security error [E0401]: Missing capability `{}` at runtime.",
                cap.canonical_name()
            ));
        }
        Ok(())
    }
}

pub const MAX_CHANNEL_CAPACITY: usize = 1_000_000;
pub const MAX_ACTIVE_TASKS: usize = 1024;

static ACTIVE_TASK_COUNT: AtomicUsize = AtomicUsize::new(0);

pub fn active_task_count() -> usize {
    ACTIVE_TASK_COUNT.load(Ordering::SeqCst)
}

/// RAII slot accounting active spawned OS threads against `MAX_ACTIVE_TASKS`.
pub struct ActiveTaskGuard {
    _private: (),
}

impl Drop for ActiveTaskGuard {
    fn drop(&mut self) {
        ACTIVE_TASK_COUNT.fetch_sub(1, Ordering::SeqCst);
    }
}

pub fn try_acquire_task_slot() -> Result<ActiveTaskGuard, String> {
    let mut cur = ACTIVE_TASK_COUNT.load(Ordering::SeqCst);
    loop {
        if cur >= MAX_ACTIVE_TASKS {
            return Err(format!(
                "Resource limit exceeded: active task count reached MAX_ACTIVE_TASKS ({})",
                MAX_ACTIVE_TASKS
            ));
        }
        match ACTIVE_TASK_COUNT.compare_exchange_weak(
            cur,
            cur + 1,
            Ordering::SeqCst,
            Ordering::SeqCst,
        ) {
            Ok(_) => return Ok(ActiveTaskGuard { _private: () }),
            Err(observed) => cur = observed,
        }
    }
}

thread_local! {
    static CURRENT_CANCEL_TOKEN: RefCell<Option<Arc<SylaCancelToken>>> = const { RefCell::new(None) };
}

pub fn current_cancel_token() -> Option<Arc<SylaCancelToken>> {
    CURRENT_CANCEL_TOKEN.with(|c| c.borrow().clone())
}

pub struct CancelScopeGuard {
    prev: Option<Arc<SylaCancelToken>>,
}

impl Drop for CancelScopeGuard {
    fn drop(&mut self) {
        let prev = self.prev.take();
        CURRENT_CANCEL_TOKEN.with(|c| {
            *c.borrow_mut() = prev;
        });
    }
}

pub fn enter_cancel_token(tok: Option<Arc<SylaCancelToken>>) -> CancelScopeGuard {
    let prev = CURRENT_CANCEL_TOKEN.with(|c| {
        let mut guard = c.borrow_mut();
        let old = guard.take();
        *guard = tok;
        old
    });
    CancelScopeGuard { prev }
}

thread_local! {
    static CURRENT_EXECUTOR: RefCell<Option<SylaFutureExecutor>> = const { RefCell::new(None) };
}

pub fn current_executor() -> Option<SylaFutureExecutor> {
    CURRENT_EXECUTOR.with(|e| e.borrow().clone())
}

pub struct ExecutorScopeGuard {
    prev: Option<SylaFutureExecutor>,
}

impl Drop for ExecutorScopeGuard {
    fn drop(&mut self) {
        let prev = self.prev.take();
        CURRENT_EXECUTOR.with(|e| {
            *e.borrow_mut() = prev;
        });
    }
}

pub fn enter_executor(exec: Option<SylaFutureExecutor>) -> ExecutorScopeGuard {
    let prev = CURRENT_EXECUTOR.with(|e| {
        let mut guard = e.borrow_mut();
        let old = guard.take();
        *guard = exec;
        old
    });
    ExecutorScopeGuard { prev }
}

/// Cooperative cancellation token supporting parent-to-child propagation and channel/async waiter wakeup.
#[derive(Debug)]
pub struct SylaCancelToken {
    cancelled: AtomicBool,
    waiters: Mutex<Vec<Weak<SylaChannel>>>,
    async_waiters: Mutex<Vec<SylaWaker>>,
    children: Mutex<Vec<Weak<SylaCancelToken>>>,
}

impl SylaCancelToken {
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            cancelled: AtomicBool::new(false),
            waiters: Mutex::new(Vec::new()),
            async_waiters: Mutex::new(Vec::new()),
            children: Mutex::new(Vec::new()),
        })
    }

    pub fn child(self: &Arc<Self>) -> Arc<Self> {
        let ch = Arc::new(Self {
            cancelled: AtomicBool::new(self.is_cancelled()),
            waiters: Mutex::new(Vec::new()),
            async_waiters: Mutex::new(Vec::new()),
            children: Mutex::new(Vec::new()),
        });
        let mut kids = self.children.lock().unwrap();
        kids.retain(|w| w.strong_count() > 0);
        kids.push(Arc::downgrade(&ch));
        if self.is_cancelled() {
            ch.cancelled.store(true, Ordering::SeqCst);
        }
        ch
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::SeqCst)
    }

    pub fn register_channel(&self, ch: &Arc<SylaChannel>) {
        let mut w = self.waiters.lock().unwrap();
        w.retain(|weak| weak.strong_count() > 0);
        let ptr = Arc::as_ptr(ch);
        if !w.iter().any(|existing| existing.as_ptr() == ptr) {
            w.push(Arc::downgrade(ch));
        }
    }

    pub fn register_waker(&self, waker: &SylaWaker) {
        if self.is_cancelled() {
            waker.wake();
            return;
        }
        let mut aw = self.async_waiters.lock().unwrap();
        aw.retain(|w| !w.is_expired());
        if !aw.iter().any(|existing| existing.same_target(waker)) {
            aw.push(waker.clone());
        }
        if self.is_cancelled() {
            let drained = std::mem::take(&mut *aw);
            drop(aw);
            for w in drained {
                w.wake();
            }
        }
    }

    pub fn cancel(&self) -> bool {
        let was = self.cancelled.swap(true, Ordering::SeqCst);
        let channels = {
            let mut w = self.waiters.lock().unwrap();
            let live: Vec<Arc<SylaChannel>> = w.iter().filter_map(|x| x.upgrade()).collect();
            w.retain(|x| x.strong_count() > 0);
            live
        };
        for ch in channels {
            ch.notify_all();
        }
        let wakers = {
            let mut aw = self.async_waiters.lock().unwrap();
            std::mem::take(&mut *aw)
        };
        for w in wakers {
            w.wake();
        }
        let kids = {
            let mut c = self.children.lock().unwrap();
            let live: Vec<Arc<SylaCancelToken>> = c.iter().filter_map(|x| x.upgrade()).collect();
            c.retain(|x| x.strong_count() > 0);
            live
        };
        for child in kids {
            child.cancel();
        }
        !was
    }
}

/// Structured lexical task scope bounding child task lifetimes and propagating failures.
#[derive(Debug)]
pub struct SylaTaskScope {
    pub token: Arc<SylaCancelToken>,
    pub active: AtomicBool,
    pub children: Mutex<Vec<TaskHandle>>,
    pub first_error: Mutex<Option<String>>,
    pub in_flight: AtomicUsize,
    pub max_tasks: Option<usize>,
}

impl SylaTaskScope {
    pub fn new(max_tasks: Option<i64>) -> Result<Arc<Self>, String> {
        let limit = match max_tasks {
            Some(m) => {
                if m < 1 || m as u64 > MAX_ACTIVE_TASKS as u64 {
                    return Err(format!(
                        "TaskScope::run_limited max_tasks must be between 1 and {}, got {}",
                        MAX_ACTIVE_TASKS, m
                    ));
                }
                Some(m as usize)
            }
            None => None,
        };
        let parent_tok = current_cancel_token()
            .map(|p| p.child())
            .unwrap_or_else(SylaCancelToken::new);
        Ok(Arc::new(Self {
            token: parent_tok,
            active: AtomicBool::new(true),
            children: Mutex::new(Vec::new()),
            first_error: Mutex::new(None),
            in_flight: AtomicUsize::new(0),
            max_tasks: limit,
        }))
    }

    pub fn acquire_child_slot(&self) -> Result<(), String> {
        if !self.active.load(Ordering::SeqCst) {
            return Err("TaskScope expired: cannot spawn after scope exit".to_string());
        }
        if let Some(limit) = self.max_tasks {
            let mut cur = self.in_flight.load(Ordering::SeqCst);
            loop {
                if cur >= limit {
                    return Err(format!(
                        "Resource limit exceeded: scope active task count reached limit ({})",
                        limit
                    ));
                }
                match self.in_flight.compare_exchange_weak(
                    cur,
                    cur + 1,
                    Ordering::SeqCst,
                    Ordering::SeqCst,
                ) {
                    Ok(_) => return Ok(()),
                    Err(obs) => cur = obs,
                }
            }
        } else {
            self.in_flight.fetch_add(1, Ordering::SeqCst);
            Ok(())
        }
    }

    pub fn release_child_slot(&self) {
        self.in_flight.fetch_sub(1, Ordering::SeqCst);
    }

    pub fn record_error(&self, err: String) {
        let mut g = self.first_error.lock().unwrap();
        if g.is_none() {
            *g = Some(err);
        }
        self.token.cancel();
    }
}

#[derive(Debug)]
pub struct SylaWakerInner {
    wake_count: AtomicUsize,
    target: Option<(Weak<SylaExecutorInner>, usize)>,
}

pub type SylaWaker = Arc<SylaWakerInner>;

impl SylaWakerInner {
    pub fn noop() -> SylaWaker {
        Arc::new(Self {
            wake_count: AtomicUsize::new(0),
            target: None,
        })
    }

    pub fn for_task(exec: &Arc<SylaExecutorInner>, task_id: usize) -> SylaWaker {
        Arc::new(Self {
            wake_count: AtomicUsize::new(0),
            target: Some((Arc::downgrade(exec), task_id)),
        })
    }

    pub fn wake(&self) {
        let _ = self.wake_notifying();
    }

    pub fn wake_notifying(&self) -> bool {
        self.wake_count.fetch_add(1, Ordering::SeqCst);
        if let Some((weak_exec, task_id)) = &self.target {
            if let Some(exec) = weak_exec.upgrade() {
                return exec.wake_task(*task_id);
            }
            return false;
        }
        true
    }

    pub fn wake_count(&self) -> usize {
        self.wake_count.load(Ordering::SeqCst)
    }

    pub fn is_expired(&self) -> bool {
        matches!(&self.target, Some((weak_exec, _)) if weak_exec.strong_count() == 0)
    }

    pub fn same_target(&self, other: &Self) -> bool {
        match (&self.target, &other.target) {
            (Some((e1, t1)), Some((e2, t2))) => t1 == t2 && Weak::ptr_eq(e1, e2),
            (None, None) => std::ptr::eq(self, other),
            _ => false,
        }
    }
}

#[derive(Debug, Default)]
pub struct SpawnSlot {
    pub result: Option<Result<Value, String>>,
    pub join_waker: Option<SylaWaker>,
}

#[derive(Debug)]
pub struct ExecTask {
    pub future: Arc<SylaFuture>,
    pub in_ready_queue: bool,
    pub slot: Arc<Mutex<SpawnSlot>>,
}

#[derive(Debug, Default)]
pub struct ExecutorState {
    pub tasks: BTreeMap<usize, ExecTask>,
    pub ready_queue: VecDeque<usize>,
    pub next_task_id: usize,
}

#[derive(Debug)]
pub struct SylaExecutorInner {
    pub state: Mutex<ExecutorState>,
    pub cv: Condvar,
}

pub type SylaFutureExecutor = Arc<SylaExecutorInner>;

impl SylaExecutorInner {
    pub fn new() -> SylaFutureExecutor {
        Arc::new(Self {
            state: Mutex::new(ExecutorState::default()),
            cv: Condvar::new(),
        })
    }

    pub fn spawn_future(self: &Arc<Self>, fut: Arc<SylaFuture>) -> Arc<SylaFuture> {
        self.spawn_future_with_slot(fut).0
    }

    pub fn spawn_future_with_slot(
        self: &Arc<Self>,
        fut: Arc<SylaFuture>,
    ) -> (Arc<SylaFuture>, Arc<Mutex<SpawnSlot>>) {
        let slot = Arc::new(Mutex::new(SpawnSlot::default()));
        let mut st = self.state.lock().unwrap();
        let task_id = st.next_task_id;
        st.next_task_id += 1;
        st.tasks.insert(
            task_id,
            ExecTask {
                future: fut,
                in_ready_queue: true,
                slot: slot.clone(),
            },
        );
        st.ready_queue.push_back(task_id);
        self.cv.notify_all();
        let join = SylaFuture::new(FutureKind::JoinTask {
            exec: Arc::downgrade(self),
            task_id,
            slot: slot.clone(),
        });
        (join, slot)
    }

    pub fn wake_task(&self, task_id: usize) -> bool {
        let mut st = self.state.lock().unwrap();
        if let Some(task) = st.tasks.get_mut(&task_id) {
            if task.future.is_cancelled() || task.future.is_completed() {
                return false;
            }
            if !task.in_ready_queue {
                task.in_ready_queue = true;
                st.ready_queue.push_back(task_id);
                self.cv.notify_all();
            }
            return true;
        }
        false
    }

    pub fn pending_count(&self) -> usize {
        self.state.lock().unwrap().tasks.len()
    }

    pub fn ready_count(&self) -> usize {
        self.state.lock().unwrap().ready_queue.len()
    }
}

#[derive(Debug)]
pub enum FutureKind {
    StateMachine {
        poll_fn: String,
        captures: Vec<Value>,
        state: Value,
    },
    YieldNow {
        yielded: bool,
    },
    ReadyVal {
        val: Option<Value>,
    },
    CustomPoll {
        closure: Value,
    },
    ChannelRecv {
        ch: Arc<SylaChannel>,
    },
    ChannelSend {
        ch: Arc<SylaChannel>,
        val: Option<Value>,
    },
    CancelWait {
        token: Arc<SylaCancelToken>,
    },
    WithCancel {
        inner: Arc<SylaFuture>,
        token: Arc<SylaCancelToken>,
    },
    JoinPair {
        a: Arc<SylaFuture>,
        b: Arc<SylaFuture>,
        res_a: Option<Value>,
        res_b: Option<Value>,
    },
    JoinAll {
        futs: Vec<Arc<SylaFuture>>,
        results: Vec<Option<Value>>,
    },
    SelectPair {
        a: Arc<SylaFuture>,
        b: Arc<SylaFuture>,
    },
    JoinTask {
        exec: Weak<SylaExecutorInner>,
        task_id: usize,
        slot: Arc<Mutex<SpawnSlot>>,
    },
}

#[derive(Debug)]
pub struct SylaFuture {
    pub cancelled: AtomicBool,
    pub completed: AtomicBool,
    pub kind: Mutex<FutureKind>,
}

impl SylaFuture {
    pub fn new(kind: FutureKind) -> Arc<Self> {
        Arc::new(Self {
            cancelled: AtomicBool::new(false),
            completed: AtomicBool::new(false),
            kind: Mutex::new(kind),
        })
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::SeqCst)
    }

    pub fn is_completed(&self) -> bool {
        self.completed.load(Ordering::SeqCst)
    }
}

#[derive(Debug)]
struct ChannelState {
    queue: VecDeque<Value>,
    cap: Option<usize>,
    closed: bool,
    async_recv_waiters: VecDeque<SylaWaker>,
    async_send_waiters: VecDeque<SylaWaker>,
}

pub enum PollSendResult {
    Sent,
    Closed,
    Full(Value),
}

fn wake_one_from(state: &Mutex<ChannelState>, recv: bool) {
    loop {
        let waiter = {
            let mut st = state.lock().unwrap();
            let q = if recv {
                &mut st.async_recv_waiters
            } else {
                &mut st.async_send_waiters
            };
            q.pop_front()
        };
        let Some(w) = waiter else {
            break;
        };
        if w.wake_notifying() {
            break;
        }
    }
}

fn push_waiter_unique(queue: &mut VecDeque<SylaWaker>, waker: &SylaWaker) {
    queue.retain(|w| !w.is_expired());
    if !queue.iter().any(|existing| existing.same_target(waker)) {
        queue.push_back(waker.clone());
    }
}

/// Bounded and closeable FIFO channel shared safely across concurrent tasks.
#[derive(Debug)]
pub struct SylaChannel {
    state: Mutex<ChannelState>,
    not_empty: Condvar,
    not_full: Condvar,
}

impl SylaChannel {
    pub fn new_unbounded() -> Arc<Self> {
        Arc::new(Self {
            state: Mutex::new(ChannelState {
                queue: VecDeque::new(),
                cap: None,
                closed: false,
                async_recv_waiters: VecDeque::new(),
                async_send_waiters: VecDeque::new(),
            }),
            not_empty: Condvar::new(),
            not_full: Condvar::new(),
        })
    }

    pub fn new_bounded(cap: i64) -> Result<Arc<Self>, String> {
        if cap < 1 || cap as u64 > MAX_CHANNEL_CAPACITY as u64 {
            return Err(format!(
                "Channel::bounded capacity must be between 1 and {}, got {}",
                MAX_CHANNEL_CAPACITY, cap
            ));
        }
        let cap = cap as usize;
        Ok(Arc::new(Self {
            state: Mutex::new(ChannelState {
                queue: VecDeque::with_capacity(cap.min(64)),
                cap: Some(cap),
                closed: false,
                async_recv_waiters: VecDeque::new(),
                async_send_waiters: VecDeque::new(),
            }),
            not_empty: Condvar::new(),
            not_full: Condvar::new(),
        }))
    }

    pub fn notify_all(&self) {
        let (rw, sw) = {
            let mut st = self.state.lock().unwrap();
            self.not_empty.notify_all();
            self.not_full.notify_all();
            (
                std::mem::take(&mut st.async_recv_waiters),
                std::mem::take(&mut st.async_send_waiters),
            )
        };
        for w in rw.into_iter().chain(sw) {
            w.wake();
        }
    }

    fn wait_cancelled(self: &Arc<Self>) -> bool {
        if let Some(tok) = current_cancel_token() {
            if tok.is_cancelled() {
                return true;
            }
            tok.register_channel(self);
            return tok.is_cancelled();
        }
        false
    }

    pub fn try_poll_recv(&self, waker: &SylaWaker) -> Result<Option<Value>, String> {
        let val = {
            let mut st = self.state.lock().unwrap();
            if let Some(v) = st.queue.pop_front() {
                self.not_full.notify_one();
                Some(v)
            } else if st.closed {
                return Err("Channel closed".to_string());
            } else {
                push_waiter_unique(&mut st.async_recv_waiters, waker);
                return Ok(None);
            }
        };
        wake_one_from(&self.state, false);
        Ok(val)
    }

    pub fn try_poll_send(&self, val: Value, waker: &SylaWaker) -> PollSendResult {
        {
            let mut st = self.state.lock().unwrap();
            if st.closed {
                return PollSendResult::Closed;
            }
            if st.cap.is_none_or(|c| st.queue.len() < c) {
                st.queue.push_back(val);
                self.not_empty.notify_one();
            } else {
                push_waiter_unique(&mut st.async_send_waiters, waker);
                return PollSendResult::Full(val);
            }
        }
        wake_one_from(&self.state, true);
        PollSendResult::Sent
    }

    pub fn send(self: &Arc<Self>, val: Value) -> Result<(), String> {
        let mut st = self.state.lock().unwrap();
        loop {
            if st.closed {
                return Err("Channel send failed: channel is closed".to_string());
            }
            if st.cap.is_none_or(|c| st.queue.len() < c) {
                st.queue.push_back(val);
                self.not_empty.notify_one();
                drop(st);
                wake_one_from(&self.state, true);
                return Ok(());
            }
            if self.wait_cancelled() {
                return Err("Channel send cancelled".to_string());
            }
            st = self.not_full.wait(st).unwrap();
        }
    }

    pub fn send_result(self: &Arc<Self>, val: Value) -> Value {
        let mut st = self.state.lock().unwrap();
        loop {
            if st.closed {
                return make_err("Channel closed");
            }
            if st.cap.is_none_or(|c| st.queue.len() < c) {
                st.queue.push_back(val);
                self.not_empty.notify_one();
                drop(st);
                wake_one_from(&self.state, true);
                return make_ok(Value::Unit);
            }
            if self.wait_cancelled() {
                return make_err("Cancelled");
            }
            st = self.not_full.wait(st).unwrap();
        }
    }

    pub fn try_send(&self, val: Value) -> Value {
        {
            let mut st = self.state.lock().unwrap();
            if st.closed {
                return make_err("Channel closed");
            }
            if st.cap.is_some_and(|c| st.queue.len() >= c) {
                return make_err("Channel full");
            }
            st.queue.push_back(val);
            self.not_empty.notify_one();
        }
        wake_one_from(&self.state, true);
        make_ok(Value::Unit)
    }

    pub fn recv(self: &Arc<Self>) -> Result<Value, String> {
        let mut st = self.state.lock().unwrap();
        loop {
            if let Some(v) = st.queue.pop_front() {
                self.not_full.notify_one();
                drop(st);
                wake_one_from(&self.state, false);
                return Ok(v);
            }
            if st.closed {
                return Err("Channel recv failed: channel is closed".to_string());
            }
            if self.wait_cancelled() {
                return Err("Channel recv cancelled".to_string());
            }
            st = self.not_empty.wait(st).unwrap();
        }
    }

    pub fn recv_result(self: &Arc<Self>) -> Value {
        let mut st = self.state.lock().unwrap();
        loop {
            if let Some(v) = st.queue.pop_front() {
                self.not_full.notify_one();
                drop(st);
                wake_one_from(&self.state, false);
                return make_ok(v);
            }
            if st.closed {
                return make_err("Channel closed");
            }
            if self.wait_cancelled() {
                return make_err("Cancelled");
            }
            st = self.not_empty.wait(st).unwrap();
        }
    }

    pub fn try_recv(&self) -> Value {
        let v = {
            let mut st = self.state.lock().unwrap();
            if let Some(v) = st.queue.pop_front() {
                self.not_full.notify_one();
                Some(v)
            } else if st.closed {
                return make_err("Channel closed");
            } else {
                return make_ok(make_none());
            }
        };
        wake_one_from(&self.state, false);
        make_ok(make_some(v.unwrap()))
    }

    pub fn close(&self) -> bool {
        let (changed, rw, sw) = {
            let mut st = self.state.lock().unwrap();
            let changed = !st.closed;
            st.closed = true;
            self.not_empty.notify_all();
            self.not_full.notify_all();
            (
                changed,
                std::mem::take(&mut st.async_recv_waiters),
                std::mem::take(&mut st.async_send_waiters),
            )
        };
        for w in rw.into_iter().chain(sw) {
            w.wake();
        }
        changed
    }

    pub fn is_closed(&self) -> bool {
        self.state.lock().unwrap().closed
    }

    pub fn len(&self) -> i64 {
        self.state.lock().unwrap().queue.len() as i64
    }

    pub fn is_empty(&self) -> bool {
        self.state.lock().unwrap().queue.is_empty()
    }

    pub fn capacity(&self) -> Option<i64> {
        self.state.lock().unwrap().cap.map(|c| c as i64)
    }

    pub fn dispatch_method(self: &Arc<Self>, method: &str, args: &[Value]) -> Result<Value, String> {
        match method {
            "send" => {
                self.send(args[0].clone())?;
                Ok(Value::Unit)
            }
            "try_send" => Ok(self.try_send(args[0].clone())),
            "send_result" => Ok(self.send_result(args[0].clone())),
            "recv" => self.recv(),
            "recv_result" => Ok(self.recv_result()),
            "try_recv" => Ok(self.try_recv()),
            "recv_async" => Ok(Value::Future(SylaFuture::new(FutureKind::ChannelRecv {
                ch: self.clone(),
            }))),
            "send_async" => Ok(Value::Future(SylaFuture::new(FutureKind::ChannelSend {
                ch: self.clone(),
                val: Some(args[0].clone()),
            }))),
            "close" => Ok(Value::Bool(self.close())),
            "is_closed" => Ok(Value::Bool(self.is_closed())),
            "len" => Ok(Value::Int(self.len())),
            "is_empty" => Ok(Value::Bool(self.is_empty())),
            "capacity" => Ok(match self.capacity() {
                Some(c) => make_some(Value::Int(c)),
                None => make_none(),
            }),
            _ => Err(format!("Unknown Channel method `{}`", method)),
        }
    }
}

pub type TaskHandle = Arc<Mutex<Option<JoinHandle<Result<Value, String>>>>>;
pub type ChannelHandle = Arc<SylaChannel>;

/// Thread-safe dynamic representation of SYLA runtime values.
#[derive(Clone)]
pub enum Value {
    Int(i64),
    Float(f64),
    Bool(bool),
    Char(char),
    String(String),
    /// A binary byte sequence. Preserves NUL, high bytes, and invalid UTF-8.
    Bytes(Vec<u8>),
    Unit,
    List(Arc<Mutex<Vec<Value>>>),
    Map(Arc<Mutex<BTreeMap<String, Value>>>),
    Set(Arc<Mutex<Vec<Value>>>),
    Tuple(Vec<Value>),
    Record {
        type_name: String,
        fields: Arc<Mutex<BTreeMap<String, Value>>>,
    },
    Variant {
        choice: String,
        variant: String,
        payload: Vec<Value>,
    },
    Closure {
        fn_name: String,
        captures: Vec<Value>,
    },
    Task(TaskHandle),
    Channel(ChannelHandle),
    TaskScope(Arc<SylaTaskScope>),
    CancelToken(Arc<SylaCancelToken>),
    /// An opaque reactive signal identifier owned by the VM reactive graph.
    Signal(u64),
    /// Cooperative async computation yielding a value of type `T`.
    Future(Arc<SylaFuture>),
    /// Single-threaded cooperative async executor handle.
    FutureExecutor(SylaFutureExecutor),
    /// Wakeup handle passed into `Future::poll`.
    Waker(SylaWaker),
    /// Borrowed wrapper referencing an underlying value cleanly.
    Ref {
        mutable: bool,
        inner: Arc<Mutex<Value>>,
    },
}

impl fmt::Debug for Value {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.display_str())
    }
}

impl PartialEq for Value {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Value::Int(a), Value::Int(b)) => a == b,
            (Value::Float(a), Value::Float(b)) => a == b,
            (Value::Bool(a), Value::Bool(b)) => a == b,
            (Value::Char(a), Value::Char(b)) => a == b,
            (Value::String(a), Value::String(b)) => a == b,
            (Value::Bytes(a), Value::Bytes(b)) => a == b,
            (Value::Unit, Value::Unit) => true,
            (Value::Tuple(a), Value::Tuple(b)) => a == b,
            (Value::List(a), Value::List(b)) => Arc::ptr_eq(a, b) || *a.lock().unwrap() == *b.lock().unwrap(),
            (Value::Map(a), Value::Map(b)) => Arc::ptr_eq(a, b) || *a.lock().unwrap() == *b.lock().unwrap(),
            (Value::Set(a), Value::Set(b)) => Arc::ptr_eq(a, b) || *a.lock().unwrap() == *b.lock().unwrap(),
            (
                Value::Record { type_name: t1, fields: f1 },
                Value::Record { type_name: t2, fields: f2 },
            ) => t1 == t2 && (Arc::ptr_eq(f1, f2) || *f1.lock().unwrap() == *f2.lock().unwrap()),
            (
                Value::Variant { choice: c1, variant: v1, payload: p1 },
                Value::Variant { choice: c2, variant: v2, payload: p2 },
            ) => c1 == c2 && v1 == v2 && p1 == p2,
            _ => false,
        }
    }
}

impl Value {
    pub fn deep_clone(&self) -> Value {
        match self {
            Value::List(l) => {
                let items: Vec<Value> = l.lock().unwrap().iter().map(|v| v.deep_clone()).collect();
                Value::List(Arc::new(Mutex::new(items)))
            }
            Value::Map(m) => {
                let map: BTreeMap<String, Value> = m
                    .lock()
                    .unwrap()
                    .iter()
                    .map(|(k, v)| (k.clone(), v.deep_clone()))
                    .collect();
                Value::Map(Arc::new(Mutex::new(map)))
            }
            Value::Set(s) => {
                let items: Vec<Value> = s.lock().unwrap().iter().map(|v| v.deep_clone()).collect();
                Value::Set(Arc::new(Mutex::new(items)))
            }
            Value::Tuple(items) => Value::Tuple(items.iter().map(|v| v.deep_clone()).collect()),
            Value::Variant { choice, variant, payload } => Value::Variant {
                choice: choice.clone(),
                variant: variant.clone(),
                payload: payload.iter().map(|v| v.deep_clone()).collect(),
            },
            Value::Record { type_name, fields } => {
                let f: BTreeMap<String, Value> = fields
                    .lock()
                    .unwrap()
                    .iter()
                    .map(|(k, v)| (k.clone(), v.deep_clone()))
                    .collect();
                Value::Record {
                    type_name: type_name.clone(),
                    fields: Arc::new(Mutex::new(f)),
                }
            }
            Value::Ref { inner, .. } => inner.lock().unwrap().deep_clone(),
            other => other.clone(),
        }
    }

    pub fn deref_inner(&self) -> Value {
        match self {
            Value::Ref { inner, .. } => inner.lock().unwrap().deref_inner(),
            other => other.clone(),
        }
    }

    pub fn display_str(&self) -> String {
        match self {
            Value::Int(i) => i.to_string(),
            Value::Float(fl) => {
                if fl.fract() == 0.0 && fl.is_finite() {
                    format!("{:.1}", fl)
                } else {
                    fl.to_string()
                }
            }
            Value::Bool(b) => b.to_string(),
            Value::Char(c) => c.to_string(),
            Value::String(s) => s.clone(),
            Value::Bytes(b) => format!("<Bytes {}>", b.len()),
            Value::Unit => "nothing".to_string(),
            Value::List(items) => {
                let guard = items.lock().unwrap();
                let parts: Vec<String> = guard.iter().map(|v| v.debug_item_str()).collect();
                format!("[{}]", parts.join(", "))
            }
            Value::Map(map) => {
                let guard = map.lock().unwrap();
                let parts: Vec<String> = guard
                    .iter()
                    .map(|(k, v)| format!("{:?}: {}", k, v.debug_item_str()))
                    .collect();
                format!("{{{}}}", parts.join(", "))
            }
            Value::Set(set) => {
                let guard = set.lock().unwrap();
                let parts: Vec<String> = guard.iter().map(|v| v.debug_item_str()).collect();
                format!("Set {{{}}}", parts.join(", "))
            }
            Value::Tuple(items) => {
                let parts: Vec<String> = items.iter().map(|v| v.debug_item_str()).collect();
                format!("({})", parts.join(", "))
            }
            Value::Record { type_name, fields } => {
                let guard = fields.lock().unwrap();
                let parts: Vec<String> = guard
                    .iter()
                    .map(|(k, v)| format!("{}: {}", k, v.debug_item_str()))
                    .collect();
                format!("{} {{ {} }}", type_name, parts.join(", "))
            }
            Value::Variant {
                variant, payload, ..
            } => {
                if payload.is_empty() {
                    variant.clone()
                } else {
                    let parts: Vec<String> = payload.iter().map(|v| v.debug_item_str()).collect();
                    format!("{}({})", variant, parts.join(", "))
                }
            }
            Value::Closure { fn_name, .. } => format!("<fn {}>", fn_name),
            Value::Task(_) => "<Task>".to_string(),
            Value::Channel(_) => "<Channel>".to_string(),
            Value::TaskScope(_) => "<TaskScope>".to_string(),
            Value::CancelToken(_) => "<CancellationToken>".to_string(),
            Value::Signal(_) => "<Signal>".to_string(),
            Value::Future(_) => "<Future>".to_string(),
            Value::FutureExecutor(_) => "<FutureExecutor>".to_string(),
            Value::Waker(_) => "<Waker>".to_string(),
            Value::Ref { inner, .. } => inner.lock().unwrap().display_str(),
        }
    }

    fn debug_item_str(&self) -> String {
        match self {
            Value::String(s) => format!("{:?}", s),
            Value::Char(c) => format!("{:?}", c),
            other => other.display_str(),
        }
    }

    pub fn type_name(&self) -> &'static str {
        match self {
            Value::Int(_) => "Integer",
            Value::Float(_) => "Float",
            Value::Bool(_) => "Boolean",
            Value::Char(_) => "Character",
            Value::String(_) => "String",
            Value::Bytes(_) => "Bytes",
            Value::Unit => "Unit",
            Value::List(_) => "List",
            Value::Map(_) => "Map",
            Value::Set(_) => "Set",
            Value::Tuple(_) => "Tuple",
            Value::Record { .. } => "Record",
            Value::Variant { .. } => "Choice",
            Value::Closure { .. } => "Function",
            Value::Task(_) => "Task",
            Value::Channel(_) => "Channel",
            Value::TaskScope(_) => "TaskScope",
            Value::CancelToken(_) => "CancellationToken",
            Value::Signal(_) => "Signal",
            Value::Future(_) => "Future",
            Value::FutureExecutor(_) => "FutureExecutor",
            Value::Waker(_) => "Waker",
            Value::Ref { .. } => "Reference",
        }
    }

    pub fn map_key_str(&self) -> Result<String, String> {
        match self.deref_inner() {
            Value::String(s) => Ok(s),
            Value::Int(i) => Ok(i.to_string()),
            Value::Char(c) => Ok(c.to_string()),
            Value::Bool(b) => Ok(b.to_string()),
            other => Err(format!("Unsupported map key type `{}`", other.type_name())),
        }
    }
}

pub fn make_ok(v: Value) -> Value {
    Value::Variant {
        choice: "Result".into(),
        variant: "Ok".into(),
        payload: vec![v],
    }
}

pub fn make_err(msg: impl Into<String>) -> Value {
    Value::Variant {
        choice: "Result".into(),
        variant: "Err".into(),
        payload: vec![Value::String(msg.into())],
    }
}

pub fn make_some(v: Value) -> Value {
    Value::Variant {
        choice: "Option".into(),
        variant: "Some".into(),
        payload: vec![v],
    }
}

pub fn make_none() -> Value {
    Value::Variant {
        choice: "Option".into(),
        variant: "None".into(),
        payload: vec![],
    }
}

pub fn make_poll_ready(v: Value) -> Value {
    Value::Variant {
        choice: "Poll".into(),
        variant: "Ready".into(),
        payload: vec![v],
    }
}

pub fn make_poll_pending() -> Value {
    Value::Variant {
        choice: "Poll".into(),
        variant: "Pending".into(),
        payload: vec![],
    }
}

pub fn make_set() -> Value {
    Value::Set(Arc::new(Mutex::new(Vec::new())))
}

pub fn set_insert_val(set: &Arc<Mutex<Vec<Value>>>, val: Value) -> bool {
    let item = val.deref_inner();
    let mut guard = set.lock().unwrap();
    match guard.binary_search_by(|x| cmp_values_total(x, &item)) {
        Ok(_) => false,
        Err(idx) => {
            guard.insert(idx, item);
            true
        }
    }
}

pub fn set_contains_val(set: &Arc<Mutex<Vec<Value>>>, val: &Value) -> bool {
    let item = val.deref_inner();
    let guard = set.lock().unwrap();
    guard.binary_search_by(|x| cmp_values_total(x, &item)).is_ok()
}

pub fn set_remove_val(set: &Arc<Mutex<Vec<Value>>>, val: &Value) -> bool {
    let item = val.deref_inner();
    let mut guard = set.lock().unwrap();
    match guard.binary_search_by(|x| cmp_values_total(x, &item)) {
        Ok(idx) => {
            guard.remove(idx);
            true
        }
        Err(_) => false,
    }
}

pub fn set_to_list_val(set: &Arc<Mutex<Vec<Value>>>) -> Value {
    let items = set.lock().unwrap().clone();
    Value::List(Arc::new(Mutex::new(items)))
}

pub fn set_union_val(a: &Arc<Mutex<Vec<Value>>>, b: &Arc<Mutex<Vec<Value>>>) -> Value {
    if Arc::ptr_eq(a, b) {
        return Value::Set(Arc::new(Mutex::new(a.lock().unwrap().clone())));
    }
    let ga = a.lock().unwrap();
    let gb = b.lock().unwrap();
    let mut out = Vec::with_capacity(ga.len() + gb.len());
    let (mut i, mut j) = (0, 0);
    while i < ga.len() && j < gb.len() {
        match cmp_values_total(&ga[i], &gb[j]) {
            std::cmp::Ordering::Less => {
                out.push(ga[i].clone());
                i += 1;
            }
            std::cmp::Ordering::Greater => {
                out.push(gb[j].clone());
                j += 1;
            }
            std::cmp::Ordering::Equal => {
                out.push(ga[i].clone());
                i += 1;
                j += 1;
            }
        }
    }
    out.extend(ga[i..].iter().cloned());
    out.extend(gb[j..].iter().cloned());
    Value::Set(Arc::new(Mutex::new(out)))
}

pub fn set_intersection_val(a: &Arc<Mutex<Vec<Value>>>, b: &Arc<Mutex<Vec<Value>>>) -> Value {
    if Arc::ptr_eq(a, b) {
        return Value::Set(Arc::new(Mutex::new(a.lock().unwrap().clone())));
    }
    let ga = a.lock().unwrap();
    let gb = b.lock().unwrap();
    let mut out = Vec::new();
    let (mut i, mut j) = (0, 0);
    while i < ga.len() && j < gb.len() {
        match cmp_values_total(&ga[i], &gb[j]) {
            std::cmp::Ordering::Less => i += 1,
            std::cmp::Ordering::Greater => j += 1,
            std::cmp::Ordering::Equal => {
                out.push(ga[i].clone());
                i += 1;
                j += 1;
            }
        }
    }
    Value::Set(Arc::new(Mutex::new(out)))
}

/// Evaluates a standard-library or prelude builtin function call.
pub fn call_builtin(
    name: &str,
    args: Vec<Value>,
    policy: &RuntimePolicy,
) -> Result<Value, String> {
    let deref = |i: usize| args[i].deref_inner();
    match name {
        "len" | "text::len" => match deref(0) {
            Value::String(s) => Ok(Value::Int(s.chars().count() as i64)),
            Value::List(l) => Ok(Value::Int(l.lock().unwrap().len() as i64)),
            Value::Map(m) => Ok(Value::Int(m.lock().unwrap().len() as i64)),
            Value::Set(s) => Ok(Value::Int(s.lock().unwrap().len() as i64)),
            Value::Channel(c) => Ok(Value::Int(c.len())),
            other => Err(format!("`len` not supported for `{}`", other.type_name())),
        },
        "Set::new" | "collections::set_new" => Ok(make_set()),
        "Map::new" | "collections::map_new" => Ok(Value::Map(Arc::new(Mutex::new(BTreeMap::new())))),
        "str" | "to_string" => Ok(Value::String(args[0].display_str())),
        "to_int" => match deref(0) {
            Value::Int(i) => Ok(Value::Int(i)),
            Value::Float(f) => {
                // Must match `syla_vm::eval_cast`, the native/WASM cast runtime and the
                // C99 emitter: NaN and values outside the i64 range are a runtime error
                // rather than a saturating machine cast.
                if !f.is_finite() || f < -9223372036854775808.0 || f >= 9223372036854775808.0 {
                    Err("Runtime error: cannot convert NaN or out-of-range Float to Integer".into())
                } else {
                    Ok(Value::Int(f as i64))
                }
            }
            Value::Bool(b) => Ok(Value::Int(if b { 1 } else { 0 })),
            Value::Char(c) => Ok(Value::Int(c as i64)),
            Value::String(s) => s
                .trim()
                .parse::<i64>()
                .map(Value::Int)
                .map_err(|e| format!("Invalid integer conversion: {}", e)),
            other => Err(format!("Cannot convert `{}` to Integer", other.type_name())),
        },
        "to_float" => match deref(0) {
            Value::Float(f) => Ok(Value::Float(f)),
            Value::Int(i) => Ok(Value::Float(i as f64)),
            Value::String(s) => s
                .trim()
                .parse::<f64>()
                .map(Value::Float)
                .map_err(|e| format!("Invalid float conversion: {}", e)),
            other => Err(format!("Cannot convert `{}` to Float", other.type_name())),
        },
        "parse_int" | "text::parse_int" => match deref(0) {
            Value::String(s) => match s.trim().parse::<i64>() {
                Ok(n) => Ok(make_ok(Value::Int(n))),
                Err(e) => Ok(make_err(format!("Failed to parse integer '{}': {}", s, e))),
            },
            other => Err(format!("`parse_int` expects String, got `{}`", other.type_name())),
        },
        "parse_float" => match deref(0) {
            Value::String(s) => match s.trim().parse::<f64>() {
                Ok(n) => Ok(make_ok(Value::Float(n))),
                Err(e) => Ok(make_err(format!("Failed to parse float '{}': {}", s, e))),
            },
            other => Err(format!("`parse_float` expects String, got `{}`", other.type_name())),
        },
        "range" => match (deref(0), deref(1)) {
            (Value::Int(s), Value::Int(e)) => {
                let items: Vec<Value> = (s..e).map(Value::Int).collect();
                Ok(Value::List(Arc::new(Mutex::new(items))))
            }
            _ => Err("`range` expects two Integer arguments".into()),
        },
        "type_of" => Ok(Value::String(args[0].type_name().to_string())),
        "channel" | "Channel::new" => {
            if policy.denied.contains(&Capability::Concurrency) {
                return Err(
                    "Security error [E0403]: Capability `Concurrency` was explicitly denied by the runtime sandbox."
                        .into(),
                );
            }
            Ok(Value::Channel(SylaChannel::new_unbounded()))
        }
        "Channel::bounded" => {
            if policy.denied.contains(&Capability::Concurrency) {
                return Err(
                    "Security error [E0403]: Capability `Concurrency` was explicitly denied by the runtime sandbox."
                        .into(),
                );
            }
            let cap = as_int(&deref(0))?;
            Ok(Value::Channel(SylaChannel::new_bounded(cap)?))
        }
        "CancellationToken::new" => {
            if policy.denied.contains(&Capability::Concurrency) {
                return Err(
                    "Security error [E0403]: Capability `Concurrency` was explicitly denied by the runtime sandbox."
                        .into(),
                );
            }
            Ok(Value::CancelToken(SylaCancelToken::new()))
        }
        "FutureExecutor::new" => Ok(Value::FutureExecutor(SylaExecutorInner::new())),
        "Waker::noop" => Ok(Value::Waker(SylaWakerInner::noop())),
        "async::yield_now" => Ok(Value::Future(SylaFuture::new(FutureKind::YieldNow {
            yielded: false,
        }))),
        "async::ready" => Ok(Value::Future(SylaFuture::new(FutureKind::ReadyVal {
            val: Some(deref(0)),
        }))),
        "async::from_poll" => Ok(Value::Future(SylaFuture::new(FutureKind::CustomPoll {
            closure: deref(0),
        }))),
        "async::join" => {
            let Value::Future(a) = deref(0) else {
                return Err("`async::join` expects a Future as first argument".into());
            };
            let Value::Future(b) = deref(1) else {
                return Err("`async::join` expects a Future as second argument".into());
            };
            Ok(Value::Future(SylaFuture::new(FutureKind::JoinPair {
                a,
                b,
                res_a: None,
                res_b: None,
            })))
        }
        "async::join_all" => {
            let Value::List(items) = deref(0) else {
                return Err("`async::join_all` expects a List of Futures".into());
            };
            let guard = items.lock().unwrap();
            let mut futs = Vec::with_capacity(guard.len());
            for item in guard.iter() {
                match item.deref_inner() {
                    Value::Future(f) => futs.push(f),
                    other => {
                        return Err(format!(
                            "`async::join_all` list elements must be Futures, found `{}`",
                            other.type_name()
                        ))
                    }
                }
            }
            let len = futs.len();
            Ok(Value::Future(SylaFuture::new(FutureKind::JoinAll {
                futs,
                results: vec![None; len],
            })))
        }
        "async::select" => {
            let Value::Future(a) = deref(0) else {
                return Err("`async::select` expects a Future as first argument".into());
            };
            let Value::Future(b) = deref(1) else {
                return Err("`async::select` expects a Future as second argument".into());
            };
            Ok(Value::Future(SylaFuture::new(FutureKind::SelectPair { a, b })))
        }
        "async::with_cancel" => {
            let Value::Future(inner) = deref(0) else {
                return Err("`async::with_cancel` expects a Future as first argument".into());
            };
            let Value::CancelToken(token) = deref(1) else {
                return Err("`async::with_cancel` expects a CancellationToken as second argument".into());
            };
            Ok(Value::Future(SylaFuture::new(FutureKind::WithCancel {
                inner,
                token,
            })))
        }
        "Concurrency::active_tasks" => {
            if policy.denied.contains(&Capability::Concurrency) {
                return Err(
                    "Security error [E0403]: Capability `Concurrency` was explicitly denied by the runtime sandbox."
                        .into(),
                );
            }
            Ok(Value::Int(active_task_count() as i64))
        }
        "Concurrency::max_tasks" => {
            if policy.denied.contains(&Capability::Concurrency) {
                return Err(
                    "Security error [E0403]: Capability `Concurrency` was explicitly denied by the runtime sandbox."
                        .into(),
                );
            }
            Ok(Value::Int(MAX_ACTIVE_TASKS as i64))
        }
        "Concurrency::max_channel_capacity" => {
            if policy.denied.contains(&Capability::Concurrency) {
                return Err(
                    "Security error [E0403]: Capability `Concurrency` was explicitly denied by the runtime sandbox."
                        .into(),
                );
            }
            Ok(Value::Int(MAX_CHANNEL_CAPACITY as i64))
        }
        "Concurrency::is_cancelled" => Ok(Value::Bool(
            current_cancel_token().is_some_and(|t| t.is_cancelled()),
        )),
        "Concurrency::check_cancelled" => {
            if current_cancel_token().is_some_and(|t| t.is_cancelled()) {
                Ok(make_err("Cancelled"))
            } else {
                Ok(make_ok(Value::Unit))
            }
        }
        "join" => match deref(0) {
            Value::Task(handle) => {
                let jh = handle
                    .lock()
                    .unwrap()
                    .take()
                    .ok_or_else(|| "Task was already joined".to_string())?;
                jh.join().map_err(|_| "Spawned task panicked".to_string())?
            }
            _ => Err("`join` expects a Task value".into()),
        },

        // std::math
        "math::abs" => Ok(Value::Float(as_float(&deref(0))?.abs())),
        "math::abs_int" => Ok(Value::Int(as_int(&deref(0))?.abs())),
        "math::sqrt" => {
            let x = as_float(&deref(0))?;
            if x < 0.0 {
                return Err("`math::sqrt` domain error: negative input".into());
            }
            Ok(Value::Float(x.sqrt()))
        }
        "math::pow" => Ok(Value::Float(as_float(&deref(0))?.powf(as_float(&deref(1))?))),
        "math::sin" => Ok(Value::Float(as_float(&deref(0))?.sin())),
        "math::cos" => Ok(Value::Float(as_float(&deref(0))?.cos())),
        "math::tan" => Ok(Value::Float(as_float(&deref(0))?.tan())),
        "math::floor" => Ok(Value::Float(as_float(&deref(0))?.floor())),
        "math::ceil" => Ok(Value::Float(as_float(&deref(0))?.ceil())),
        "math::round" => Ok(Value::Float(as_float(&deref(0))?.round())),
        "math::log" => Ok(Value::Float(as_float(&deref(0))?.ln())),
        "math::min" => Ok(Value::Int(as_int(&deref(0))?.min(as_int(&deref(1))?))),
        "math::max" => Ok(Value::Int(as_int(&deref(0))?.max(as_int(&deref(1))?))),

        // std::text
        "text::upper" => Ok(Value::String(as_str(&deref(0))?.to_uppercase())),
        "text::lower" => Ok(Value::String(as_str(&deref(0))?.to_lowercase())),
        "text::trim" => Ok(Value::String(as_str(&deref(0))?.trim().to_string())),
        "text::contains" => {
            let (mut a, mut b) = (None, None);
            let hay = str_ref(&args[0], &mut a)?;
            let needle = str_ref(&args[1], &mut b)?;
            Ok(Value::Bool(hay.contains(needle)))
        }
        "text::starts_with" => {
            let (mut a, mut b) = (None, None);
            let hay = str_ref(&args[0], &mut a)?;
            let prefix = str_ref(&args[1], &mut b)?;
            Ok(Value::Bool(hay.starts_with(prefix)))
        }
        "text::ends_with" => {
            let (mut a, mut b) = (None, None);
            let hay = str_ref(&args[0], &mut a)?;
            let suffix = str_ref(&args[1], &mut b)?;
            Ok(Value::Bool(hay.ends_with(suffix)))
        }
        "text::replace" => Ok(Value::String(
            as_str(&deref(0))?.replace(&as_str(&deref(1))?, &as_str(&deref(2))?),
        )),
        "text::split" => {
            let s = as_str(&deref(0))?;
            let sep = as_str(&deref(1))?;
            let parts: Vec<Value> = s.split(&sep).map(|p| Value::String(p.to_string())).collect();
            Ok(Value::List(Arc::new(Mutex::new(parts))))
        }
        "text::join" => {
            let Value::List(l) = deref(0) else {
                return Err("`text::join` expects a List".into());
            };
            let sep = as_str(&deref(1))?;
            let items: Vec<String> = l.lock().unwrap().iter().map(|v| v.display_str()).collect();
            Ok(Value::String(items.join(&sep)))
        }
        "text::substring" => {
            // Character-indexed slice. The old implementation cloned the whole
            // receiver and collected it into a Vec<char> on every call, which
            // made per-character lexing quadratic; this one borrows the string
            // and stops at `end`.
            let mut tmp = None;
            let s = str_ref(&args[0], &mut tmp)?;
            let start = as_int(&deref(1))?.max(0) as usize;
            let end = as_int(&deref(2))?.max(0) as usize;
            let hi = end.max(start);
            let mut out = String::with_capacity(hi.saturating_sub(start));
            for (idx, ch) in s.chars().enumerate() {
                if idx >= hi {
                    break;
                }
                if idx >= start {
                    out.push(ch);
                }
            }
            Ok(Value::String(out))
        }
        "text::chars" => {
            let s = as_str(&deref(0))?;
            let chars: Vec<Value> = s.chars().map(Value::Char).collect();
            Ok(Value::List(Arc::new(Mutex::new(chars))))
        }
        "text::pad_left" => {
            let s = as_str(&deref(0))?;
            let width = as_int(&deref(1))?.max(0) as usize;
            let pad = as_str(&deref(2))?;
            Ok(Value::String(pad_str(&s, width, &pad, true)))
        }
        "text::pad_right" => {
            let s = as_str(&deref(0))?;
            let width = as_int(&deref(1))?.max(0) as usize;
            let pad = as_str(&deref(2))?;
            Ok(Value::String(pad_str(&s, width, &pad, false)))
        }
        "text::repeat" => {
            let s = as_str(&deref(0))?;
            let count = as_int(&deref(1))?.max(0) as usize;
            Ok(Value::String(s.repeat(count)))
        }
        "text::lines" => {
            let s = as_str(&deref(0))?;
            let lines: Vec<Value> = s.lines().map(|l| Value::String(l.to_string())).collect();
            Ok(Value::List(Arc::new(Mutex::new(lines))))
        }
        "text::index_of" => {
            let s = as_str(&deref(0))?;
            let sub = as_str(&deref(1))?;
            Ok(match s.find(&sub) {
                Some(byte_idx) => make_some(Value::Int(s[..byte_idx].chars().count() as i64)),
                None => make_none(),
            })
        }
        "text::split_once" => {
            let s = as_str(&deref(0))?;
            let sep = as_str(&deref(1))?;
            Ok(match s.split_once(&sep) {
                Some((l, r)) => make_some(Value::Tuple(vec![
                    Value::String(l.to_string()),
                    Value::String(r.to_string()),
                ])),
                None => make_none(),
            })
        }

        // std::collections
        "collections::reverse" => {
            let Value::List(l) = deref(0) else {
                return Err("`collections::reverse` expects a List".into());
            };
            let mut items = l.lock().unwrap().clone();
            items.reverse();
            Ok(Value::List(Arc::new(Mutex::new(items))))
        }
        "collections::sort" => {
            let Value::List(l) = deref(0) else {
                return Err("`collections::sort` expects a List".into());
            };
            let mut items = l.lock().unwrap().clone();
            items.sort_by(compare_values);
            Ok(Value::List(Arc::new(Mutex::new(items))))
        }
        "collections::sum" => {
            let Value::List(l) = deref(0) else {
                return Err("`collections::sum` expects a List".into());
            };
            let mut acc = 0i64;
            for item in l.lock().unwrap().iter() {
                acc += as_int(&item.deref_inner())?;
            }
            Ok(Value::Int(acc))
        }
        "collections::union" => {
            let (Value::Set(a), Value::Set(b)) = (deref(0), deref(1)) else {
                return Err("`collections::union` expects two Set arguments".into());
            };
            Ok(set_union_val(&a, &b))
        }
        "collections::intersection" => {
            let (Value::Set(a), Value::Set(b)) = (deref(0), deref(1)) else {
                return Err("`collections::intersection` expects two Set arguments".into());
            };
            Ok(set_intersection_val(&a, &b))
        }

        // std::fs
        "fs::read_file" => {
            policy.check(Capability::FileRead)?;
            let path = as_str(&deref(0))?;
            Ok(match fs::read_to_string(&path) {
                Ok(content) => make_ok(Value::String(content)),
                Err(e) => make_err(e.to_string()),
            })
        }
        "fs::write_file" => {
            policy.check(Capability::FileWrite)?;
            let path = as_str(&deref(0))?;
            let content = as_str(&deref(1))?;
            Ok(match fs::write(&path, &content) {
                Ok(()) => make_ok(Value::Unit),
                Err(e) => make_err(e.to_string()),
            })
        }
        "fs::read_bytes" => {
            policy.check(Capability::FileRead)?;
            let path = as_str(&deref(0))?;
            Ok(match std::fs::read(&path) {
                Ok(bytes) => make_ok(Value::Bytes(bytes)),
                Err(e) => make_err(e.to_string()),
            })
        }
        "fs::write_bytes" => {
            policy.check(Capability::FileWrite)?;
            let path = as_str(&deref(0))?;
            let Value::Bytes(content) = deref(1) else {
                return Err("`fs::write_bytes` expects Bytes content".into());
            };
            Ok(match std::fs::write(&path, &content) {
                Ok(()) => make_ok(Value::Unit),
                Err(e) => make_err(e.to_string()),
            })
        }

        // std::bytes
        "bytes::from_text" => {
            let text = as_str(&deref(0))?;
            Ok(Value::Bytes(text.into_bytes()))
        }
        "bytes::to_text" => {
            let Value::Bytes(data) = deref(0) else {
                return Err("`bytes::to_text` expects Bytes".into());
            };
            Ok(match String::from_utf8(data) {
                Ok(s) => make_ok(Value::String(s)),
                Err(e) => make_err(format!("invalid UTF-8: {}", e)),
            })
        }
        "bytes::hex" => {
            let Value::Bytes(data) = deref(0) else {
                return Err("`bytes::hex` expects Bytes".into());
            };
            const HEX: &[u8] = b"0123456789abcdef";
            let mut out = String::with_capacity(data.len() * 2);
            for b in &data {
                out.push(HEX[(b >> 4) as usize] as char);
                out.push(HEX[(b & 0x0f) as usize] as char);
            }
            Ok(Value::String(out))
        }
        "bytes::from_hex" => {
            let hex = as_str(&deref(0))?;
            let hex = hex.trim();
            if hex.len() % 2 != 0 {
                return Ok(make_err("odd hex length".to_string()));
            }
            let mut out = Vec::with_capacity(hex.len() / 2);
            for chunk in hex.as_bytes().chunks(2) {
                // Reject sign prefixes and any non-hex digit instead of letting
                // integer parsing silently accept things like "+1" or "-1".
                if !chunk.iter().all(|c| c.is_ascii_hexdigit()) {
                    return Ok(make_err("invalid hex".to_string()));
                }
                let s = std::str::from_utf8(chunk).map_err(|_| "invalid hex".to_string())?;
                let b = u8::from_str_radix(s, 16).map_err(|_| "invalid hex".to_string())?;
                out.push(b);
            }
            Ok(make_ok(Value::Bytes(out)))
        }
        "bytes::to_list" => {
            let Value::Bytes(data) = deref(0) else {
                return Err("`bytes::to_list` expects Bytes".into());
            };
            Ok(Value::List(Arc::new(Mutex::new(
                data.iter().map(|b| Value::Int(*b as i64)).collect(),
            ))))
        }
        "bytes::from_list" => {
            let Value::List(l) = deref(0) else {
                return Err("`bytes::from_list` expects a List".into());
            };
            let mut out = Vec::new();
            for v in l.lock().unwrap().iter() {
                let n = as_int(&v.deref_inner())?;
                if !(0..=255).contains(&n) {
                    return Ok(make_err(format!("byte out of range: {}", n)));
                }
                out.push(n as u8);
            }
            Ok(make_ok(Value::Bytes(out)))
        }
        "fs::exists" => {
            policy.check(Capability::FileRead)?;
            let path = as_str(&deref(0))?;
            Ok(Value::Bool(std::path::Path::new(&path).exists()))
        }
        "fs::remove_file" => {
            policy.check(Capability::FileWrite)?;
            let path = as_str(&deref(0))?;
            Ok(match fs::remove_file(&path) {
                Ok(()) => make_ok(Value::Unit),
                Err(e) => make_err(e.to_string()),
            })
        }

        // std::json
        "json::stringify" => Ok(Value::String(to_json(&deref(0)))),
        "json::parse" => {
            let s = as_str(&deref(0))?;
            Ok(match parse_json(&s) {
                Ok(val) => make_ok(val),
                Err(e) => make_err(e),
            })
        }

        // std::time
        "time::now_millis" => {
            policy.check(Capability::Time)?;
            let ms = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_millis() as i64)
                .unwrap_or(0);
            Ok(Value::Int(ms))
        }
        "time::sleep_ms" => {
            policy.check(Capability::Time)?;
            let ms = as_int(&deref(0))?.max(0) as u64;
            std::thread::sleep(Duration::from_millis(ms));
            Ok(Value::Unit)
        }

        // std::sys
        "sys::platform" => Ok(Value::String(std::env::consts::OS.to_string())),
        "sys::env" => {
            policy.check(Capability::SystemEnv)?;
            let key = as_str(&deref(0))?;
            Ok(match std::env::var(&key) {
                Ok(v) => make_some(Value::String(v)),
                Err(_) => make_none(),
            })
        }
        "sys::args" => {
            policy.check(Capability::SystemEnv)?;
            let list: Vec<Value> = policy.cli_args.iter().cloned().map(Value::String).collect();
            Ok(Value::List(Arc::new(Mutex::new(list))))
        }
        "sys::read_line" => {
            // Console input is gated by the narrow `Console` capability, not the broad
            // `SystemEnv` capability. `Console` is granted by default and may be denied.
            policy.check(Capability::Console)?;
            let prompt = as_str(&deref(0))?;
            if !prompt.is_empty() {
                print!("{}", prompt);
                let _ = std::io::Write::flush(&mut std::io::stdout());
            }
            let mut line = String::new();
            std::io::stdin()
                .read_line(&mut line)
                .map_err(|e| format!("Failed to read line from stdin: {}", e))?;
            Ok(Value::String(
                line.trim_end_matches(&['\r', '\n'][..]).to_string(),
            ))
        }
        "sys::read_line_opt" => {
            // EOF-aware variant of `sys::read_line`: `None` means end of input,
            // which is distinct from an empty line (`Some("")`).
            policy.check(Capability::Console)?;
            let prompt = as_str(&deref(0))?;
            if !prompt.is_empty() {
                print!("{}", prompt);
                let _ = std::io::Write::flush(&mut std::io::stdout());
            }
            let mut line = String::new();
            let read = std::io::stdin()
                .read_line(&mut line)
                .map_err(|e| format!("Failed to read line from stdin: {}", e))?;
            if read == 0 {
                Ok(make_none())
            } else {
                Ok(make_some(Value::String(
                    line.trim_end_matches(&['\r', '\n'][..]).to_string(),
                )))
            }
        }
        "sys::exec" => {
            policy.check(Capability::Process)?;
            let cmd = as_str(&deref(0))?;
            let Value::List(l) = deref(1) else {
                return Err("`sys::exec` expects a List<String> for arguments".into());
            };
            let arg_strs: Vec<String> = l.lock().unwrap().iter().map(|v| v.display_str()).collect();
            Ok(match Command::new(&cmd).args(&arg_strs).output() {
                Ok(out) => {
                    if out.status.success() {
                        make_ok(Value::String(String::from_utf8_lossy(&out.stdout).to_string()))
                    } else {
                        make_err(String::from_utf8_lossy(&out.stderr).to_string())
                    }
                }
                Err(e) => make_err(e.to_string()),
            })
        }

        // std::net (simple HTTP/1.1 plain TCP client)
        "net::http_get" => {
            policy.check(Capability::Network)?;
            let url = as_str(&deref(0))?;
            Ok(match simple_http_get(&url) {
                Ok(body) => make_ok(Value::String(body)),
                Err(e) => make_err(e),
            })
        }

        // std::py (capability-gated Python stdio JSON bridge)
        //
        // SECURITY: `py::eval_json` executes *arbitrary* Python source in a child interpreter
        // (it is `eval` with an `exec` fallback). `py::call` imports and invokes arbitrary
        // modules. Both are full host-code execution boundaries, not sandboxes, and both
        // require the narrow `PythonHost` capability -- `Process` alone is not sufficient.
        "py::eval_json" => {
            policy.check(Capability::PythonHost)?;
            let code = as_str(&deref(0))?;
            let input_json = as_str(&deref(1))?;
            Ok(match run_python_eval(&code, &input_json) {
                Ok(out) => make_ok(Value::String(out)),
                Err(e) => make_err(e),
            })
        }
        "py::call" => {
            policy.check(Capability::PythonHost)?;
            let module = as_str(&deref(0))?;
            let func = as_str(&deref(1))?;
            let args_json = as_str(&deref(2))?;
            Ok(match run_python_call(&module, &func, &args_json) {
                Ok(out) => make_ok(Value::String(out)),
                Err(e) => make_err(e),
            })
        }

        // std::path
        "path::join" => Ok(Value::String(path_join_pure(&as_str(&deref(0))?, &as_str(&deref(1))?))),
        "path::basename" => Ok(Value::String(path_basename_pure(&as_str(&deref(0))?))),
        "path::dirname" => Ok(Value::String(path_dirname_pure(&as_str(&deref(0))?))),
        "path::extension" => Ok(match path_extension_pure(&as_str(&deref(0))?) {
            Some(ext) => make_some(Value::String(ext)),
            None => make_none(),
        }),
        "path::normalize" => Ok(Value::String(path_normalize_pure(&as_str(&deref(0))?))),

        _ => Err(format!("Unknown builtin function `{}`", name)),
    }
}

pub fn path_normalize_pure(raw: &str) -> String {
    let norm = raw.replace('\\', "/");
    let is_abs = norm.starts_with('/');
    let mut stack: Vec<&str> = Vec::new();
    for seg in norm.split('/') {
        if seg.is_empty() || seg == "." {
            continue;
        }
        if seg == ".." {
            if let Some(&last) = stack.last()
                && last != ".."
            {
                stack.pop();
            } else if !is_abs {
                stack.push("..");
            }
        } else {
            stack.push(seg);
        }
    }
    if is_abs {
        format!("/{}", stack.join("/"))
    } else if stack.is_empty() {
        ".".to_string()
    } else {
        stack.join("/")
    }
}

pub fn path_join_pure(base: &str, part: &str) -> String {
    let b = base.replace('\\', "/");
    let p = part.replace('\\', "/");
    if p.is_empty() {
        return b;
    }
    if b.is_empty() || p.starts_with('/') || (p.len() >= 2 && p.as_bytes()[1] == b':') {
        return p;
    }
    format!("{}/{}", b.trim_end_matches('/'), p)
}

pub fn path_basename_pure(raw: &str) -> String {
    let norm = raw.replace('\\', "/");
    let trimmed = norm.trim_end_matches('/');
    if trimmed.is_empty() {
        return String::new();
    }
    match trimmed.rfind('/') {
        Some(idx) => trimmed[idx + 1..].to_string(),
        None => trimmed.to_string(),
    }
}

pub fn path_dirname_pure(raw: &str) -> String {
    let norm = raw.replace('\\', "/");
    let trimmed = norm.trim_end_matches('/');
    if trimmed.is_empty() {
        return if norm.starts_with('/') {
            "/".to_string()
        } else {
            String::new()
        };
    }
    match trimmed.rfind('/') {
        Some(0) => "/".to_string(),
        Some(idx) => trimmed[..idx].to_string(),
        None => String::new(),
    }
}

pub fn path_extension_pure(raw: &str) -> Option<String> {
    let base = path_basename_pure(raw);
    match base.rfind('.') {
        Some(pos) if pos > 0 && pos + 1 < base.len() => Some(base[pos + 1..].to_string()),
        _ => None,
    }
}

pub fn compare_values(a: &Value, b: &Value) -> std::cmp::Ordering {
    cmp_values_total(a, b)
}

/// Deterministic total ordering over SYLA runtime values for sorting and `Set` deduplication.
pub fn cmp_values_total(a: &Value, b: &Value) -> std::cmp::Ordering {
    use std::cmp::Ordering;
    let da = a.deref_inner();
    let db = b.deref_inner();
    fn tag_rank(v: &Value) -> u8 {
        match v {
            Value::Unit => 0,
            Value::Bool(_) => 1,
            Value::Int(_) => 2,
            Value::Float(_) => 3,
            Value::Char(_) => 4,
            Value::String(_) => 5,
            Value::Tuple(_) => 6,
            Value::List(_) => 7,
            Value::Set(_) => 8,
            Value::Map(_) => 9,
            Value::Record { .. } => 10,
            Value::Variant { .. } => 11,
            Value::Closure { .. } => 12,
            Value::Task(_) => 13,
            Value::Channel(_) => 14,
            Value::TaskScope(_) => 15,
            Value::CancelToken(_) => 16,
            Value::Ref { .. } => 17,
            Value::Bytes(_) => 18,
            Value::Signal(_) => 19,
            Value::Future(_) => 20,
            Value::FutureExecutor(_) => 21,
            Value::Waker(_) => 22,
        }
    }
    fn cmp_slices(xs: &[Value], ys: &[Value]) -> Ordering {
        for (x, y) in xs.iter().zip(ys.iter()) {
            let c = cmp_values_total(x, y);
            if c != Ordering::Equal {
                return c;
            }
        }
        xs.len().cmp(&ys.len())
    }
    match (&da, &db) {
        (Value::Unit, Value::Unit) => Ordering::Equal,
        (Value::Bool(x), Value::Bool(y)) => x.cmp(y),
        (Value::Int(x), Value::Int(y)) => x.cmp(y),
        (Value::Float(x), Value::Float(y)) => {
            if x == y {
                Ordering::Equal
            } else {
                x.total_cmp(y)
            }
        }
        (Value::Char(x), Value::Char(y)) => x.cmp(y),
        (Value::String(x), Value::String(y)) => x.cmp(y),
        (Value::Tuple(xs), Value::Tuple(ys)) => cmp_slices(xs, ys),
        (Value::List(xs), Value::List(ys)) | (Value::Set(xs), Value::Set(ys)) => {
            if Arc::ptr_eq(xs, ys) {
                return Ordering::Equal;
            }
            let gx = xs.lock().unwrap();
            let gy = ys.lock().unwrap();
            cmp_slices(&gx, &gy)
        }
        (Value::Map(mx), Value::Map(my)) => {
            if Arc::ptr_eq(mx, my) {
                return Ordering::Equal;
            }
            let gx = mx.lock().unwrap();
            let gy = my.lock().unwrap();
            for ((kx, vx), (ky, vy)) in gx.iter().zip(gy.iter()) {
                let c = kx.cmp(ky).then_with(|| cmp_values_total(vx, vy));
                if c != Ordering::Equal {
                    return c;
                }
            }
            gx.len().cmp(&gy.len())
        }
        (
            Value::Record {
                type_name: t1,
                fields: f1,
            },
            Value::Record {
                type_name: t2,
                fields: f2,
            },
        ) => {
            let c = t1.cmp(t2);
            if c != Ordering::Equal {
                return c;
            }
            if Arc::ptr_eq(f1, f2) {
                return Ordering::Equal;
            }
            let g1 = f1.lock().unwrap();
            let g2 = f2.lock().unwrap();
            for ((k1, v1), (k2, v2)) in g1.iter().zip(g2.iter()) {
                let fc = k1.cmp(k2).then_with(|| cmp_values_total(v1, v2));
                if fc != Ordering::Equal {
                    return fc;
                }
            }
            g1.len().cmp(&g2.len())
        }
        (
            Value::Variant {
                choice: c1,
                variant: v1,
                payload: p1,
            },
            Value::Variant {
                choice: c2,
                variant: v2,
                payload: p2,
            },
        ) => c1
            .cmp(c2)
            .then_with(|| v1.cmp(v2))
            .then_with(|| cmp_slices(p1, p2)),
        (Value::Closure { fn_name: f1, captures: c1 }, Value::Closure { fn_name: f2, captures: c2 }) => {
            f1.cmp(f2).then_with(|| cmp_slices(c1, c2))
        }
        (Value::Bytes(x), Value::Bytes(y)) => x.cmp(y),
        _ => tag_rank(&da).cmp(&tag_rank(&db)),
    }
}

fn pad_str(s: &str, width: usize, pad: &str, left: bool) -> String {
    let cur = s.chars().count();
    if cur >= width || pad.is_empty() {
        return s.to_string();
    }
    let needed = width - cur;
    let padding: String = pad.chars().cycle().take(needed).collect();
    if left {
        format!("{}{}", padding, s)
    } else {
        format!("{}{}", s, padding)
    }
}

fn as_float(v: &Value) -> Result<f64, String> {
    match v {
        Value::Float(f) => Ok(*f),
        Value::Int(i) => Ok(*i as f64),
        other => Err(format!("Expected Float, found `{}`", other.type_name())),
    }
}

fn as_int(v: &Value) -> Result<i64, String> {
    match v {
        Value::Int(i) => Ok(*i),
        other => Err(format!("Expected Integer, found `{}`", other.type_name())),
    }
}

fn as_str(v: &Value) -> Result<String, String> {
    match v {
        Value::String(s) => Ok(s.clone()),
        other => Err(format!("Expected String, found `{}`", other.type_name())),
    }
}

/// Borrows the `String` inside `v` without cloning it. A `Value::Ref` must be
/// dereferenced into owned storage first, so the caller passes the slot for it.
fn str_ref<'a>(v: &'a Value, owned: &'a mut Option<Value>) -> Result<&'a str, String> {
    match v {
        Value::String(s) => Ok(s.as_str()),
        Value::Ref { .. } => {
            *owned = Some(v.deref_inner());
            match owned.as_ref() {
                Some(Value::String(s)) => Ok(s.as_str()),
                Some(other) => Err(format!("Expected String, found `{}`", other.type_name())),
                None => Err("Expected String".to_string()),
            }
        }
        other => Err(format!("Expected String, found `{}`", other.type_name())),
    }
}

fn probe_working_python(cand: &std::path::Path) -> bool {
    if !cand.is_file() {
        return false;
    }
    if fs::metadata(cand).is_ok_and(|m| m.len() == 0) {
        return false;
    }
    Command::new(cand)
        .arg("--version")
        .output()
        .is_ok_and(|o| o.status.success())
}

/// Finds a working `python3`/`python` interpreter (`SYLA_PYTHON`, `PATH`, or
/// standard Windows user `uv`/Python installations, skipping broken Store stubs).
pub fn find_python_executable() -> Option<std::path::PathBuf> {
    if let Ok(explicit) = std::env::var("SYLA_PYTHON") {
        let cleaned = explicit.trim().trim_matches('"');
        if !cleaned.is_empty() {
            let p = std::path::PathBuf::from(cleaned);
            if probe_working_python(&p) {
                return Some(p);
            }
        }
    }
    let names: &[&str] = if cfg!(windows) {
        &["python3.exe", "python.exe", "python3", "python"]
    } else {
        &["python3", "python"]
    };
    if let Some(path_var) = std::env::var_os("PATH") {
        for dir_os in std::env::split_paths(&path_var) {
            let dir_str = dir_os.to_string_lossy();
            let cleaned = dir_str.trim().trim_matches('"');
            if cleaned.is_empty() {
                continue;
            }
            let dir = std::path::Path::new(cleaned);
            for name in names {
                let cand = dir.join(name);
                if probe_working_python(&cand) {
                    return Some(cand);
                }
            }
        }
    }
    #[cfg(windows)]
    {
        let mut search_roots = Vec::new();
        if let Some(appdata) = std::env::var_os("APPDATA") {
            search_roots.push(std::path::PathBuf::from(appdata).join("uv").join("python"));
        }
        if let Some(local) = std::env::var_os("LOCALAPPDATA") {
            search_roots.push(
                std::path::PathBuf::from(local)
                    .join("Programs")
                    .join("Python"),
            );
        }
        for base in search_roots {
            if let Ok(entries) = fs::read_dir(&base) {
                let mut subdirs: Vec<std::path::PathBuf> = entries
                    .flatten()
                    .map(|e| e.path())
                    .filter(|p| p.is_dir())
                    .collect();
                subdirs.sort();
                subdirs.reverse();
                for sub in subdirs {
                    let cand = sub.join("python.exe");
                    if probe_working_python(&cand) {
                        return Some(cand);
                    }
                }
            }
        }
    }
    None
}

const PY_BRIDGE_SCRIPT: &str = "\
import importlib, json, sys
req = json.loads(sys.stdin.read())
if req['mode'] == 'eval':
    data = json.loads(req['input']) if req['input'].strip() else None
    ns = {'data': data, 'input': data, 'json': json}
    code = req['code'].strip()
    try:
        val = eval(code, ns, ns)
    except SyntaxError:
        exec(code, ns, ns)
        val = ns.get('result')
    sys.stdout.write(json.dumps(val))
else:
    mod = importlib.import_module(req['module'])
    fn = getattr(mod, req['func'])
    args = json.loads(req['input']) if req['input'].strip() else []
    if isinstance(args, list):
        val = fn(*args)
    elif isinstance(args, dict):
        val = fn(**args)
    else:
        val = fn(args)
    sys.stdout.write(json.dumps(val))
";

fn invoke_python_bridge(payload_json: &str) -> Result<String, String> {
    let py = find_python_executable()
        .ok_or_else(|| "Python interpreter (`python3` or `python`) not found on PATH".to_string())?;
    let mut child = Command::new(&py)
        .arg("-c")
        .arg(PY_BRIDGE_SCRIPT)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("Failed to spawn Python `{}`: {}", py.display(), e))?;
    if let Some(mut stdin) = child.stdin.take() {
        stdin
            .write_all(payload_json.as_bytes())
            .map_err(|e| format!("Failed writing to Python stdin: {}", e))?;
    }
    let out = child
        .wait_with_output()
        .map_err(|e| format!("Failed waiting for Python process: {}", e))?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).to_string())
    } else {
        let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
        Err(if err.is_empty() {
            format!("Python process exited with status {}", out.status)
        } else {
            err
        })
    }
}

fn run_python_eval(code: &str, input_json: &str) -> Result<String, String> {
    let payload = format!(
        "{{\"mode\":\"eval\",\"code\":{},\"input\":{}}}",
        json_quote(code),
        json_quote(input_json)
    );
    invoke_python_bridge(&payload)
}

fn run_python_call(module: &str, func: &str, args_json: &str) -> Result<String, String> {
    let payload = format!(
        "{{\"mode\":\"call\",\"module\":{},\"func\":{},\"input\":{}}}",
        json_quote(module),
        json_quote(func),
        json_quote(args_json)
    );
    invoke_python_bridge(&payload)
}

fn simple_http_get(url: &str) -> Result<String, String> {
    let rest = url
        .strip_prefix("http://")
        .ok_or_else(|| "Only plain `http://` URLs are supported by minimal std::net".to_string())?;
    let (host_port, path) = match rest.find('/') {
        Some(idx) => (&rest[..idx], &rest[idx..]),
        None => (rest, "/"),
    };
    let addr = if host_port.contains(':') {
        host_port.to_string()
    } else {
        format!("{}:80", host_port)
    };
    let mut stream = TcpStream::connect(&addr).map_err(|e| e.to_string())?;
    let req = format!(
        "GET {} HTTP/1.1\r\nHost: {}\r\nConnection: close\r\n\r\n",
        path, host_port
    );
    stream.write_all(req.as_bytes()).map_err(|e| e.to_string())?;
    let mut resp = String::new();
    stream.read_to_string(&mut resp).map_err(|e| e.to_string())?;
    if let Some((_, body)) = resp.split_once("\r\n\r\n") {
        Ok(body.to_string())
    } else {
        Ok(resp)
    }
}

// ---- Minimal Deterministic JSON Parser & Serializer ----

pub fn to_json(val: &Value) -> String {
    match val.deref_inner() {
        Value::Int(i) => i.to_string(),
        Value::Float(f) => {
            if f.is_finite() {
                f.to_string()
            } else {
                "null".to_string()
            }
        }
        Value::Bool(b) => b.to_string(),
        Value::Char(c) => json_quote(&c.to_string()),
        Value::String(s) => json_quote(&s),
        Value::Unit => "null".to_string(),
        Value::List(l) => {
            let items: Vec<String> = l.lock().unwrap().iter().map(to_json).collect();
            format!("[{}]", items.join(","))
        }
        Value::Set(s) => {
            let items: Vec<String> = s.lock().unwrap().iter().map(to_json).collect();
            format!("[{}]", items.join(","))
        }
        Value::Tuple(t) => {
            let items: Vec<String> = t.iter().map(to_json).collect();
            format!("[{}]", items.join(","))
        }
        Value::Map(m) => {
            let items: Vec<String> = m
                .lock()
                .unwrap()
                .iter()
                .map(|(k, v)| format!("{}:{}", json_quote(k), to_json(v)))
                .collect();
            format!("{{{}}}", items.join(","))
        }
        Value::Record { fields, .. } => {
            let items: Vec<String> = fields
                .lock()
                .unwrap()
                .iter()
                .map(|(k, v)| format!("{}:{}", json_quote(k), to_json(v)))
                .collect();
            format!("{{{}}}", items.join(","))
        }
        Value::Variant {
            variant, payload, ..
        } => {
            if variant == "None" {
                "null".to_string()
            } else if (variant == "Some" || variant == "Ok") && payload.len() == 1 {
                to_json(&payload[0])
            } else {
                let items: Vec<String> = payload.iter().map(to_json).collect();
                format!("{{\"variant\":{},\"payload\":[{}]}}", json_quote(&variant), items.join(","))
            }
        }
        other => json_quote(&other.display_str()),
    }
}

fn json_quote(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c.is_control() => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

pub fn parse_json(src: &str) -> Result<Value, String> {
    let mut p = JsonParser {
        bytes: src.as_bytes(),
        src,
        pos: 0,
    };
    p.skip_ws();
    let v = p.parse_value()?;
    p.skip_ws();
    if p.pos != p.bytes.len() {
        return Err("Trailing characters after JSON value".into());
    }
    Ok(v)
}

struct JsonParser<'a> {
    bytes: &'a [u8],
    src: &'a str,
    pos: usize,
}

impl<'a> JsonParser<'a> {
    fn skip_ws(&mut self) {
        while self.pos < self.bytes.len() && self.bytes[self.pos].is_ascii_whitespace() {
            self.pos += 1;
        }
    }

    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    fn parse_value(&mut self) -> Result<Value, String> {
        self.skip_ws();
        match self.peek() {
            Some(b'"') => self.parse_string().map(Value::String),
            Some(b'{') => self.parse_object(),
            Some(b'[') => self.parse_array(),
            Some(b't') if self.src[self.pos..].starts_with("true") => {
                self.pos += 4;
                Ok(Value::Bool(true))
            }
            Some(b'f') if self.src[self.pos..].starts_with("false") => {
                self.pos += 5;
                Ok(Value::Bool(false))
            }
            Some(b'n') if self.src[self.pos..].starts_with("null") => {
                self.pos += 4;
                Ok(Value::Unit)
            }
            Some(b'-') | Some(b'0'..=b'9') => self.parse_number(),
            Some(c) => Err(format!("Unexpected character `{}` in JSON", c as char)),
            None => Err("Unexpected end of JSON input".into()),
        }
    }

    fn parse_string(&mut self) -> Result<String, String> {
        self.pos += 1;
        let mut s = String::new();
        while self.pos < self.bytes.len() {
            let ch = self.src[self.pos..].chars().next().unwrap();
            if ch == '"' {
                self.pos += 1;
                return Ok(s);
            }
            if ch == '\\' {
                self.pos += 1;
                let esc = self.peek().ok_or("Unterminated escape in JSON")?;
                self.pos += 1;
                match esc {
                    b'"' => s.push('"'),
                    b'\\' => s.push('\\'),
                    b'/' => s.push('/'),
                    b'n' => s.push('\n'),
                    b'r' => s.push('\r'),
                    b't' => s.push('\t'),
                    _ => return Err("Unsupported JSON escape".into()),
                }
            } else {
                s.push(ch);
                self.pos += ch.len_utf8();
            }
        }
        Err("Unterminated JSON string".into())
    }

    fn parse_number(&mut self) -> Result<Value, String> {
        let start = self.pos;
        if self.peek() == Some(b'-') {
            self.pos += 1;
        }
        let mut is_float = false;
        while let Some(b) = self.peek() {
            if b.is_ascii_digit() {
                self.pos += 1;
            } else if b == b'.' || b == b'e' || b == b'E' {
                is_float = true;
                self.pos += 1;
                if matches!(self.peek(), Some(b'+' | b'-')) {
                    self.pos += 1;
                }
            } else {
                break;
            }
        }
        let slice = &self.src[start..self.pos];
        if is_float {
            slice
                .parse::<f64>()
                .map(Value::Float)
                .map_err(|_| format!("Invalid JSON float `{}`", slice))
        } else {
            slice
                .parse::<i64>()
                .map(Value::Int)
                .map_err(|_| format!("Invalid JSON integer `{}`", slice))
        }
    }

    fn parse_array(&mut self) -> Result<Value, String> {
        self.pos += 1;
        let mut items = Vec::new();
        self.skip_ws();
        if self.peek() == Some(b']') {
            self.pos += 1;
            return Ok(Value::List(Arc::new(Mutex::new(items))));
        }
        loop {
            items.push(self.parse_value()?);
            self.skip_ws();
            match self.peek() {
                Some(b',') => self.pos += 1,
                Some(b']') => {
                    self.pos += 1;
                    break;
                }
                _ => return Err("Expected `,` or `]` in JSON array".into()),
            }
        }
        Ok(Value::List(Arc::new(Mutex::new(items))))
    }

    fn parse_object(&mut self) -> Result<Value, String> {
        self.pos += 1;
        let mut map = BTreeMap::new();
        self.skip_ws();
        if self.peek() == Some(b'}') {
            self.pos += 1;
            return Ok(Value::Map(Arc::new(Mutex::new(map))));
        }
        loop {
            self.skip_ws();
            if self.peek() != Some(b'"') {
                return Err("Expected string key in JSON object".into());
            }
            let key = self.parse_string()?;
            self.skip_ws();
            if self.peek() != Some(b':') {
                return Err("Expected `:` in JSON object".into());
            }
            self.pos += 1;
            let val = self.parse_value()?;
            map.insert(key, val);
            self.skip_ws();
            match self.peek() {
                Some(b',') => self.pos += 1,
                Some(b'}') => {
                    self.pos += 1;
                    break;
                }
                _ => return Err("Expected `,` or `}` in JSON object".into()),
            }
        }
        Ok(Value::Map(Arc::new(Mutex::new(map))))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deterministic_set_operations() {
        let pol = RuntimePolicy::default();
        let a = call_builtin("Set::new", vec![], &pol).unwrap();
        let b = call_builtin("collections::set_new", vec![], &pol).unwrap();
        let Value::Set(sa) = &a else { panic!("expected Set") };
        let Value::Set(sb) = &b else { panic!("expected Set") };

        assert!(set_insert_val(sa, Value::Int(30)));
        assert!(set_insert_val(sa, Value::Int(10)));
        assert!(!set_insert_val(sa, Value::Int(10)));
        assert!(set_insert_val(sa, Value::Int(20)));
        assert!(set_contains_val(sa, &Value::Int(20)));
        assert!(!set_contains_val(sa, &Value::Int(99)));
        assert_eq!(call_builtin("len", vec![a.clone()], &pol).unwrap(), Value::Int(3));

        set_insert_val(sb, Value::Int(20));
        set_insert_val(sb, Value::Int(40));

        let union = call_builtin("collections::union", vec![a.clone(), b.clone()], &pol).unwrap();
        let Value::Set(su) = &union else { panic!() };
        assert_eq!(
            set_to_list_val(su),
            Value::List(Arc::new(Mutex::new(vec![
                Value::Int(10),
                Value::Int(20),
                Value::Int(30),
                Value::Int(40)
            ])))
        );

        let inter = call_builtin("collections::intersection", vec![a.clone(), b.clone()], &pol).unwrap();
        let Value::Set(si) = &inter else { panic!() };
        assert_eq!(
            set_to_list_val(si),
            Value::List(Arc::new(Mutex::new(vec![Value::Int(20)])))
        );

        assert!(set_remove_val(sa, &Value::Int(20)));
        assert!(!set_remove_val(sa, &Value::Int(20)));
        assert_eq!(call_builtin("len", vec![a], &pol).unwrap(), Value::Int(2));
    }

    #[test]
    fn text_utilities_behave_deterministically() {
        let pol = RuntimePolicy::default();
        assert_eq!(
            call_builtin(
                "text::pad_left",
                vec![Value::String("42".into()), Value::Int(5), Value::String("0".into())],
                &pol
            )
            .unwrap(),
            Value::String("00042".into())
        );
        assert_eq!(
            call_builtin(
                "text::pad_right",
                vec![Value::String("hi".into()), Value::Int(5), Value::String("ab".into())],
                &pol
            )
            .unwrap(),
            Value::String("hiaba".into())
        );
        assert_eq!(
            call_builtin("text::repeat", vec![Value::String("ha".into()), Value::Int(3)], &pol).unwrap(),
            Value::String("hahaha".into())
        );
        assert_eq!(
            call_builtin("text::repeat", vec![Value::String("ha".into()), Value::Int(-2)], &pol).unwrap(),
            Value::String("".into())
        );
        assert_eq!(
            call_builtin("text::lines", vec![Value::String("a\nb\r\nc".into())], &pol).unwrap(),
            Value::List(Arc::new(Mutex::new(vec![
                Value::String("a".into()),
                Value::String("b".into()),
                Value::String("c".into()),
            ])))
        );
        assert_eq!(
            call_builtin(
                "text::index_of",
                vec![Value::String("héllo".into()), Value::String("l".into())],
                &pol
            )
            .unwrap(),
            make_some(Value::Int(2))
        );
        assert_eq!(
            call_builtin(
                "text::index_of",
                vec![Value::String("hello".into()), Value::String("z".into())],
                &pol
            )
            .unwrap(),
            make_none()
        );
    }
}
