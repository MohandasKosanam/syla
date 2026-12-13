//! Deterministic register-based Virtual Machine executing SYLA IR.

pub mod bytecode;

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;
use syla_ast::{BinaryOp, UnaryOp};
use syla_ir::{CallTarget, CastKind, IrConst, IrFunction, IrInstr, IrModule, Terminator};
use syla_stdlib::{
    FutureKind, PollSendResult, RuntimePolicy, SylaExecutorInner, SylaFuture, SylaFutureExecutor,
    SylaTaskScope, SylaWaker, SylaWakerInner, TaskHandle, Value, active_task_count, call_builtin,
    compare_values, current_cancel_token, current_executor, enter_cancel_token, enter_executor,
    make_err, make_none, make_ok, make_poll_pending, make_poll_ready, make_some, set_contains_val,
    set_insert_val, set_remove_val, set_to_list_val, try_acquire_task_slot,
};
use syla_types::Capability;

#[derive(Debug, Clone)]
pub struct VmResult {
    pub yielded: Vec<String>,
    pub return_value: Value,
    pub dropped_count: usize,
}

#[derive(Debug, Clone)]
pub struct TestOutcome {
    pub name: String,
    pub passed: bool,
    pub error: Option<String>,
    pub yielded: Vec<String>,
}

/// Executes the `__main` entry function of a compiled SYLA [`IrModule`].
pub fn execute(module: &IrModule, policy: RuntimePolicy, print_live: bool) -> Result<VmResult, String> {
    let mut effective_policy = policy;
    // Allow capabilities explicitly declared by the program unless explicitly denied.
    for cap in &module.capabilities {
        if !effective_policy.denied.contains(cap) {
            effective_policy.allowed.insert(*cap);
        }
    }
    let fn_indices: Arc<HashMap<String, usize>> = Arc::new(
        module
            .functions
            .iter()
            .enumerate()
            .map(|(i, f)| (f.name.clone(), i))
            .collect(),
    );
    let vm = Vm {
        module: Arc::new(module.clone()),
        fn_indices,
        policy: Arc::new(effective_policy),
        outputs: Arc::new(Mutex::new(Vec::new())),
        dropped_count: Arc::new(Mutex::new(0)),
        reactive: Arc::new(Mutex::new(ReactiveGraph::default())),
        print_live,
    };
    let main_fn = &vm.module.functions[vm.module.main_fn];
    let ret = vm.exec_fn(main_fn, Vec::new(), 0)?;
    let yielded = vm.outputs.lock().unwrap().clone();
    let dropped_count = *vm.dropped_count.lock().unwrap();
    Ok(VmResult {
        yielded,
        return_value: ret,
        dropped_count,
    })
}

/// Executes all `Test "..."` blocks registered in an [`IrModule`].
pub fn run_tests(module: &IrModule, policy: RuntimePolicy) -> Vec<TestOutcome> {
    let mut effective_policy = policy;
    for cap in &module.capabilities {
        if !effective_policy.denied.contains(cap) {
            effective_policy.allowed.insert(*cap);
        }
    }
    let arc_mod = Arc::new(module.clone());
    let fn_indices: Arc<HashMap<String, usize>> = Arc::new(
        module
            .functions
            .iter()
            .enumerate()
            .map(|(i, f)| (f.name.clone(), i))
            .collect(),
    );
    let arc_pol = Arc::new(effective_policy);
    let mut outcomes = Vec::new();
    for test in &module.tests {
        let vm = Vm {
            module: Arc::clone(&arc_mod),
            fn_indices: Arc::clone(&fn_indices),
            policy: Arc::clone(&arc_pol),
            outputs: Arc::new(Mutex::new(Vec::new())),
            dropped_count: Arc::new(Mutex::new(0)),
            reactive: Arc::new(Mutex::new(ReactiveGraph::default())),
            print_live: false,
        };
        let res = match vm.module.get_fn(&test.fn_name) {
            Some(func) => vm.exec_fn(func, Vec::new(), 0),
            None => Err(format!("Internal error: test function `{}` missing", test.fn_name)),
        };
        let yielded = vm.outputs.lock().unwrap().clone();
        match res {
            Ok(_) => outcomes.push(TestOutcome {
                name: test.name.clone(),
                passed: true,
                error: None,
                yielded,
            }),
            Err(e) => outcomes.push(TestOutcome {
                name: test.name.clone(),
                passed: false,
                error: Some(e),
                yielded,
            }),
        }
    }
    outcomes
}

/// A captured derivation closure stored in a reactive node.
#[derive(Clone)]
struct ReactiveCompute {
    fn_name: String,
    captures: Vec<Value>,
}

/// One node in the VM reactive graph.
struct ReactiveNode {
    value: Value,
    explicit_dep: Option<u64>,
    compute: Option<ReactiveCompute>,
    deps: Vec<u64>,
    dependents: Vec<u64>,
    dirty: bool,
    evaluating: bool,
    disposed: bool,
}

/// Runtime-managed reactive dependency graph. Every node has at most one
/// derivation; invalidation walks dependents in insertion order so propagation
/// is deterministic.
#[derive(Default)]
struct ReactiveGraph {
    nodes: BTreeMap<u64, ReactiveNode>,
    next_id: u64,
}

thread_local! {
    static REACTIVE_EVAL_STACK: RefCell<Vec<Vec<u64>>> = const { RefCell::new(Vec::new()) };
}

struct ReactiveEvalGuard<'a> {
    graph: &'a Mutex<ReactiveGraph>,
    id: u64,
    active: bool,
}

impl<'a> Drop for ReactiveEvalGuard<'a> {
    fn drop(&mut self) {
        if self.active {
            REACTIVE_EVAL_STACK.with(|s| {
                let mut st = s.borrow_mut();
                let _ = st.pop();
            });
            if let Ok(mut g) = self.graph.lock()
                && let Some(n) = g.nodes.get_mut(&self.id)
            {
                n.evaluating = false;
            }
        }
    }
}

fn record_reactive_read(id: u64) {
    REACTIVE_EVAL_STACK.with(|s| {
        if let Some(frame) = s.borrow_mut().last_mut()
            && !frame.contains(&id)
        {
            frame.push(id);
        }
    });
}

fn reactive_signal_id(value: Option<&Value>, op: &str) -> Result<u64, String> {
    match value.map(Value::deref_inner) {
        Some(Value::Signal(id)) => Ok(id),
        Some(other) => Err(format!(
            "`{}` expected a Signal argument, found `{}`",
            op,
            other.type_name()
        )),
        None => Err(format!("`{}` is missing an argument", op)),
    }
}

#[derive(Clone)]
struct Vm {
    module: Arc<IrModule>,
    fn_indices: Arc<HashMap<String, usize>>,
    policy: Arc<RuntimePolicy>,
    outputs: Arc<Mutex<Vec<String>>>,
    dropped_count: Arc<Mutex<usize>>,
    reactive: Arc<Mutex<ReactiveGraph>>,
    print_live: bool,
}

impl Vm {
    fn exec_fn(&self, func: &IrFunction, args: Vec<Value>, depth: usize) -> Result<Value, String> {
        if depth > 512 {
            return Err(format!("Stack overflow calling `{}`", func.name));
        }
        let mut regs = vec![Value::Unit; func.num_regs.max(args.len())];
        for (i, val) in args.into_iter().enumerate() {
            regs[i] = val;
        }

        let mut bb_id = 0usize;
        let mut steps = 0usize;
        const MAX_STEPS: usize = 50_000_000;

        loop {
            let bb = func
                .blocks
                .get(bb_id)
                .filter(|b| b.id == bb_id)
                .or_else(|| func.blocks.iter().find(|b| b.id == bb_id))
                .ok_or_else(|| format!("Invalid basic block bb{} in `{}`", bb_id, func.name))?;

            for instr in &bb.instrs {
                steps += 1;
                if steps > MAX_STEPS {
                    return Err("Execution step limit exceeded (possible infinite loop)".into());
                }
                match instr {
                    IrInstr::LoadConst { dst, value } => {
                        regs[*dst] = match value {
                            IrConst::Int(v) => Value::Int(*v),
                            IrConst::Float(v) => Value::Float(*v),
                            IrConst::Bool(v) => Value::Bool(*v),
                            IrConst::Char(v) => Value::Char(*v),
                            IrConst::String(v) => Value::String(v.clone()),
                            IrConst::Nothing => Value::Unit,
                        };
                    }
                    IrInstr::Copy { dst, src } => {
                        regs[*dst] = regs[*src].clone();
                    }
                    IrInstr::Move { dst, src } => {
                        regs[*dst] = regs[*src].clone();
                    }
                    IrInstr::Borrow { dst, src, mutable } => {
                        let inner = Arc::new(Mutex::new(regs[*src].clone()));
                        regs[*dst] = Value::Ref {
                            mutable: *mutable,
                            inner,
                        };
                    }
                    IrInstr::Clone { dst, src } => {
                        regs[*dst] = regs[*src].deep_clone();
                    }
                    IrInstr::BinOp {
                        dst,
                        op,
                        left,
                        right,
                    } => {
                        regs[*dst] = eval_binop(*op, &regs[*left], &regs[*right])?;
                    }
                    IrInstr::UnaryOp { dst, op, src } => {
                        regs[*dst] = eval_unary(*op, &regs[*src])?;
                    }
                    IrInstr::Cast { dst, src, target } => {
                        regs[*dst] = eval_cast(&regs[*src], target)?;
                    }
                    IrInstr::MakeList { dst, items } => {
                        let vec: Vec<Value> = items.iter().map(|r| regs[*r].clone()).collect();
                        regs[*dst] = Value::List(Arc::new(Mutex::new(vec)));
                    }
                    IrInstr::MakeMap { dst, pairs } => {
                        let mut map = BTreeMap::new();
                        for (kr, vr) in pairs {
                            let k = regs[*kr].map_key_str()?;
                            map.insert(k, regs[*vr].clone());
                        }
                        regs[*dst] = Value::Map(Arc::new(Mutex::new(map)));
                    }
                    IrInstr::MakeTuple { dst, items } => {
                        let vec: Vec<Value> = items.iter().map(|r| regs[*r].clone()).collect();
                        regs[*dst] = Value::Tuple(vec);
                    }
                    IrInstr::MakeRecord { dst, name, fields } => {
                        let mut map = BTreeMap::new();
                        for (fname, r) in fields {
                            map.insert(fname.clone(), regs[*r].clone());
                        }
                        regs[*dst] = Value::Record {
                            type_name: name.clone(),
                            fields: Arc::new(Mutex::new(map)),
                        };
                    }
                    IrInstr::MakeVariant {
                        dst,
                        choice,
                        variant,
                        payload,
                    } => {
                        let vals: Vec<Value> = payload.iter().map(|r| regs[*r].clone()).collect();
                        regs[*dst] = Value::Variant {
                            choice: choice.clone(),
                            variant: variant.clone(),
                            payload: vals,
                        };
                    }
                    IrInstr::MakeClosure {
                        dst,
                        fn_name,
                        captures,
                    } => {
                        let cap_vals: Vec<Value> = captures.iter().map(|r| regs[*r].clone()).collect();
                        regs[*dst] = Value::Closure {
                            fn_name: fn_name.clone(),
                            captures: cap_vals,
                        };
                    }
                    IrInstr::GetField { dst, obj, field } => {
                        regs[*dst] = match regs[*obj].deref_inner() {
                            Value::Record { fields, .. } => fields
                                .lock()
                                .unwrap()
                                .get(field)
                                .cloned()
                                .ok_or_else(|| format!("Missing field `{}`", field))?,
                            Value::Tuple(elems) => {
                                let idx: usize = field
                                    .parse()
                                    .map_err(|_| format!("Invalid tuple index `{}`", field))?;
                                elems
                                    .get(idx)
                                    .cloned()
                                    .ok_or_else(|| format!("Tuple index {} out of bounds", idx))?
                            }
                            other => {
                                return Err(format!(
                                    "Cannot access field `{}` on `{}`",
                                    field,
                                    other.type_name()
                                ))
                            }
                        };
                    }
                    IrInstr::SetField { obj, field, value } => {
                        let new_val = regs[*value].clone();
                        match regs[*obj].deref_inner() {
                            Value::Record { fields, .. } => {
                                fields.lock().unwrap().insert(field.clone(), new_val);
                            }
                            other => {
                                return Err(format!(
                                    "Cannot set field `{}` on `{}`",
                                    field,
                                    other.type_name()
                                ))
                            }
                        }
                    }
                    IrInstr::GetIndex { dst, obj, index } => {
                        regs[*dst] = match (regs[*obj].deref_inner(), regs[*index].deref_inner()) {
                            (Value::List(l), Value::Int(i)) => {
                                let guard = l.lock().unwrap();
                                if i < 0 || (i as usize) >= guard.len() {
                                    return Err(format!(
                                        "Index {} out of bounds for List of length {}",
                                        i,
                                        guard.len()
                                    ));
                                }
                                guard[i as usize].clone()
                            }
                            (Value::String(s), Value::Int(i)) => {
                                if i < 0 {
                                    return Err(format!(
                                        "Index {} out of bounds for String of length {}",
                                        i,
                                        s.chars().count()
                                    ));
                                }
                                let ch = s.chars().nth(i as usize).ok_or_else(|| {
                                    format!(
                                        "Index {} out of bounds for String of length {}",
                                        i,
                                        s.chars().count()
                                    )
                                })?;
                                Value::Char(ch)
                            }
                            (Value::Map(m), key_val) => {
                                let k = key_val.map_key_str()?;
                                m.lock()
                                    .unwrap()
                                    .get(&k)
                                    .cloned()
                                    .ok_or_else(|| format!("Key `{}` not found in Map", k))?
                            }
                            (o, idx) => {
                                return Err(format!(
                                    "Invalid indexing `{}` with `{}`",
                                    o.type_name(),
                                    idx.type_name()
                                ))
                            }
                        };
                    }
                    IrInstr::SetIndex { obj, index, value } => {
                        let val = regs[*value].clone();
                        match (regs[*obj].deref_inner(), regs[*index].deref_inner()) {
                            (Value::List(l), Value::Int(i)) => {
                                let mut guard = l.lock().unwrap();
                                if i < 0 || (i as usize) >= guard.len() {
                                    return Err(format!(
                                        "Index {} out of bounds for List of length {}",
                                        i,
                                        guard.len()
                                    ));
                                }
                                guard[i as usize] = val;
                            }
                            (Value::Map(m), key_val) => {
                                let k = key_val.map_key_str()?;
                                m.lock().unwrap().insert(k, val);
                            }
                            _ => return Err("Invalid indexed assignment".into()),
                        }
                    }
                    IrInstr::IsVariant { dst, src, variant } => {
                        let matched = match regs[*src].deref_inner() {
                            Value::Variant { variant: v, .. } => &v == variant,
                            _ => false,
                        };
                        regs[*dst] = Value::Bool(matched);
                    }
                    IrInstr::UnwrapVariantField { dst, src, index } => {
                        regs[*dst] = match regs[*src].deref_inner() {
                            Value::Variant { payload, .. } => payload
                                .get(*index)
                                .cloned()
                                .ok_or_else(|| format!("Variant field {} missing", index))?,
                            _ => return Err("Expected choice variant in unwrap".into()),
                        };
                    }
                    IrInstr::UnwrapOrReturn { dst, src } => {
                        let val = regs[*src].deref_inner();
                        match &val {
                            Value::Variant {
                                variant, payload, ..
                            } if variant == "Ok" || variant == "Some" => {
                                regs[*dst] = payload.first().cloned().unwrap_or(Value::Unit);
                            }
                            Value::Variant { variant, .. }
                                if variant == "Err" || variant == "None" =>
                            {
                                return Ok(val);
                            }
                            _ => {
                                return Err("Operator `?` expected Option or Result value".into());
                            }
                        }
                    }
                    IrInstr::Call { dst, callee, args } => {
                        let arg_vals: Vec<Value> = args.iter().map(|r| regs[*r].clone()).collect();
                        regs[*dst] = match callee {
                            CallTarget::Named(name) => self.dispatch_call(name, arg_vals, depth)?,
                            CallTarget::Dynamic(creg) => {
                                match regs[*creg].deref_inner() {
                                    Value::Closure { fn_name, captures } => {
                                        let mut full_args = captures;
                                        full_args.extend(arg_vals);
                                        self.dispatch_call(&fn_name, full_args, depth)?
                                    }
                                    other => {
                                        return Err(format!(
                                            "Cannot call value of type `{}`",
                                            other.type_name()
                                        ))
                                    }
                                }
                            }
                        };
                    }
                    IrInstr::CallMethod {
                        dst,
                        receiver,
                        method,
                        args,
                    } => {
                        let arg_vals: Vec<Value> = args.iter().map(|r| regs[*r].clone()).collect();
                        regs[*dst] =
                            self.dispatch_method(&regs[*receiver], method, arg_vals, depth)?;
                    }
                    IrInstr::Spawn {
                        dst,
                        fn_name,
                        captures,
                    } => {
                        if self.policy.denied.contains(&Capability::Concurrency) {
                            return Err("Security error [E0403]: Capability `Concurrency` was explicitly denied.".into());
                        }
                        let slot_guard = try_acquire_task_slot()?;
                        let parent_tok = current_cancel_token();
                        let cap_vals: Vec<Value> =
                            captures.iter().map(|r| regs[*r].deep_clone()).collect();
                        let vm_clone = self.clone();
                        let fname = fn_name.clone();
                        let handle = std::thread::spawn(move || {
                            let _task_slot = slot_guard;
                            let _cancel_guard = enter_cancel_token(parent_tok);
                            let target = vm_clone
                                .module
                                .get_fn(&fname)
                                .ok_or_else(|| format!("Missing task function `{}`", fname))?
                                .clone();
                            vm_clone.exec_fn(&target, cap_vals, 0)
                        });
                        regs[*dst] = Value::Task(Arc::new(Mutex::new(Some(handle))));
                    }
                    IrInstr::Await { dst, task } => {
                        regs[*dst] = call_builtin("join", vec![regs[*task].clone()], &self.policy)?;
                    }
                    IrInstr::Yield { src } => {
                        let rendered = regs[*src].display_str();
                        if self.print_live {
                            println!("{}", rendered);
                        }
                        self.outputs.lock().unwrap().push(rendered);
                    }
                    IrInstr::Assert { cond, message } => match regs[*cond].deref_inner() {
                        Value::Bool(true) => {}
                        Value::Bool(false) => {
                            let msg = message
                                .clone()
                                .unwrap_or_else(|| "Assertion failed".to_string());
                            return Err(format!("Assertion failure: {}", msg));
                        }
                        other => {
                            return Err(format!(
                                "Assert expected Boolean condition, found `{}`",
                                other.type_name()
                            ))
                        }
                    },
                    IrInstr::Drop { reg } => {
                        regs[*reg] = Value::Unit;
                        *self.dropped_count.lock().unwrap() += 1;
                    }
                    IrInstr::Nop => {}
                }
            }

            match &bb.terminator {
                Terminator::Jump(next) => bb_id = *next,
                Terminator::Branch {
                    cond,
                    then_bb,
                    else_bb,
                } => match regs[*cond].deref_inner() {
                    Value::Bool(true) => bb_id = *then_bb,
                    Value::Bool(false) => bb_id = *else_bb,
                    other => {
                        return Err(format!(
                            "Condition expected Boolean, found `{}`",
                            other.type_name()
                        ))
                    }
                },
                Terminator::Return(opt) => {
                    return Ok(opt.map(|r| regs[r].clone()).unwrap_or(Value::Unit));
                }
            }
        }
    }

    fn dispatch_call(&self, name: &str, args: Vec<Value>, depth: usize) -> Result<Value, String> {
        if matches!(name, "TaskScope::run" | "TaskScope::run_limited") {
            if self.policy.denied.contains(&Capability::Concurrency) {
                return Err(
                    "Security error [E0403]: Capability `Concurrency` was explicitly denied."
                        .to_string(),
                );
            }
            let (limit, closure) = if name == "TaskScope::run_limited" {
                let Value::Int(m) = args[0].deref_inner() else {
                    return Err("`TaskScope::run_limited` expects Integer limit".into());
                };
                (Some(m), &args[1])
            } else {
                (None, &args[0])
            };
            let scope = match SylaTaskScope::new(limit) {
                Ok(s) => s,
                Err(e) => return Ok(make_err(e)),
            };
            let Value::Closure { fn_name, captures } = closure.deref_inner() else {
                return Err(format!("`{}` requires a function argument", name));
            };
            let mut call_args = captures;
            call_args.push(Value::TaskScope(scope.clone()));
            let body_res = {
                let _guard = enter_cancel_token(Some(scope.token.clone()));
                self.dispatch_call(&fn_name, call_args, depth + 1)
            };
            if body_res.is_err() {
                scope.token.cancel();
            }
            // Teardown begins here: the scope no longer accepts children, so a straggler
            // child cannot push an orphan task after the join loop observes an empty batch.
            scope.active.store(false, std::sync::atomic::Ordering::SeqCst);
            loop {
                let batch = std::mem::take(&mut *scope.children.lock().unwrap());
                if batch.is_empty() {
                    break;
                }
                for th in batch {
                    let jh_opt = th.lock().unwrap().take();
                    if let Some(jh) = jh_opt {
                        match jh.join() {
                            Ok(Ok(_)) => {}
                            Ok(Err(e)) => scope.record_error(e),
                            Err(_) => scope.record_error("Spawned task panicked".to_string()),
                        }
                    }
                }
            }
            if let Err(e) = body_res {
                return Ok(make_err(e));
            }
            if let Some(child_err) = scope.first_error.lock().unwrap().take() {
                return Ok(make_err(child_err));
            }
            return body_res.map(make_ok);
        }
        if name == "__async_make_future" {
            let Some(Value::Closure { fn_name, captures }) = args.first().map(Value::deref_inner) else {
                return Err("`__async_make_future` expects a poll function closure".into());
            };
            let arg_items = match args.get(1).map(Value::deref_inner) {
                Some(Value::List(l)) => l.lock().unwrap().clone(),
                _ => Vec::new(),
            };
            let num_regs = match args.get(2).map(Value::deref_inner) {
                Some(Value::Int(n)) if n >= 0 => n as usize,
                _ => arg_items.len(),
            };
            let frame_len = num_regs.max(arg_items.len());
            let mut frame = Vec::with_capacity(frame_len);
            frame.extend(arg_items);
            while frame.len() < frame_len {
                frame.push(Value::Unit);
            }
            let state = Value::List(Arc::new(Mutex::new(vec![
                Value::Int(0),
                Value::List(Arc::new(Mutex::new(frame))),
                Value::Unit,
            ])));
            return Ok(Value::Future(SylaFuture::new(FutureKind::StateMachine {
                poll_fn: fn_name,
                captures,
                state,
            })));
        }
        if name == "async::block_on" {
            let Some(Value::Future(fut)) = args.first().map(Value::deref_inner) else {
                return Err("`async::block_on` expects a Future".into());
            };
            let exec = SylaExecutorInner::new();
            return self.executor_block_on(&exec, fut, depth + 1);
        }
        if name == "async::spawn" {
            let Some(Value::Future(fut)) = args.first().map(Value::deref_inner) else {
                return Err("`async::spawn` expects a Future".into());
            };
            if let Some(exec) = current_executor() {
                return Ok(Value::Future(exec.spawn_future(fut)));
            }
            return Ok(Value::Future(fut));
        }
        if name.starts_with("reactive::") {
            return self.dispatch_reactive(name, args, depth);
        }
        if let Some(&idx) = self.fn_indices.get(name) {
            return self.exec_fn(&self.module.functions[idx], args, depth + 1);
        }
        if let Some(sig) = self.module.extern_sigs.iter().find(|e| e.name == name) {
            self.policy.check(Capability::Ffi)?;
            return syla_stdlib::ffi::call_c_extern(
                &sig.name,
                sig.library.as_deref(),
                &sig.params,
                &sig.ret,
                &args,
            );
        }
        if self.module.extern_fns.iter().any(|e| e == name) {
            self.policy.check(Capability::Ffi)?;
            return Err(format!(
                "External FFI function `{}` is missing signature metadata",
                name
            ));
        }
        call_builtin(name, args, &self.policy)
    }

    fn dispatch_reactive(
        &self,
        name: &str,
        args: Vec<Value>,
        depth: usize,
    ) -> Result<Value, String> {
        match name {
            "reactive::cell" => {
                let initial = args
                    .first()
                    .ok_or_else(|| "`reactive::cell` is missing an argument".to_string())?
                    .deep_clone();
                let mut graph = self.reactive.lock().unwrap();
                let id = graph.next_id;
                graph.next_id += 1;
                graph.nodes.insert(
                    id,
                    ReactiveNode {
                        value: initial,
                        explicit_dep: None,
                        compute: None,
                        deps: Vec::new(),
                        dependents: Vec::new(),
                        dirty: false,
                        evaluating: false,
                        disposed: false,
                    },
                );
                Ok(Value::Signal(id))
            }
            "reactive::get" => {
                let id = reactive_signal_id(args.first(), name)?;
                self.reactive_get(id, depth)
            }
            "reactive::set" => {
                let id = reactive_signal_id(args.first(), name)?;
                let value = args
                    .get(1)
                    .ok_or_else(|| "`reactive::set` is missing a value argument".to_string())?
                    .deep_clone();
                {
                    let mut graph = self.reactive.lock().unwrap();
                    let Some(node) = graph.nodes.get_mut(&id) else {
                        return Err(format!("Reactive signal {} does not exist", id));
                    };
                    if node.disposed {
                        return Err(format!("Reactive signal {} has been disposed", id));
                    }
                    node.value = value;
                    node.dirty = false;
                }
                self.reactive_invalidate(id);
                Ok(Value::Unit)
            }
            "reactive::derive" => {
                let dep = reactive_signal_id(args.first(), name)?;
                let compute = match args.get(1).map(Value::deref_inner) {
                    Some(Value::Closure { fn_name, captures }) => ReactiveCompute {
                        fn_name,
                        captures,
                    },
                    _ => return Err("`reactive::derive` requires a function argument".to_string()),
                };
                let id = {
                    let mut graph = self.reactive.lock().unwrap();
                    match graph.nodes.get(&dep) {
                        None => return Err(format!("Reactive signal {} does not exist", dep)),
                        Some(n) if n.disposed => {
                            return Err(format!("Reactive signal {} has been disposed", dep))
                        }
                        _ => {}
                    }
                    let id = graph.next_id;
                    graph.next_id += 1;
                    graph.nodes.insert(
                        id,
                        ReactiveNode {
                            value: Value::Unit,
                            explicit_dep: Some(dep),
                            compute: Some(compute),
                            deps: vec![dep],
                            dependents: Vec::new(),
                            dirty: true,
                            evaluating: false,
                            disposed: false,
                        },
                    );
                    if let Some(source) = graph.nodes.get_mut(&dep) {
                        source.dependents.push(id);
                    }
                    id
                };
                match self.reactive_get(id, depth) {
                    Ok(_) => Ok(Value::Signal(id)),
                    Err(e) => {
                        self.cleanup_failed_reactive_node(id);
                        Err(e)
                    }
                }
            }
            "reactive::computed" => {
                let compute = match args.first().map(Value::deref_inner) {
                    Some(Value::Closure { fn_name, captures }) => ReactiveCompute {
                        fn_name,
                        captures,
                    },
                    _ => return Err("`reactive::computed` requires a function argument".to_string()),
                };
                let id = {
                    let mut graph = self.reactive.lock().unwrap();
                    let id = graph.next_id;
                    graph.next_id += 1;
                    graph.nodes.insert(
                        id,
                        ReactiveNode {
                            value: Value::Unit,
                            explicit_dep: None,
                            compute: Some(compute),
                            deps: Vec::new(),
                            dependents: Vec::new(),
                            dirty: true,
                            evaluating: false,
                            disposed: false,
                        },
                    );
                    id
                };
                match self.reactive_get(id, depth) {
                    Ok(_) => Ok(Value::Signal(id)),
                    Err(e) => {
                        self.cleanup_failed_reactive_node(id);
                        Err(e)
                    }
                }
            }
            "reactive::dispose" => {
                let id = reactive_signal_id(args.first(), name)?;
                let mut graph = self.reactive.lock().unwrap();
                let old_deps = match graph.nodes.get_mut(&id) {
                    Some(node) => {
                        node.disposed = true;
                        node.dirty = false;
                        node.evaluating = false;
                        node.compute = None;
                        node.explicit_dep = None;
                        node.value = Value::Unit;
                        std::mem::take(&mut node.deps)
                    }
                    None => return Err(format!("Reactive signal {} does not exist", id)),
                };
                for dep in old_deps {
                    if let Some(dnode) = graph.nodes.get_mut(&dep) {
                        dnode.dependents.retain(|d| *d != id);
                    }
                }
                Ok(Value::Unit)
            }
            other => Err(format!("Unknown reactive operation `{}`", other)),
        }
    }

    fn cleanup_failed_reactive_node(&self, id: u64) {
        let mut graph = self.reactive.lock().unwrap();
        let deps = graph
            .nodes
            .remove(&id)
            .map(|n| n.deps)
            .unwrap_or_default();
        for dep in deps {
            if let Some(source) = graph.nodes.get_mut(&dep) {
                source.dependents.retain(|d| *d != id);
            }
        }
    }

    /// Returns the value of a signal, evaluating its derivation if it is dirty
    /// and tracking reads dynamically for automatic branch dependency rewiring.
    fn reactive_get(&self, id: u64, depth: usize) -> Result<Value, String> {
        if depth > 512 {
            return Err("Reactive evaluation depth exceeded (possible dependency cycle)".into());
        }
        let (dirty, evaluating, disposed, has_compute, explicit_dep, old_deps, compute, cached) = {
            let graph = self.reactive.lock().unwrap();
            let node = graph
                .nodes
                .get(&id)
                .ok_or_else(|| format!("Reactive signal {} does not exist", id))?;
            (
                node.dirty,
                node.evaluating,
                node.disposed,
                node.compute.is_some(),
                node.explicit_dep,
                node.deps.clone(),
                node.compute.clone(),
                node.value.clone(),
            )
        };
        if disposed {
            return Err(format!("Reactive signal {} has been disposed", id));
        }
        if evaluating {
            return Err(format!("Reactive dependency cycle detected at signal {}", id));
        }
        if !has_compute || !dirty {
            record_reactive_read(id);
            return Ok(cached.deep_clone());
        }
        {
            let mut graph = self.reactive.lock().unwrap();
            if let Some(node) = graph.nodes.get_mut(&id) {
                node.evaluating = true;
            }
        }
        REACTIVE_EVAL_STACK.with(|s| s.borrow_mut().push(Vec::new()));
        let mut guard = ReactiveEvalGuard {
            graph: &self.reactive,
            id,
            active: true,
        };

        let result = match (compute, explicit_dep) {
            (Some(compute), Some(dep_id)) => match self.reactive_get(dep_id, depth + 1) {
                Ok(dep_val) => {
                    let mut call_args = compute.captures;
                    call_args.push(dep_val);
                    self.dispatch_call(&compute.fn_name, call_args, depth + 1)
                }
                Err(e) => Err(e),
            },
            (Some(compute), None) => {
                self.dispatch_call(&compute.fn_name, compute.captures, depth + 1)
            }
            (None, _) => Err(format!("Reactive signal {} has no derivation", id)),
        };

        guard.active = false;
        let recorded = REACTIVE_EVAL_STACK.with(|s| s.borrow_mut().pop().unwrap_or_default());
        let mut new_deps = Vec::new();
        if let Some(dep_id) = explicit_dep {
            new_deps.push(dep_id);
        }
        for d in recorded {
            if !new_deps.contains(&d) {
                new_deps.push(d);
            }
        }

        let mut graph = self.reactive.lock().unwrap();
        let Some(node) = graph.nodes.get_mut(&id) else {
            return Err(format!("Reactive signal {} does not exist", id));
        };
        node.evaluating = false;
        let value = result?;
        if node.disposed {
            return Err(format!("Reactive signal {} has been disposed", id));
        }
        node.deps = new_deps.clone();
        node.value = value.deep_clone();
        node.dirty = false;

        for od in &old_deps {
            if !new_deps.contains(od)
                && let Some(src) = graph.nodes.get_mut(od)
            {
                src.dependents.retain(|d| *d != id);
            }
        }
        for nd in &new_deps {
            if !old_deps.contains(nd)
                && let Some(src) = graph.nodes.get_mut(nd)
                && !src.dependents.contains(&id)
            {
                src.dependents.push(id);
            }
        }
        drop(graph);

        record_reactive_read(id);
        Ok(value)
    }

    /// Marks every transitive dependent of `root` dirty, in deterministic
    /// breadth-first insertion order.
    fn reactive_invalidate(&self, root: u64) {
        let mut graph = self.reactive.lock().unwrap();
        let mut queue = std::collections::VecDeque::new();
        let mut seen = std::collections::BTreeSet::new();
        queue.push_back(root);
        seen.insert(root);
        while let Some(id) = queue.pop_front() {
            let dependents = graph
                .nodes
                .get(&id)
                .map(|n| n.dependents.clone())
                .unwrap_or_default();
            for dependent in dependents {
                if seen.insert(dependent) {
                    if let Some(node) = graph.nodes.get_mut(&dependent)
                        && !node.disposed
                    {
                        node.dirty = true;
                    }
                    queue.push_back(dependent);
                }
            }
        }
    }

    fn dispatch_method(
        &self,
        receiver: &Value,
        method: &str,
        args: Vec<Value>,
        depth: usize,
    ) -> Result<Value, String> {
        let inner = receiver.deref_inner();
        let user_type = match &inner {
            Value::Record { type_name, .. } => Some(type_name.as_str()),
            Value::Variant { choice, .. } => Some(choice.as_str()),
            _ => None,
        };
        if let Some(tname) = user_type {
            let mangled = format!("{}::{}", tname, method);
            if let Some(func) = self.module.get_fn(&mangled) {
                let mut full_args = vec![inner];
                full_args.extend(args);
                return self.exec_fn(func, full_args, depth + 1);
            }
        }
        match inner {
            Value::String(s) => match method {
                "len" => Ok(Value::Int(s.chars().count() as i64)),
                "uppercase" | "upper" => Ok(Value::String(s.to_uppercase())),
                "lowercase" | "lower" => Ok(Value::String(s.to_lowercase())),
                "trim" => Ok(Value::String(s.trim().to_string())),
                "contains" => call_builtin("text::contains", vec![Value::String(s), args[0].clone()], &self.policy),
                "starts_with" => call_builtin("text::starts_with", vec![Value::String(s), args[0].clone()], &self.policy),
                "ends_with" => call_builtin("text::ends_with", vec![Value::String(s), args[0].clone()], &self.policy),
                "split" => call_builtin("text::split", vec![Value::String(s), args[0].clone()], &self.policy),
                "replace" => call_builtin("text::replace", vec![Value::String(s), args[0].clone(), args[1].clone()], &self.policy),
                "lines" => call_builtin("text::lines", vec![Value::String(s)], &self.policy),
                "repeat" => call_builtin("text::repeat", vec![Value::String(s), args[0].clone()], &self.policy),
                "pad_left" => call_builtin("text::pad_left", vec![Value::String(s), args[0].clone(), args[1].clone()], &self.policy),
                "pad_right" => call_builtin("text::pad_right", vec![Value::String(s), args[0].clone(), args[1].clone()], &self.policy),
                "index_of" => call_builtin("text::index_of", vec![Value::String(s), args[0].clone()], &self.policy),
                "split_once" => call_builtin("text::split_once", vec![Value::String(s), args[0].clone()], &self.policy),
                _ => Err(format!("Unknown String method `{}`", method)),
            },
            Value::Bytes(b) => match method {
                "len" => Ok(Value::Int(b.len() as i64)),
                "is_empty" => Ok(Value::Bool(b.is_empty())),
                "get" => {
                    let Value::Int(idx) = args[0].deref_inner() else {
                        return Err("`bytes.get` expects an Integer index".into());
                    };
                    if idx >= 0 && (idx as usize) < b.len() {
                        Ok(make_some(Value::Int(b[idx as usize] as i64)))
                    } else {
                        Ok(make_none())
                    }
                }
                "slice" => {
                    let Value::Int(s) = args[0].deref_inner() else {
                        return Err("`bytes.slice` expects Integer start".into());
                    };
                    let Value::Int(e) = args[1].deref_inner() else {
                        return Err("`bytes.slice` expects Integer end".into());
                    };
                    let s = s.max(0) as usize;
                    let e = e.max(0) as usize;
                    if s > b.len() || e > b.len() || s > e {
                        // `Bytes.slice` is typed `Result<Bytes, String>`: invalid
                        // bounds are a recoverable Err, not a VM abort.
                        return Ok(make_err(format!(
                            "invalid byte slice bounds {}..{} for length {}",
                            s, e, b.len()
                        )));
                    }
                    Ok(make_ok(Value::Bytes(b[s..e].to_vec())))
                }
                "concat" => {
                    let Value::Bytes(other) = args[0].deref_inner() else {
                        return Err("`bytes.concat` expects Bytes".into());
                    };
                    let mut out = b.clone();
                    out.extend_from_slice(&other);
                    Ok(Value::Bytes(out))
                }
                "to_text" => call_builtin("bytes::to_text", vec![Value::Bytes(b.clone())], &self.policy),
                "hex" => call_builtin("bytes::hex", vec![Value::Bytes(b.clone())], &self.policy),
                _ => Err(format!("Unknown Bytes method `{}`", method)),
            },
            Value::List(l) => match method {
                "len" => Ok(Value::Int(l.lock().unwrap().len() as i64)),
                "is_empty" => Ok(Value::Bool(l.lock().unwrap().is_empty())),
                "push" => {
                    l.lock().unwrap().push(args[0].clone());
                    Ok(Value::Unit)
                }
                "pop" => Ok(match l.lock().unwrap().pop() {
                    Some(v) => make_some(v),
                    None => make_none(),
                }),
                "contains" => {
                    let target = &args[0];
                    let found = l.lock().unwrap().iter().any(|x| x == target);
                    Ok(Value::Bool(found))
                }
                "reverse" => {
                    let mut v = l.lock().unwrap().clone();
                    v.reverse();
                    Ok(Value::List(Arc::new(Mutex::new(v))))
                }
                "sort" => {
                    let mut v = l.lock().unwrap().clone();
                    v.sort_by(compare_values);
                    Ok(Value::List(Arc::new(Mutex::new(v))))
                }
                "join" => {
                    let sep = args[0].display_str();
                    let parts: Vec<String> = l.lock().unwrap().iter().map(|v| v.display_str()).collect();
                    Ok(Value::String(parts.join(&sep)))
                }
                "map" => {
                    let items = l.lock().unwrap().clone();
                    let Value::Closure { fn_name, captures } = args[0].deref_inner() else {
                        return Err("`list.map` requires a function argument".into());
                    };
                    let mut out = Vec::with_capacity(items.len());
                    for item in items {
                        let mut call_args = captures.clone();
                        call_args.push(item);
                        out.push(self.dispatch_call(&fn_name, call_args, depth)?);
                    }
                    Ok(Value::List(Arc::new(Mutex::new(out))))
                }
                "filter" => {
                    let items = l.lock().unwrap().clone();
                    let Value::Closure { fn_name, captures } = args[0].deref_inner() else {
                        return Err("`list.filter` requires a function argument".into());
                    };
                    let mut out = Vec::new();
                    for item in items {
                        let mut call_args = captures.clone();
                        call_args.push(item.clone());
                        if let Value::Bool(true) = self.dispatch_call(&fn_name, call_args, depth)? {
                            out.push(item);
                        }
                    }
                    Ok(Value::List(Arc::new(Mutex::new(out))))
                }
                "get" => {
                    let Value::Int(idx) = args[0].deref_inner() else {
                        return Err("`list.get` expects an Integer index".into());
                    };
                    let items = l.lock().unwrap();
                    if idx >= 0 && (idx as usize) < items.len() {
                        Ok(make_some(items[idx as usize].clone()))
                    } else {
                        Ok(make_none())
                    }
                }
                "first" => {
                    let items = l.lock().unwrap();
                    Ok(items.first().cloned().map(make_some).unwrap_or_else(make_none))
                }
                "last" => {
                    let items = l.lock().unwrap();
                    Ok(items.last().cloned().map(make_some).unwrap_or_else(make_none))
                }
                "slice" => {
                    let (Value::Int(s), Value::Int(e)) = (args[0].deref_inner(), args[1].deref_inner()) else {
                        return Err("`list.slice` expects Integer start and end".into());
                    };
                    let items = l.lock().unwrap();
                    let len = items.len();
                    let start = (s.max(0) as usize).min(len);
                    let end = (e.max(0) as usize).min(len).max(start);
                    Ok(Value::List(Arc::new(Mutex::new(items[start..end].to_vec()))))
                }
                "fold" => {
                    let items = l.lock().unwrap().clone();
                    let mut acc = args[0].clone();
                    let Value::Closure { fn_name, captures } = args[1].deref_inner() else {
                        return Err("`list.fold` requires a function argument".into());
                    };
                    for item in items {
                        let mut call_args = captures.clone();
                        call_args.push(acc);
                        call_args.push(item);
                        acc = self.dispatch_call(&fn_name, call_args, depth)?;
                    }
                    Ok(acc)
                }
                "any" => {
                    let items = l.lock().unwrap().clone();
                    let Value::Closure { fn_name, captures } = args[0].deref_inner() else {
                        return Err("`list.any` requires a predicate".into());
                    };
                    for item in items {
                        let mut call_args = captures.clone();
                        call_args.push(item);
                        if matches!(self.dispatch_call(&fn_name, call_args, depth)?, Value::Bool(true)) {
                            return Ok(Value::Bool(true));
                        }
                    }
                    Ok(Value::Bool(false))
                }
                "all" => {
                    let items = l.lock().unwrap().clone();
                    let Value::Closure { fn_name, captures } = args[0].deref_inner() else {
                        return Err("`list.all` requires a predicate".into());
                    };
                    for item in items {
                        let mut call_args = captures.clone();
                        call_args.push(item);
                        if !matches!(self.dispatch_call(&fn_name, call_args, depth)?, Value::Bool(true)) {
                            return Ok(Value::Bool(false));
                        }
                    }
                    Ok(Value::Bool(true))
                }
                "find" => {
                    let items = l.lock().unwrap().clone();
                    let Value::Closure { fn_name, captures } = args[0].deref_inner() else {
                        return Err("`list.find` requires a predicate".into());
                    };
                    for item in items {
                        let mut call_args = captures.clone();
                        call_args.push(item.clone());
                        if matches!(self.dispatch_call(&fn_name, call_args, depth)?, Value::Bool(true)) {
                            return Ok(make_some(item));
                        }
                    }
                    Ok(make_none())
                }
                "enumerate" => {
                    let items = l.lock().unwrap();
                    let pairs: Vec<Value> = items
                        .iter()
                        .enumerate()
                        .map(|(i, v)| Value::Tuple(vec![Value::Int(i as i64), v.clone()]))
                        .collect();
                    Ok(Value::List(Arc::new(Mutex::new(pairs))))
                }
                "zip" => {
                    let Value::List(other) = args[0].deref_inner() else {
                        return Err("`list.zip` expects a List".into());
                    };
                    let a = l.lock().unwrap().clone();
                    let b = other.lock().unwrap().clone();
                    let pairs: Vec<Value> = a
                        .into_iter()
                        .zip(b)
                        .map(|(x, y)| Value::Tuple(vec![x, y]))
                        .collect();
                    Ok(Value::List(Arc::new(Mutex::new(pairs))))
                }
                _ => Err(format!("Unknown List method `{}`", method)),
            },
            Value::Map(m) => match method {
                "len" => Ok(Value::Int(m.lock().unwrap().len() as i64)),
                "contains_key" => {
                    let k = args[0].map_key_str()?;
                    Ok(Value::Bool(m.lock().unwrap().contains_key(&k)))
                }
                "get" => {
                    let k = args[0].map_key_str()?;
                    Ok(match m.lock().unwrap().get(&k).cloned() {
                        Some(v) => make_some(v),
                        None => make_none(),
                    })
                }
                "insert" => {
                    let k = args[0].map_key_str()?;
                    m.lock().unwrap().insert(k, args[1].clone());
                    Ok(Value::Unit)
                }
                "keys" => {
                    let ks: Vec<Value> = m.lock().unwrap().keys().cloned().map(Value::String).collect();
                    Ok(Value::List(Arc::new(Mutex::new(ks))))
                }
                "values" => {
                    let vs: Vec<Value> = m.lock().unwrap().values().cloned().collect();
                    Ok(Value::List(Arc::new(Mutex::new(vs))))
                }
                "remove" => {
                    let k = args[0].map_key_str()?;
                    Ok(match m.lock().unwrap().remove(&k) {
                        Some(v) => make_some(v),
                        None => make_none(),
                    })
                }
                "is_empty" => Ok(Value::Bool(m.lock().unwrap().is_empty())),
                "entries" => {
                    let es: Vec<Value> = m
                        .lock()
                        .unwrap()
                        .iter()
                        .map(|(k, v)| Value::Tuple(vec![Value::String(k.clone()), v.clone()]))
                        .collect();
                    Ok(Value::List(Arc::new(Mutex::new(es))))
                }
                _ => Err(format!("Unknown Map method `{}`", method)),
            },
            Value::Set(s) => match method {
                "insert" => Ok(Value::Bool(set_insert_val(&s, args[0].clone()))),
                "contains" => Ok(Value::Bool(set_contains_val(&s, &args[0]))),
                "remove" => Ok(Value::Bool(set_remove_val(&s, &args[0]))),
                "len" => Ok(Value::Int(s.lock().unwrap().len() as i64)),
                "is_empty" => Ok(Value::Bool(s.lock().unwrap().is_empty())),
                "to_list" => Ok(set_to_list_val(&s)),
                _ => Err(format!("Unknown Set method `{}`", method)),
            },
            Value::Channel(ch) => ch.dispatch_method(method, &args),
            Value::TaskScope(scope) => match method {
                "spawn" => {
                    if self.policy.denied.contains(&Capability::Concurrency) {
                        return Err(
                            "Security error [E0403]: Capability `Concurrency` was explicitly denied."
                                .into(),
                        );
                    }
                    scope.acquire_child_slot()?;
                    let global_slot = match try_acquire_task_slot() {
                        Ok(g) => g,
                        Err(e) => {
                            scope.release_child_slot();
                            return Err(e);
                        }
                    };
                    let Value::Closure { fn_name, captures } = args[0].deref_inner() else {
                        scope.release_child_slot();
                        return Err("`TaskScope.spawn` requires a function argument".into());
                    };
                    let cap_vals: Vec<Value> = captures.into_iter().map(|v| v.deep_clone()).collect();
                    let vm_clone = self.clone();
                    let sc = scope.clone();
                    let jh = std::thread::spawn(move || {
                        struct SlotGuard {
                            sc: Arc<SylaTaskScope>,
                            _g: syla_stdlib::ActiveTaskGuard,
                        }
                        impl Drop for SlotGuard {
                            fn drop(&mut self) {
                                self.sc.release_child_slot();
                            }
                        }
                        let _slot = SlotGuard {
                            sc: sc.clone(),
                            _g: global_slot,
                        };
                        let _cg = enter_cancel_token(Some(sc.token.clone()));
                        let res = vm_clone.dispatch_call(&fn_name, cap_vals, 0);
                        if let Err(ref e) = res {
                            sc.record_error(e.clone());
                        }
                        res
                    });
                    let th: TaskHandle = Arc::new(Mutex::new(Some(jh)));
                    scope.children.lock().unwrap().push(th.clone());
                    Ok(Value::Task(th))
                }
                "cancel" => Ok(Value::Bool(scope.token.cancel())),
                "is_cancelled" => Ok(Value::Bool(scope.token.is_cancelled())),
                "token" => Ok(Value::CancelToken(scope.token.clone())),
                "active_tasks" => Ok(Value::Int(
                    scope.in_flight.load(std::sync::atomic::Ordering::SeqCst) as i64,
                )),
                _ => Err(format!("Unknown TaskScope method `{}`", method)),
            },
            Value::CancelToken(tok) => match method {
                "cancel" => Ok(Value::Bool(tok.cancel())),
                "is_cancelled" => Ok(Value::Bool(tok.is_cancelled())),
                "check" => {
                    if tok.is_cancelled() {
                        Ok(make_err("Cancelled"))
                    } else {
                        Ok(make_ok(Value::Unit))
                    }
                }
                "child" => Ok(Value::CancelToken(tok.child())),
                "cancelled_async" => Ok(Value::Future(SylaFuture::new(FutureKind::CancelWait {
                    token: tok,
                }))),
                "run" => {
                    let Value::Closure { fn_name, captures } = args[0].deref_inner() else {
                        return Err("`CancellationToken.run` requires a function argument".into());
                    };
                    let _cg = enter_cancel_token(Some(tok.clone()));
                    self.dispatch_call(&fn_name, captures, depth + 1)
                }
                _ => Err(format!("Unknown CancellationToken method `{}`", method)),
            },
            Value::Future(fut) => match method {
                "poll" => {
                    let Value::Waker(waker) = args[0].deref_inner() else {
                        return Err("`Future.poll` expects a Waker argument".into());
                    };
                    self.poll_future(&fut, &waker, depth + 1)
                }
                "cancel" => Ok(Value::Bool(self.cancel_future(&fut))),
                "is_cancelled" => Ok(Value::Bool(fut.is_cancelled())),
                _ => Err(format!("Unknown Future method `{}`", method)),
            },
            Value::FutureExecutor(exec) => match method {
                "spawn" => {
                    let Value::Future(fut) = args[0].deref_inner() else {
                        return Err("`FutureExecutor.spawn` expects a Future argument".into());
                    };
                    Ok(Value::Future(exec.spawn_future(fut)))
                }
                "block_on" => {
                    let Value::Future(fut) = args[0].deref_inner() else {
                        return Err("`FutureExecutor.block_on` expects a Future argument".into());
                    };
                    self.executor_block_on(&exec, fut, depth + 1)
                }
                "step" => self.executor_step(&exec, depth + 1).map(Value::Bool),
                "run_until_idle" => self.executor_run_until_idle(&exec, depth + 1).map(Value::Int),
                "pending_count" => Ok(Value::Int(exec.pending_count() as i64)),
                "ready_count" => Ok(Value::Int(exec.ready_count() as i64)),
                _ => Err(format!("Unknown FutureExecutor method `{}`", method)),
            },
            Value::Waker(w) => match method {
                "wake" | "wake_by_ref" => {
                    w.wake();
                    Ok(Value::Unit)
                }
                "wake_count" => Ok(Value::Int(w.wake_count() as i64)),
                _ => Err(format!("Unknown Waker method `{}`", method)),
            },
            Value::Variant {
                choice,
                variant,
                payload,
            } => match method {
                "is_some" => Ok(Value::Bool(variant == "Some")),
                "is_none" => Ok(Value::Bool(variant == "None")),
                "is_ok" => Ok(Value::Bool(variant == "Ok")),
                "is_err" => Ok(Value::Bool(variant == "Err")),
                "unwrap" => {
                    if variant == "Some" || variant == "Ok" {
                        Ok(payload.first().cloned().unwrap_or(Value::Unit))
                    } else if variant == "None" {
                        Err("Called `unwrap()` on `None`".into())
                    } else {
                        let msg = payload.first().map(|v| v.display_str()).unwrap_or_default();
                        Err(format!("Called `unwrap()` on `Err({})`", msg))
                    }
                }
                "unwrap_or" => {
                    if variant == "Some" || variant == "Ok" {
                        Ok(payload.first().cloned().unwrap_or(Value::Unit))
                    } else {
                        Ok(args[0].clone())
                    }
                }
                "map" => {
                    if variant == "Some" || variant == "Ok" {
                        let inner = payload.first().cloned().unwrap_or(Value::Unit);
                        let mapped = self.invoke_closure(&args[0], inner, depth, "map")?;
                        Ok(if variant == "Some" {
                            make_some(mapped)
                        } else {
                            make_ok(mapped)
                        })
                    } else {
                        Ok(Value::Variant {
                            choice,
                            variant,
                            payload,
                        })
                    }
                }
                "map_err" => {
                    if variant == "Err" {
                        let inner = payload.first().cloned().unwrap_or(Value::Unit);
                        let mapped = self.invoke_closure(&args[0], inner, depth, "map_err")?;
                        Ok(Value::Variant {
                            choice: "Result".into(),
                            variant: "Err".into(),
                            payload: vec![mapped],
                        })
                    } else {
                        Ok(Value::Variant {
                            choice,
                            variant,
                            payload,
                        })
                    }
                }
                "and_then" => {
                    if variant == "Some" || variant == "Ok" {
                        let inner = payload.first().cloned().unwrap_or(Value::Unit);
                        self.invoke_closure(&args[0], inner, depth, "and_then")
                    } else {
                        Ok(Value::Variant {
                            choice,
                            variant,
                            payload,
                        })
                    }
                }
                "ok_or" => {
                    if variant == "Some" {
                        Ok(make_ok(payload.first().cloned().unwrap_or(Value::Unit)))
                    } else {
                        Ok(Value::Variant {
                            choice: "Result".into(),
                            variant: "Err".into(),
                            payload: vec![args[0].clone()],
                        })
                    }
                }
                "ok" => {
                    if variant == "Ok" {
                        Ok(make_some(payload.first().cloned().unwrap_or(Value::Unit)))
                    } else {
                        Ok(make_none())
                    }
                }
                "err" => {
                    if variant == "Err" {
                        Ok(make_some(payload.first().cloned().unwrap_or(Value::Unit)))
                    } else {
                        Ok(make_none())
                    }
                }
                "expect" => {
                    let msg = args[0].display_str();
                    if variant == "Some" || variant == "Ok" {
                        Ok(payload.first().cloned().unwrap_or(Value::Unit))
                    } else if variant == "None" {
                        Err(msg)
                    } else {
                        let inner = payload.first().map(|v| v.display_str()).unwrap_or_default();
                        Err(format!("{}: {}", msg, inner))
                    }
                }
                "context" => {
                    if variant == "Ok" {
                        Ok(Value::Variant {
                            choice,
                            variant,
                            payload,
                        })
                    } else {
                        let prefix = args[0].display_str();
                        let inner = payload.first().map(|v| v.display_str()).unwrap_or_default();
                        Ok(Value::Variant {
                            choice: "Result".into(),
                            variant: "Err".into(),
                            payload: vec![Value::String(format!("{}: {}", prefix, inner))],
                        })
                    }
                }
                _ => Err(format!("Unknown variant method `{}`", method)),
            },
            other => Err(format!(
                "Type `{}` has no method `{}`",
                other.type_name(),
                method
            )),
        }
    }

    fn invoke_closure(
        &self,
        callee: &Value,
        arg: Value,
        depth: usize,
        ctx: &str,
    ) -> Result<Value, String> {
        let Value::Closure { fn_name, captures } = callee.deref_inner() else {
            return Err(format!("`.{}` requires a function argument", ctx));
        };
        let mut call_args = captures;
        call_args.push(arg);
        self.dispatch_call(&fn_name, call_args, depth)
    }

    fn poll_future(
        &self,
        fut: &Arc<SylaFuture>,
        waker: &SylaWaker,
        depth: usize,
    ) -> Result<Value, String> {
        if fut.is_cancelled() {
            return Err("Future was cancelled".to_string());
        }
        if fut.is_completed() {
            return Err("Future polled after completion".to_string());
        }

        enum PollStep {
            StateMachine {
                poll_fn: String,
                captures: Vec<Value>,
                state: Value,
            },
            CustomPoll(Value),
            WithCancel {
                inner: Arc<SylaFuture>,
                token: Arc<syla_stdlib::SylaCancelToken>,
            },
            JoinPair {
                a: Arc<SylaFuture>,
                b: Arc<SylaFuture>,
                need_a: bool,
                need_b: bool,
            },
            JoinAll {
                futs: Vec<Arc<SylaFuture>>,
                need: Vec<bool>,
            },
            SelectPair {
                a: Arc<SylaFuture>,
                b: Arc<SylaFuture>,
            },
            Done(Value),
        }

        let step = {
            let mut g = fut.kind.lock().unwrap();
            match &mut *g {
                FutureKind::YieldNow { yielded } => {
                    if !*yielded {
                        *yielded = true;
                        drop(g);
                        waker.wake();
                        return Ok(make_poll_pending());
                    }
                    fut.completed.store(true, Ordering::SeqCst);
                    PollStep::Done(make_poll_ready(Value::Unit))
                }
                FutureKind::ReadyVal { val } => {
                    let v = val.take().unwrap_or(Value::Unit);
                    fut.completed.store(true, Ordering::SeqCst);
                    PollStep::Done(make_poll_ready(v))
                }
                FutureKind::StateMachine {
                    poll_fn,
                    captures,
                    state,
                } => PollStep::StateMachine {
                    poll_fn: poll_fn.clone(),
                    captures: captures.clone(),
                    state: state.clone(),
                },
                FutureKind::CustomPoll { closure } => PollStep::CustomPoll(closure.clone()),
                FutureKind::ChannelRecv { ch } => {
                    let ch = ch.clone();
                    drop(g);
                    return match ch.try_poll_recv(waker) {
                        Ok(Some(v)) => {
                            fut.completed.store(true, Ordering::SeqCst);
                            Ok(make_poll_ready(make_ok(v)))
                        }
                        Ok(None) => Ok(make_poll_pending()),
                        Err(e) => {
                            fut.completed.store(true, Ordering::SeqCst);
                            Ok(make_poll_ready(make_err(e)))
                        }
                    };
                }
                FutureKind::ChannelSend { ch, val } => {
                    let ch = ch.clone();
                    let taken = val.take().unwrap_or(Value::Unit);
                    drop(g);
                    return match ch.try_poll_send(taken, waker) {
                        PollSendResult::Sent => {
                            fut.completed.store(true, Ordering::SeqCst);
                            Ok(make_poll_ready(make_ok(Value::Unit)))
                        }
                        PollSendResult::Closed => {
                            fut.completed.store(true, Ordering::SeqCst);
                            Ok(make_poll_ready(make_err("Channel closed")))
                        }
                        PollSendResult::Full(v) => {
                            if let FutureKind::ChannelSend { val: slot, .. } =
                                &mut *fut.kind.lock().unwrap()
                            {
                                *slot = Some(v);
                            }
                            Ok(make_poll_pending())
                        }
                    };
                }
                FutureKind::CancelWait { token } => {
                    let token = token.clone();
                    drop(g);
                    if token.is_cancelled() {
                        fut.completed.store(true, Ordering::SeqCst);
                        return Ok(make_poll_ready(Value::Unit));
                    }
                    token.register_waker(waker);
                    return Ok(make_poll_pending());
                }
                FutureKind::WithCancel { inner, token } => PollStep::WithCancel {
                    inner: inner.clone(),
                    token: token.clone(),
                },
                FutureKind::JoinPair {
                    a,
                    b,
                    res_a,
                    res_b,
                } => PollStep::JoinPair {
                    a: a.clone(),
                    b: b.clone(),
                    need_a: res_a.is_none(),
                    need_b: res_b.is_none(),
                },
                FutureKind::JoinAll { futs, results } => PollStep::JoinAll {
                    futs: futs.clone(),
                    need: results.iter().map(|r| r.is_none()).collect(),
                },
                FutureKind::SelectPair { a, b } => PollStep::SelectPair {
                    a: a.clone(),
                    b: b.clone(),
                },
                FutureKind::JoinTask { slot, .. } => {
                    let slot = slot.clone();
                    drop(g);
                    let mut sg = slot.lock().unwrap();
                    if let Some(res) = sg.result.clone() {
                        drop(sg);
                        fut.completed.store(true, Ordering::SeqCst);
                        return match res {
                            Ok(v) => Ok(make_poll_ready(v)),
                            Err(e) => Err(e),
                        };
                    }
                    sg.join_waker = Some(waker.clone());
                    return Ok(make_poll_pending());
                }
            }
        };

        match step {
            PollStep::Done(v) => Ok(v),
            PollStep::StateMachine {
                poll_fn,
                captures,
                state,
            } => {
                let mut call_args = captures;
                call_args.push(state);
                call_args.push(Value::Waker(waker.clone()));
                let poll_res = self.dispatch_call(&poll_fn, call_args, depth + 1)?;
                if matches!(&poll_res, Value::Variant { variant, .. } if variant == "Ready") {
                    fut.completed.store(true, Ordering::SeqCst);
                }
                Ok(poll_res)
            }
            PollStep::CustomPoll(closure) => {
                let poll_res = self.invoke_closure(
                    &closure,
                    Value::Waker(waker.clone()),
                    depth,
                    "from_poll",
                )?;
                if matches!(&poll_res, Value::Variant { variant, .. } if variant == "Ready") {
                    fut.completed.store(true, Ordering::SeqCst);
                }
                Ok(poll_res)
            }
            PollStep::WithCancel { inner, token } => {
                if token.is_cancelled() {
                    let _ = self.cancel_future(&inner);
                    fut.completed.store(true, Ordering::SeqCst);
                    return Ok(make_poll_ready(make_err("Cancelled")));
                }
                token.register_waker(waker);
                match self.poll_future(&inner, waker, depth + 1)? {
                    Value::Variant {
                        variant,
                        mut payload,
                        ..
                    } if variant == "Ready" => {
                        let v = payload.pop().unwrap_or(Value::Unit);
                        fut.completed.store(true, Ordering::SeqCst);
                        Ok(make_poll_ready(make_ok(v)))
                    }
                    _ => {
                        if token.is_cancelled() {
                            let _ = self.cancel_future(&inner);
                            fut.completed.store(true, Ordering::SeqCst);
                            Ok(make_poll_ready(make_err("Cancelled")))
                        } else {
                            Ok(make_poll_pending())
                        }
                    }
                }
            }
            PollStep::JoinPair {
                a,
                b,
                need_a,
                need_b,
            } => {
                let mut got_a = None;
                let mut got_b = None;
                if need_a
                    && let Value::Variant {
                        variant,
                        mut payload,
                        ..
                    } = self.poll_future(&a, waker, depth + 1)?
                    && variant == "Ready"
                {
                    got_a = Some(payload.pop().unwrap_or(Value::Unit));
                }
                if need_b
                    && let Value::Variant {
                        variant,
                        mut payload,
                        ..
                    } = self.poll_future(&b, waker, depth + 1)?
                    && variant == "Ready"
                {
                    got_b = Some(payload.pop().unwrap_or(Value::Unit));
                }
                let mut g = fut.kind.lock().unwrap();
                if let FutureKind::JoinPair { res_a, res_b, .. } = &mut *g {
                    if let Some(va) = got_a {
                        *res_a = Some(va);
                    }
                    if let Some(vb) = got_b {
                        *res_b = Some(vb);
                    }
                    if res_a.is_some() && res_b.is_some() {
                        let va = res_a.take().unwrap_or(Value::Unit);
                        let vb = res_b.take().unwrap_or(Value::Unit);
                        fut.completed.store(true, Ordering::SeqCst);
                        return Ok(make_poll_ready(Value::Tuple(vec![va, vb])));
                    }
                }
                Ok(make_poll_pending())
            }
            PollStep::JoinAll { futs, need } => {
                let mut updates = Vec::new();
                for (i, (f, &is_pending)) in futs.iter().zip(need.iter()).enumerate() {
                    if is_pending
                        && let Value::Variant {
                            variant,
                            mut payload,
                            ..
                        } = self.poll_future(f, waker, depth + 1)?
                        && variant == "Ready"
                    {
                        updates.push((i, payload.pop().unwrap_or(Value::Unit)));
                    }
                }
                let mut g = fut.kind.lock().unwrap();
                if let FutureKind::JoinAll { results, .. } = &mut *g {
                    for (i, v) in updates {
                        results[i] = Some(v);
                    }
                    if results.iter().all(|r| r.is_some()) {
                        let out: Vec<Value> = results
                            .iter_mut()
                            .map(|r| r.take().unwrap_or(Value::Unit))
                            .collect();
                        fut.completed.store(true, Ordering::SeqCst);
                        return Ok(make_poll_ready(Value::List(Arc::new(Mutex::new(out)))));
                    }
                }
                Ok(make_poll_pending())
            }
            PollStep::SelectPair { a, b } => {
                if let Value::Variant {
                    variant,
                    mut payload,
                    ..
                } = self.poll_future(&a, waker, depth + 1)?
                    && variant == "Ready"
                {
                    let _ = self.cancel_future(&b);
                    fut.completed.store(true, Ordering::SeqCst);
                    return Ok(make_poll_ready(payload.pop().unwrap_or(Value::Unit)));
                }
                if let Value::Variant {
                    variant,
                    mut payload,
                    ..
                } = self.poll_future(&b, waker, depth + 1)?
                    && variant == "Ready"
                {
                    let _ = self.cancel_future(&a);
                    fut.completed.store(true, Ordering::SeqCst);
                    return Ok(make_poll_ready(payload.pop().unwrap_or(Value::Unit)));
                }
                Ok(make_poll_pending())
            }
        }
    }

    fn cancel_future(&self, fut: &Arc<SylaFuture>) -> bool {
        if fut.is_completed() {
            return false;
        }
        let was = fut.cancelled.swap(true, Ordering::SeqCst);
        enum ChildCancel {
            None,
            One(Arc<SylaFuture>),
            Two(Arc<SylaFuture>, Arc<SylaFuture>),
            Many(Vec<Arc<SylaFuture>>),
            Join(Weak<SylaExecutorInner>, usize, Arc<Mutex<syla_stdlib::SpawnSlot>>),
        }
        let child = {
            let g = fut.kind.lock().unwrap();
            match &*g {
                FutureKind::StateMachine { state, .. } => {
                    if let Value::List(l) = state
                        && let Some(Value::Future(c)) = l.lock().unwrap().get(2).cloned()
                    {
                        ChildCancel::One(c)
                    } else {
                        ChildCancel::None
                    }
                }
                FutureKind::WithCancel { inner, .. } => ChildCancel::One(inner.clone()),
                FutureKind::JoinPair { a, b, .. } | FutureKind::SelectPair { a, b } => {
                    ChildCancel::Two(a.clone(), b.clone())
                }
                FutureKind::JoinAll { futs, .. } => ChildCancel::Many(futs.clone()),
                FutureKind::JoinTask {
                    exec,
                    task_id,
                    slot,
                } => ChildCancel::Join(exec.clone(), *task_id, slot.clone()),
                _ => ChildCancel::None,
            }
        };
        match child {
            ChildCancel::None => {}
            ChildCancel::One(c) => {
                let _ = self.cancel_future(&c);
            }
            ChildCancel::Two(a, b) => {
                let _ = self.cancel_future(&a);
                let _ = self.cancel_future(&b);
            }
            ChildCancel::Many(fs) => {
                for f in fs {
                    let _ = self.cancel_future(&f);
                }
            }
            ChildCancel::Join(weak_exec, task_id, slot) => {
                if let Some(ex) = weak_exec.upgrade() {
                    let removed = {
                        let mut st = ex.state.lock().unwrap();
                        st.tasks.remove(&task_id).map(|t| t.future)
                    };
                    if let Some(tf) = removed {
                        let _ = self.cancel_future(&tf);
                    }
                }
                let jw = {
                    let mut sg = slot.lock().unwrap();
                    if sg.result.is_none() {
                        sg.result = Some(Err("Future was cancelled".to_string()));
                    }
                    sg.join_waker.take()
                };
                if let Some(w) = jw {
                    w.wake();
                }
            }
        }
        !was
    }

    fn executor_step(&self, exec: &SylaFutureExecutor, depth: usize) -> Result<bool, String> {
        let picked = {
            let mut st = exec.state.lock().unwrap();
            let mut found = None;
            while let Some(task_id) = st.ready_queue.pop_front() {
                if let Some(task) = st.tasks.get_mut(&task_id) {
                    task.in_ready_queue = false;
                    found = Some((task_id, task.future.clone(), task.slot.clone()));
                    break;
                }
            }
            found
        };
        let Some((task_id, fut, slot)) = picked else {
            return Ok(false);
        };
        if fut.is_cancelled() {
            exec.state.lock().unwrap().tasks.remove(&task_id);
            let jw = {
                let mut sg = slot.lock().unwrap();
                if sg.result.is_none() {
                    sg.result = Some(Err("Future was cancelled".to_string()));
                }
                sg.join_waker.take()
            };
            if let Some(w) = jw {
                w.wake();
            }
            return Ok(true);
        }
        let waker = SylaWakerInner::for_task(exec, task_id);
        let _exec_guard = enter_executor(Some(exec.clone()));
        match self.poll_future(&fut, &waker, depth) {
            Ok(Value::Variant { variant, .. }) if variant == "Pending" => {
                if fut.is_cancelled() {
                    exec.state.lock().unwrap().tasks.remove(&task_id);
                    let jw = {
                        let mut sg = slot.lock().unwrap();
                        if sg.result.is_none() {
                            sg.result = Some(Err("Future was cancelled".to_string()));
                        }
                        sg.join_waker.take()
                    };
                    if let Some(w) = jw {
                        w.wake();
                    }
                }
                Ok(true)
            }
            Ok(Value::Variant {
                variant,
                mut payload,
                ..
            }) if variant == "Ready" => {
                let val = payload.pop().unwrap_or(Value::Unit);
                exec.state.lock().unwrap().tasks.remove(&task_id);
                let jw = {
                    let mut sg = slot.lock().unwrap();
                    sg.result = Some(Ok(val));
                    sg.join_waker.take()
                };
                if let Some(w) = jw {
                    w.wake();
                }
                Ok(true)
            }
            Ok(other) => {
                exec.state.lock().unwrap().tasks.remove(&task_id);
                let err = format!("`Future.poll` returned non-Poll `{}`", other.type_name());
                let jw = {
                    let mut sg = slot.lock().unwrap();
                    sg.result = Some(Err(err));
                    sg.join_waker.take()
                };
                if let Some(w) = jw {
                    w.wake();
                }
                Ok(true)
            }
            Err(e) => {
                exec.state.lock().unwrap().tasks.remove(&task_id);
                let jw = {
                    let mut sg = slot.lock().unwrap();
                    sg.result = Some(Err(e));
                    sg.join_waker.take()
                };
                if let Some(w) = jw {
                    w.wake();
                }
                Ok(true)
            }
        }
    }

    fn executor_run_until_idle(
        &self,
        exec: &SylaFutureExecutor,
        depth: usize,
    ) -> Result<i64, String> {
        let mut steps: i64 = 0;
        const MAX_ASYNC_STEPS: i64 = 5_000_000;
        while self.executor_step(exec, depth)? {
            steps += 1;
            if steps > MAX_ASYNC_STEPS {
                return Err("Async executor exceeded step limit (possible infinite yield loop)".into());
            }
        }
        Ok(steps)
    }

    fn executor_block_on(
        &self,
        exec: &SylaFutureExecutor,
        fut: Arc<SylaFuture>,
        depth: usize,
    ) -> Result<Value, String> {
        let (_join, slot) = exec.spawn_future_with_slot(fut);
        let mut steps: usize = 0;
        const MAX_ASYNC_STEPS: usize = 5_000_000;
        loop {
            if let Some(res) = slot.lock().unwrap().result.clone() {
                return res;
            }
            if self.executor_step(exec, depth)? {
                steps += 1;
                if steps > MAX_ASYNC_STEPS {
                    return Err("Async executor exceeded step limit (possible infinite loop)".into());
                }
                continue;
            }
            if active_task_count() == 0 {
                return Err(
                    "Async executor deadlocked: root future is pending with no runnable tasks remaining"
                        .into(),
                );
            }
            let st = exec.state.lock().unwrap();
            if st.ready_queue.is_empty() && slot.lock().unwrap().result.is_none() {
                let _ = exec.cv.wait_timeout(st, Duration::from_millis(5)).unwrap();
            }
        }
    }
}

fn eval_unary(op: UnaryOp, v: &Value) -> Result<Value, String> {
    match (op, v.deref_inner()) {
        (UnaryOp::Neg, Value::Int(i)) => Ok(Value::Int(i.wrapping_neg())),
        (UnaryOp::Neg, Value::Float(f)) => Ok(Value::Float(-f)),
        (UnaryOp::Not, Value::Bool(b)) => Ok(Value::Bool(!b)),
        _ => Err(format!("Invalid unary op `{:?}` on `{}`", op, v.type_name())),
    }
}

fn eval_cast(v: &Value, target: &CastKind) -> Result<Value, String> {
    let val = v.deref_inner();
    match target {
        CastKind::Int => match val {
            Value::Int(i) => Ok(Value::Int(i)),
            Value::Float(f) => {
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
                .map_err(|e| e.to_string()),
            _ => Err(format!("Cannot cast `{}` to Integer", val.type_name())),
        },
        CastKind::Float => match val {
            Value::Float(f) => Ok(Value::Float(f)),
            Value::Int(i) => Ok(Value::Float(i as f64)),
            Value::String(s) => s
                .trim()
                .parse::<f64>()
                .map(Value::Float)
                .map_err(|e| e.to_string()),
            _ => Err(format!("Cannot cast `{}` to Float", val.type_name())),
        },
        CastKind::Bool => match val {
            Value::Bool(b) => Ok(Value::Bool(b)),
            Value::Int(i) => Ok(Value::Bool(i != 0)),
            _ => Err(format!("Cannot cast `{}` to Boolean", val.type_name())),
        },
        CastKind::String => Ok(Value::String(val.display_str())),
        CastKind::Char => match val {
            Value::Char(c) => Ok(Value::Char(c)),
            Value::Int(i) => u32::try_from(i)
                .ok()
                .and_then(char::from_u32)
                .map(Value::Char)
                .ok_or_else(|| "Invalid Unicode scalar value".to_string()),
            _ => Err(format!("Cannot cast `{}` to Character", val.type_name())),
        },
    }
}

fn eval_binop(op: BinaryOp, left: &Value, right: &Value) -> Result<Value, String> {
    let l = left.deref_inner();
    let r = right.deref_inner();
    match (&l, &r) {
        (Value::Int(a), Value::Int(b)) => match op {
            BinaryOp::Add => Ok(Value::Int(a.wrapping_add(*b))),
            BinaryOp::Sub => Ok(Value::Int(a.wrapping_sub(*b))),
            BinaryOp::Mul => Ok(Value::Int(a.wrapping_mul(*b))),
            BinaryOp::Div => {
                if *b == 0 {
                    Err("Runtime error: division by zero".into())
                } else if *a == i64::MIN && *b == -1 {
                    Err("Runtime error: signed integer division overflow".into())
                } else {
                    Ok(Value::Int(a.wrapping_div(*b)))
                }
            }
            BinaryOp::Mod => {
                if *b == 0 {
                    Err("Runtime error: modulo by zero".into())
                } else {
                    Ok(Value::Int(a.wrapping_rem(*b)))
                }
            }
            BinaryOp::Pow => {
                if *b < 0 {
                    Err("Runtime error: negative exponent for integer power (convert operands to Float)".into())
                } else {
                    let mut base = *a;
                    let mut exp = *b as u64;
                    let mut acc: i64 = 1;
                    while exp > 0 {
                        if (exp & 1) != 0 {
                            acc = acc.wrapping_mul(base);
                        }
                        exp >>= 1;
                        if exp > 0 {
                            base = base.wrapping_mul(base);
                        }
                    }
                    Ok(Value::Int(acc))
                }
            }
            BinaryOp::Eq => Ok(Value::Bool(a == b)),
            BinaryOp::NotEq => Ok(Value::Bool(a != b)),
            BinaryOp::Lt => Ok(Value::Bool(a < b)),
            BinaryOp::LtEq => Ok(Value::Bool(a <= b)),
            BinaryOp::Gt => Ok(Value::Bool(a > b)),
            BinaryOp::GtEq => Ok(Value::Bool(a >= b)),
            _ => Err(format!("Invalid integer operator `{}`", op.symbol())),
        },
        (Value::Float(a), Value::Float(b)) => match op {
            BinaryOp::Add => Ok(Value::Float(a + b)),
            BinaryOp::Sub => Ok(Value::Float(a - b)),
            BinaryOp::Mul => Ok(Value::Float(a * b)),
            BinaryOp::Div => {
                if *b == 0.0 {
                    Err("Runtime error: floating-point division by zero".into())
                } else {
                    Ok(Value::Float(a / b))
                }
            }
            BinaryOp::Mod => Ok(Value::Float(a % b)),
            BinaryOp::Pow => Ok(Value::Float(a.powf(*b))),
            BinaryOp::Eq => Ok(Value::Bool(a == b)),
            BinaryOp::NotEq => Ok(Value::Bool(a != b)),
            BinaryOp::Lt => Ok(Value::Bool(a < b)),
            BinaryOp::LtEq => Ok(Value::Bool(a <= b)),
            BinaryOp::Gt => Ok(Value::Bool(a > b)),
            BinaryOp::GtEq => Ok(Value::Bool(a >= b)),
            _ => Err(format!("Invalid float operator `{}`", op.symbol())),
        },
        (Value::String(a), Value::String(b)) => match op {
            BinaryOp::Add => Ok(Value::String(format!("{}{}", a, b))),
            BinaryOp::Eq => Ok(Value::Bool(a == b)),
            BinaryOp::NotEq => Ok(Value::Bool(a != b)),
            BinaryOp::Lt => Ok(Value::Bool(a < b)),
            BinaryOp::LtEq => Ok(Value::Bool(a <= b)),
            BinaryOp::Gt => Ok(Value::Bool(a > b)),
            BinaryOp::GtEq => Ok(Value::Bool(a >= b)),
            _ => Err(format!("Invalid string operator `{}`", op.symbol())),
        },
        (Value::Char(a), Value::Char(b)) => match op {
            BinaryOp::Eq => Ok(Value::Bool(a == b)),
            BinaryOp::NotEq => Ok(Value::Bool(a != b)),
            BinaryOp::Lt => Ok(Value::Bool(a < b)),
            BinaryOp::LtEq => Ok(Value::Bool(a <= b)),
            BinaryOp::Gt => Ok(Value::Bool(a > b)),
            BinaryOp::GtEq => Ok(Value::Bool(a >= b)),
            _ => Err(format!("Invalid character operator `{}`", op.symbol())),
        },
        (Value::Bool(a), Value::Bool(b)) => match op {
            BinaryOp::Eq => Ok(Value::Bool(a == b)),
            BinaryOp::NotEq => Ok(Value::Bool(a != b)),
            BinaryOp::And => Ok(Value::Bool(*a && *b)),
            BinaryOp::Or => Ok(Value::Bool(*a || *b)),
            _ => Err(format!("Invalid boolean operator `{}`", op.symbol())),
        },
        _ => match op {
            BinaryOp::Eq => Ok(Value::Bool(l == r)),
            BinaryOp::NotEq => Ok(Value::Bool(l != r)),
            _ => Err(format!(
                "Type mismatch at runtime: `{}` {} `{}`",
                l.type_name(),
                op.symbol(),
                r.type_name()
            )),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;
    use syla_ir::BasicBlock;
    use syla_stdlib::make_err;

    fn run_single_fn(funcs: Vec<IrFunction>, main_fn: usize) -> Result<VmResult, String> {
        let module = IrModule {
            exports: vec![],
            functions: funcs,
            main_fn,
            capabilities: HashSet::new(),
            extern_fns: Vec::new(),
            extern_sigs: Vec::new(),
            tests: Vec::new(),
        };
        execute(&module, RuntimePolicy::default(), false)
    }

    #[test]
    fn vm_dispatches_set_map_text_and_combinators() {
        // fn inc(x) -> x + 1
        let inc_fn = IrFunction {
            name: "inc".into(),
            params: vec!["x".into()],
            num_captures: 0,
            num_regs: 3,
            blocks: vec![BasicBlock {
                id: 0,
                instrs: vec![
                    IrInstr::LoadConst { dst: 1, value: IrConst::Int(1) },
                    IrInstr::BinOp { dst: 2, op: BinaryOp::Add, left: 0, right: 1 },
                ],
                terminator: Terminator::Return(Some(2)),
            }],
        };

        // fn main() tests Set, Map, String, Option/Result combinators
        let main = IrFunction {
            name: "__main".into(),
            params: vec![],
            num_captures: 0,
            num_regs: 20,
            blocks: vec![BasicBlock {
                id: 0,
                instrs: vec![
                    IrInstr::Call { dst: 0, callee: CallTarget::Named("Set::new".into()), args: vec![] },
                    IrInstr::LoadConst { dst: 1, value: IrConst::Int(20) },
                    IrInstr::LoadConst { dst: 2, value: IrConst::Int(10) },
                    IrInstr::CallMethod { dst: 3, receiver: 0, method: "insert".into(), args: vec![1] },
                    IrInstr::CallMethod { dst: 3, receiver: 0, method: "insert".into(), args: vec![2] },
                    IrInstr::CallMethod { dst: 4, receiver: 0, method: "to_list".into(), args: vec![] },
                    IrInstr::Yield { src: 4 },
                    // Map remove / is_empty / entries
                    IrInstr::LoadConst { dst: 5, value: IrConst::String("a".into()) },
                    IrInstr::LoadConst { dst: 6, value: IrConst::Int(7) },
                    IrInstr::MakeMap { dst: 7, pairs: vec![(5, 6)] },
                    IrInstr::CallMethod { dst: 8, receiver: 7, method: "entries".into(), args: vec![] },
                    IrInstr::Yield { src: 8 },
                    IrInstr::CallMethod { dst: 9, receiver: 7, method: "remove".into(), args: vec![5] },
                    IrInstr::CallMethod { dst: 10, receiver: 9, method: "unwrap".into(), args: vec![] },
                    IrInstr::Yield { src: 10 },
                    IrInstr::CallMethod { dst: 11, receiver: 7, method: "is_empty".into(), args: vec![] },
                    IrInstr::Yield { src: 11 },
                    // Text methods
                    IrInstr::LoadConst { dst: 12, value: IrConst::String("a\nb".into()) },
                    IrInstr::CallMethod { dst: 13, receiver: 12, method: "lines".into(), args: vec![] },
                    IrInstr::Yield { src: 13 },
                    IrInstr::LoadConst { dst: 14, value: IrConst::String("ha".into()) },
                    IrInstr::LoadConst { dst: 15, value: IrConst::Int(3) },
                    IrInstr::CallMethod { dst: 16, receiver: 14, method: "repeat".into(), args: vec![15] },
                    IrInstr::Yield { src: 16 },
                    // Option.map
                    IrInstr::MakeVariant { dst: 17, choice: "Option".into(), variant: "Some".into(), payload: vec![6] },
                    IrInstr::MakeClosure { dst: 18, fn_name: "inc".into(), captures: vec![] },
                    IrInstr::CallMethod { dst: 19, receiver: 17, method: "map".into(), args: vec![18] },
                    IrInstr::Yield { src: 19 },
                ],
                terminator: Terminator::Return(None),
            }],
        };

        let res = run_single_fn(vec![inc_fn, main], 1).unwrap();
        assert_eq!(
            res.yielded,
            vec!["[10, 20]", "[(\"a\", 7)]", "7", "true", "[\"a\", \"b\"]", "hahaha", "Some(8)"]
        );
    }

    #[test]
    fn vm_result_combinators_and_unwrap_errors() {
        let map_fn = IrFunction {
            name: "wrap_err".into(),
            params: vec!["e".into()],
            num_captures: 0,
            num_regs: 3,
            blocks: vec![BasicBlock {
                id: 0,
                instrs: vec![
                    IrInstr::LoadConst { dst: 1, value: IrConst::String("ERR:".into()) },
                    IrInstr::BinOp { dst: 2, op: BinaryOp::Add, left: 1, right: 0 },
                ],
                terminator: Terminator::Return(Some(2)),
            }],
        };
        let main = IrFunction {
            name: "__main".into(),
            params: vec![],
            num_captures: 0,
            num_regs: 6,
            blocks: vec![BasicBlock {
                id: 0,
                instrs: vec![
                    IrInstr::LoadConst { dst: 0, value: IrConst::String("boom".into()) },
                    IrInstr::MakeVariant { dst: 1, choice: "Result".into(), variant: "Err".into(), payload: vec![0] },
                    IrInstr::MakeClosure { dst: 2, fn_name: "wrap_err".into(), captures: vec![] },
                    IrInstr::CallMethod { dst: 3, receiver: 1, method: "map_err".into(), args: vec![2] },
                    IrInstr::Yield { src: 3 },
                    IrInstr::CallMethod { dst: 4, receiver: 3, method: "unwrap".into(), args: vec![] },
                ],
                terminator: Terminator::Return(None),
            }],
        };
        let err = run_single_fn(vec![map_fn, main], 1).unwrap_err();
        assert!(err.contains("ERR:boom"), "got: {}", err);
        assert_eq!(make_err("x").type_name(), "Choice");
    }

    #[test]
    fn vm_dynamic_signals_and_cooperative_async_interleaving() {
        // Test reactive::computed dynamic branch rewiring, cycle detection, dispose, and generic strings
        let comp_fn = IrFunction {
            name: "__dyn_comp".into(),
            params: vec!["flag".into(), "left".into(), "right".into(), "evals".into()],
            num_captures: 4,
            num_regs: 9,
            blocks: vec![
                BasicBlock {
                    id: 0,
                    instrs: vec![
                        IrInstr::LoadConst { dst: 4, value: IrConst::Int(1) },
                        IrInstr::CallMethod { dst: 5, receiver: 3, method: "send".into(), args: vec![4] },
                        IrInstr::Call { dst: 6, callee: CallTarget::Named("reactive::get".into()), args: vec![0] },
                    ],
                    terminator: Terminator::Branch { cond: 6, then_bb: 1, else_bb: 2 },
                },
                BasicBlock {
                    id: 1,
                    instrs: vec![
                        IrInstr::Call { dst: 7, callee: CallTarget::Named("reactive::get".into()), args: vec![1] },
                    ],
                    terminator: Terminator::Return(Some(7)),
                },
                BasicBlock {
                    id: 2,
                    instrs: vec![
                        IrInstr::Call { dst: 8, callee: CallTarget::Named("reactive::get".into()), args: vec![2] },
                    ],
                    terminator: Terminator::Return(Some(8)),
                },
            ],
        };
        let main = IrFunction {
            name: "__main".into(),
            params: vec![],
            num_captures: 0,
            num_regs: 24,
            blocks: vec![BasicBlock {
                id: 0,
                instrs: vec![
                    IrInstr::Call { dst: 0, callee: CallTarget::Named("Channel::new".into()), args: vec![] },
                    IrInstr::LoadConst { dst: 1, value: IrConst::Bool(true) },
                    IrInstr::Call { dst: 2, callee: CallTarget::Named("reactive::cell".into()), args: vec![1] },
                    IrInstr::LoadConst { dst: 3, value: IrConst::String("L1".into()) },
                    IrInstr::Call { dst: 4, callee: CallTarget::Named("reactive::cell".into()), args: vec![3] },
                    IrInstr::LoadConst { dst: 5, value: IrConst::String("R1".into()) },
                    IrInstr::Call { dst: 6, callee: CallTarget::Named("reactive::cell".into()), args: vec![5] },
                    IrInstr::MakeClosure { dst: 7, fn_name: "__dyn_comp".into(), captures: vec![2, 4, 6, 0] },
                    IrInstr::Call { dst: 8, callee: CallTarget::Named("reactive::computed".into()), args: vec![7] },
                    IrInstr::Call { dst: 9, callee: CallTarget::Named("reactive::get".into()), args: vec![8] },
                    IrInstr::Yield { src: 9 },
                    // Modify inactive branch `right` -> cached dyn signal does NOT re-evaluate
                    IrInstr::LoadConst { dst: 10, value: IrConst::String("R2".into()) },
                    IrInstr::Call { dst: 11, callee: CallTarget::Named("reactive::set".into()), args: vec![6, 10] },
                    IrInstr::Call { dst: 12, callee: CallTarget::Named("reactive::get".into()), args: vec![8] },
                    IrInstr::Yield { src: 12 },
                    IrInstr::CallMethod { dst: 13, receiver: 0, method: "len".into(), args: vec![] },
                    IrInstr::Yield { src: 13 },
                    // Flip flag -> rewires dependency to `right`, stops tracking `left`
                    IrInstr::LoadConst { dst: 14, value: IrConst::Bool(false) },
                    IrInstr::Call { dst: 15, callee: CallTarget::Named("reactive::set".into()), args: vec![2, 14] },
                    IrInstr::Call { dst: 16, callee: CallTarget::Named("reactive::get".into()), args: vec![8] },
                    IrInstr::Yield { src: 16 },
                    IrInstr::LoadConst { dst: 17, value: IrConst::String("L2".into()) },
                    IrInstr::Call { dst: 18, callee: CallTarget::Named("reactive::set".into()), args: vec![4, 17] },
                    IrInstr::Call { dst: 19, callee: CallTarget::Named("reactive::get".into()), args: vec![8] },
                    IrInstr::Yield { src: 19 },
                    IrInstr::CallMethod { dst: 20, receiver: 0, method: "len".into(), args: vec![] },
                    IrInstr::Yield { src: 20 },
                    // Dispose computed signal cleanly
                    IrInstr::Call { dst: 21, callee: CallTarget::Named("reactive::dispose".into()), args: vec![8] },
                    // Cooperative channel + yield_now + FutureExecutor interleaving
                    IrInstr::Call { dst: 22, callee: CallTarget::Named("async::yield_now".into()), args: vec![] },
                    IrInstr::Call { dst: 23, callee: CallTarget::Named("async::block_on".into()), args: vec![22] },
                ],
                terminator: Terminator::Return(Some(23)),
            }],
        };
        let res = run_single_fn(vec![comp_fn, main], 1).unwrap();
        assert_eq!(res.yielded, vec!["L1", "L1", "1", "R2", "R2", "2"]);
    }
}
