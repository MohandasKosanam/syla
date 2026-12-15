//! M4 Cooperative Async Runtime Tests: Future<T>, async fn / async {} state-machine
//! lowering, FutureExecutor, Waker, combinators, Channel async ops, cancellation,
//! deadlock rejection, and four-backend parity (VM, Native, C99, WASM).

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::{SystemTime, UNIX_EPOCH};

fn syla_bin() -> &'static str {
    env!("CARGO_BIN_EXE_syla")
}

fn work_dir(tag: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    // A process-local counter makes every directory unique even when two
    // parallel tests read the same coarse clock value (seen on macOS CI).
    use std::sync::atomic::{AtomicUsize, Ordering};
    static NEXT_DIR: AtomicUsize = AtomicUsize::new(0);
    let nanos = nanos
        .wrapping_mul(65536)
        .wrapping_add(NEXT_DIR.fetch_add(1, Ordering::Relaxed) as u128);
    let dir = std::env::temp_dir().join(format!("syla_async_{}_{}_{}", tag, std::process::id(), nanos));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("create work dir");
    dir
}

fn write_prog(dir: &Path, src: &str) -> PathBuf {
    let p = dir.join("main.syla");
    fs::write(&p, src).expect("write program");
    p
}

fn out_lines(out: &Output) -> Vec<String> {
    String::from_utf8_lossy(&out.stdout)
        .replace("\r\n", "\n")
        .trim()
        .lines()
        .map(|l| l.to_string())
        .collect()
}

fn run_vm(prog: &Path) -> Output {
    Command::new(syla_bin())
        .args(["run", prog.to_str().unwrap()])
        .output()
        .expect("run vm")
}

fn run_native(prog: &Path, dir: &Path, name: &str) -> Output {
    let exe = dir.join(if cfg!(windows) {
        format!("{}_nat.exe", name)
    } else {
        format!("{}_nat", name)
    });
    let build = Command::new(syla_bin())
        .args(["build", prog.to_str().unwrap(), "--target", "native", "-o", exe.to_str().unwrap()])
        .output()
        .expect("build native");
    assert!(
        build.status.success(),
        "native build failed:\n{}",
        String::from_utf8_lossy(&build.stderr)
    );
    Command::new(&exe).output().expect("exec native")
}

fn run_c99(prog: &Path, dir: &Path, name: &str) -> Option<Output> {
    let exe = dir.join(if cfg!(windows) {
        format!("{}_c99.exe", name)
    } else {
        format!("{}_c99", name)
    });
    let build = Command::new(syla_bin())
        .args(["build", prog.to_str().unwrap(), "--target", "native-c", "-o", exe.to_str().unwrap()])
        .output()
        .expect("build c99");
    if build.status.success() {
        Some(Command::new(&exe).output().expect("exec c99"))
    } else if std::env::var("SYLA_REQUIRE_CC").as_deref() == Ok("1") {
        panic!(
            "SYLA_REQUIRE_CC=1 but C99 build failed:\n{}",
            String::from_utf8_lossy(&build.stderr)
        );
    } else {
        let err = String::from_utf8_lossy(&build.stderr);
        assert!(err.contains("No C99 compiler found"), "unexpected C99 build failure:\n{}", err);
        None
    }
}

fn run_wasm(prog: &Path, dir: &Path, name: &str, single_threaded_profile: bool) -> Output {
    let wasm = dir.join(format!("{}.wasm", name));
    let mut args = vec!["build", prog.to_str().unwrap(), "--target", "wasm"];
    if single_threaded_profile {
        args.push("--execution-profile");
        args.push("single-threaded");
    }
    args.push("-o");
    args.push(wasm.to_str().unwrap());
    let build = Command::new(syla_bin()).args(&args).output().expect("build wasm");
    assert!(
        build.status.success(),
        "wasm build failed:\n{}",
        String::from_utf8_lossy(&build.stderr)
    );
    let runner = dir.join(format!("{}_run.cjs", name));
    fs::write(
        &runner,
        r#"
const fs = require('fs');
const bytes = fs.readFileSync(process.argv[2]);
let mem = null;
const dec = new TextDecoder('utf-8');
const env = {
  syla_yield_i64: (v) => console.log(String(v)),
  syla_yield_f64: (v) => console.log(Number.isInteger(v) ? v.toFixed(1) : String(v)),
  syla_yield_bool: (v) => console.log(v !== 0 ? 'true' : 'false'),
  syla_yield_str: (ptr, len) => {
    const view = new Uint8Array(mem.buffer, ptr, len);
    console.log(dec.decode(view));
  },
};
WebAssembly.instantiate(bytes, { env }).then(({ instance }) => {
  mem = instance.exports.memory;
  instance.exports._start();
}).catch((err) => {
  console.error(String(err));
  process.exit(1);
});
"#,
    )
    .expect("write runner");
    Command::new("node")
        .args([runner.to_str().unwrap(), wasm.to_str().unwrap()])
        .output()
        .expect("run node")
}

#[test]
fn interleaved_cooperative_suspension_and_async_channels_four_backend_parity() {
    let src = r#"Edition 2026.

async fn task_a(ch_ab: Channel<String>, ch_ba: Channel<String>, trace: Channel<String>) -> Integer {
    trace.send("A:start").
    Let msg be (await ch_ab.recv_async()).unwrap().
    trace.send("A:got:" + msg).
    await async::yield_now().
    trace.send("A:send_ack").
    (await ch_ba.send_async("pong")).unwrap().
    trace.send("A:done").
    return 100.
}

async fn task_b(ch_ab: Channel<String>, ch_ba: Channel<String>, trace: Channel<String>) -> Integer {
    trace.send("B:start").
    await async::yield_now().
    trace.send("B:send_ping").
    (await ch_ab.send_async("ping")).unwrap().
    Let ack be (await ch_ba.recv_async()).unwrap().
    trace.send("B:got:" + ack).
    return 200.
}

async fn bounded_sender(q: Channel<Integer>, log: Channel<String>) -> Integer {
    (await q.send_async(1)).unwrap().
    log.send("sent1").
    (await q.send_async(2)).unwrap().
    log.send("sent2").
    return 2.
}

async fn bounded_receiver(q: Channel<Integer>, log: Channel<String>) -> Integer {
    await async::yield_now().
    log.send("recv_wait1").
    Let v1 be (await q.recv_async()).unwrap().
    log.send("got1").
    Let v2 be (await q.recv_async()).unwrap().
    log.send("got2").
    return v1 + v2.
}

Let exec be FutureExecutor::new().
Let ab: Channel<String> = Channel::bounded(1).
Let ba: Channel<String> = Channel::bounded(1).
Let trace: Channel<String> = Channel::new().
Let fa be exec.spawn(task_a(Clone ab, Clone ba, Clone trace)).
Let fb be exec.spawn(task_b(ab, ba, Clone trace)).
Let pair be exec.block_on(async::join(fa, fb)).
Yield pair.0 + pair.1.
While not trace.is_empty() {
    Yield trace.recv().
}

Let q: Channel<Integer> = Channel::bounded(1).
Let blog: Channel<String> = Channel::new().
Let ps be exec.spawn(bounded_sender(Clone q, Clone blog)).
Let pr be exec.spawn(bounded_receiver(q, Clone blog)).
Let bp be exec.block_on(async::join(ps, pr)).
Yield bp.0.
Yield bp.1.
While not blog.is_empty() {
    Yield blog.recv().
}
"#;
    let dir = work_dir("interleave");
    let prog = write_prog(&dir, src);
    let vm = run_vm(&prog);
    assert!(vm.status.success(), "vm failed: {}", String::from_utf8_lossy(&vm.stderr));
    let expected = out_lines(&vm);
    assert_eq!(
        expected,
        vec![
            "300",
            "A:start",
            "B:start",
            "B:send_ping",
            "A:got:ping",
            "A:send_ack",
            "A:done",
            "B:got:pong",
            "2",
            "3",
            "sent1",
            "recv_wait1",
            "got1",
            "sent2",
            "got2",
        ]
    );

    let nat = run_native(&prog, &dir, "inter");
    assert!(nat.status.success(), "native failed: {}", String::from_utf8_lossy(&nat.stderr));
    assert_eq!(out_lines(&nat), expected);

    let wasm = run_wasm(&prog, &dir, "inter", true);
    assert!(wasm.status.success(), "wasm failed: {}", String::from_utf8_lossy(&wasm.stderr));
    assert_eq!(out_lines(&wasm), expected);

    if let Some(c99) = run_c99(&prog, &dir, "inter") {
        assert!(c99.status.success(), "c99 failed: {}", String::from_utf8_lossy(&c99.stderr));
        assert_eq!(out_lines(&c99), expected);
    }
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn async_state_machine_preserves_locals_control_flow_and_try_on_all_backends() {
    let src = r#"Edition 2026.

async fn step_add(x: Integer) -> Integer {
    await async::yield_now().
    return x * 2.
}

async fn sum_steps(limit: Integer, flag: Boolean) -> Result<Integer, String> {
    Let mutable acc be 0.
    Let mutable i be 1.
    While i <= limit {
        Let cur be await step_add(i).
        If flag {
            acc = acc + cur.
        } Else {
            acc = acc + i.
        }
        i = i + 1.
    }
    If acc < 0 {
        Let bad: Result<Integer, String> be Err("negative").
        Let _v be bad?.
    }
    Let ok_res: Result<Integer, String> be Ok(acc).
    Let unwrapped be ok_res?.
    return Ok(unwrapped + 10).
}

Let res be async::block_on(async {
    Let a be (await sum_steps(4, true)).unwrap().
    Let b be (await sum_steps(3, false)).unwrap().
    return a + b.
}).
Yield res.
"#;
    let dir = work_dir("ctrl_flow");
    let prog = write_prog(&dir, src);
    let vm = run_vm(&prog);
    assert!(vm.status.success(), "vm failed: {}", String::from_utf8_lossy(&vm.stderr));
    // a = (2+4+6+8)+10 = 30; b = (1+2+3)+10 = 16; total = 46
    let expected = vec!["46".to_string()];
    assert_eq!(out_lines(&vm), expected);

    let nat = run_native(&prog, &dir, "ctrl");
    assert!(nat.status.success(), "native failed: {}", String::from_utf8_lossy(&nat.stderr));
    assert_eq!(out_lines(&nat), expected);

    // Channel-free async Futures compile and run even under default WASM profile!
    let wasm = run_wasm(&prog, &dir, "ctrl", false);
    assert!(wasm.status.success(), "wasm failed: {}", String::from_utf8_lossy(&wasm.stderr));
    assert_eq!(out_lines(&wasm), expected);

    if let Some(c99) = run_c99(&prog, &dir, "ctrl") {
        assert!(c99.status.success(), "c99 failed: {}", String::from_utf8_lossy(&c99.stderr));
        assert_eq!(out_lines(&c99), expected);
    }
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn manual_executor_waker_from_poll_select_join_all_and_cancellation_parity() {
    let src = r#"Edition 2026.

async fn compute_val(v: Integer) -> Integer {
    await async::yield_now().
    return v.
}

async fn slow_forever(ch: Channel<Integer>) -> Integer {
    Let x be (await ch.recv_async()).unwrap().
    return x.
}

Let w be Waker::noop().
w.wake().
Yield w.wake_count().

Let poll_counter: Channel<Integer> be Channel::new().
Let custom be async::from_poll(|cw| {
    poll_counter.send(1).
    cw.wake_by_ref().
    If poll_counter.len() >= 2 {
        return Poll::Ready(42).
    }
    return Poll::Pending.
}).

Let exec be FutureExecutor::new().
Yield exec.pending_count().
Let jh be exec.spawn(custom).
Yield exec.pending_count().
Yield exec.ready_count().
Yield exec.step().
Yield exec.run_until_idle() >= 1.
Yield exec.pending_count().
Yield exec.block_on(jh).

# async::join_all
Let all_res be exec.block_on(async::join_all([
    compute_val(3),
    async::ready(4),
    compute_val(5),
])).
For v in all_res {
    Yield v.
}

# async::select picks winner and cancels loser cleanly without consuming channel messages
Let sel_ch: Channel<Integer> be Channel::new().
Let loser be slow_forever(Clone sel_ch).
Let winner be async::select(loser, compute_val(99)).
Yield exec.block_on(winner).
sel_ch.send(55).
Yield exec.block_on(sel_ch.recv_async()).unwrap().

Let fut_c be async::yield_now().
Yield fut_c.is_cancelled().
Yield fut_c.cancel().
Yield fut_c.is_cancelled().

# CancellationToken::cancelled_async + async::with_cancel
Let idle_ch: Channel<Integer> be Channel::new().
Let tok be CancellationToken::new().
Let wait_f be tok.cancelled_async().
Let cancellable be async::with_cancel(slow_forever(idle_ch), Clone tok).
Let canceller be async {
    await async::yield_now().
    tok.cancel().
    return 1.
}.
Let joined be exec.block_on(async::join(cancellable, async::join(wait_f, canceller))).
Let res_str be match joined.0:
    case Ok(n) => to_string(n)
    case Err(e) => e
end.
Yield res_str.
Yield (joined.1).1.
"#;
    let dir = work_dir("combinators");
    let prog = write_prog(&dir, src);
    let vm = run_vm(&prog);
    assert!(vm.status.success(), "vm failed: {}", String::from_utf8_lossy(&vm.stderr));
    let expected = vec![
        "1", "0", "1", "1", "true", "true", "0", "42",
        "3", "4", "5",
        "99", "55",
        "false", "true", "true",
        "Cancelled", "1",
    ];
    assert_eq!(out_lines(&vm), expected);

    let nat = run_native(&prog, &dir, "comb");
    assert!(nat.status.success(), "native failed: {}", String::from_utf8_lossy(&nat.stderr));
    assert_eq!(out_lines(&nat), expected);

    let wasm = run_wasm(&prog, &dir, "comb", true);
    assert!(wasm.status.success(), "wasm failed: {}", String::from_utf8_lossy(&wasm.stderr));
    assert_eq!(out_lines(&wasm), expected);

    if let Some(c99) = run_c99(&prog, &dir, "comb") {
        assert!(c99.status.success(), "c99 failed: {}", String::from_utf8_lossy(&c99.stderr));
        assert_eq!(out_lines(&c99), expected);
    }
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn async_deadlock_and_cancelled_future_poll_fail_explicitly_on_all_backends() {
    let dir = work_dir("async_fail");

    let deadlock_src = r#"Edition 2026.
Let ch: Channel<Integer> be Channel::new().
Let v be async::block_on(ch.recv_async()).
Yield v.
"#;
    let dl_prog = dir.join("deadlock.syla");
    fs::write(&dl_prog, deadlock_src).expect("write");
    let chk1 = Command::new(syla_bin()).args(["check", dl_prog.to_str().unwrap()]).output().unwrap();
    assert!(chk1.status.success(), "deadlock_src must check cleanly:\n{}", String::from_utf8_lossy(&chk1.stderr));
    assert!(!run_vm(&dl_prog).status.success(), "vm must detect async deadlock");
    let nat_dl = dir.join(if cfg!(windows) { "dl_nat.exe" } else { "dl_nat" });
    let b = Command::new(syla_bin()).args(["build", dl_prog.to_str().unwrap(), "--target", "native", "-o", nat_dl.to_str().unwrap()]).output().unwrap();
    assert!(b.status.success());
    assert!(!Command::new(&nat_dl).output().unwrap().status.success(), "native must detect async deadlock");
    let wasm_dl = run_wasm(&dl_prog, &dir, "dl", true);
    assert!(!wasm_dl.status.success(), "wasm must trap on async deadlock");
    if let Some(c99_dl) = run_c99(&dl_prog, &dir, "dl") {
        assert!(!c99_dl.status.success(), "c99 must detect async deadlock");
    }

    let cancelled_src = r#"Edition 2026.
Let f be async::yield_now().
Yield f.cancel().
Yield async::block_on(f).
"#;
    let cf_prog = dir.join("cancelled.syla");
    fs::write(&cf_prog, cancelled_src).expect("write");
    let chk2 = Command::new(syla_bin()).args(["check", cf_prog.to_str().unwrap()]).output().unwrap();
    assert!(chk2.status.success(), "cancelled_src must check cleanly:\n{}", String::from_utf8_lossy(&chk2.stderr));
    assert!(!run_vm(&cf_prog).status.success(), "vm must reject polling cancelled future");
    let nat_cf = dir.join(if cfg!(windows) { "cf_nat.exe" } else { "cf_nat" });
    let b2 = Command::new(syla_bin()).args(["build", cf_prog.to_str().unwrap(), "--target", "native", "-o", nat_cf.to_str().unwrap()]).output().unwrap();
    assert!(b2.status.success());
    assert!(!Command::new(&nat_cf).output().unwrap().status.success(), "native must reject polling cancelled future");
    let wasm_cf = run_wasm(&cf_prog, &dir, "cf", false);
    assert!(!wasm_cf.status.success(), "wasm must trap on polling cancelled future");
    if let Some(c99_cf) = run_c99(&cf_prog, &dir, "cf") {
        assert!(!c99_cf.status.success(), "c99 must reject polling cancelled future");
    }

    let _ = fs::remove_dir_all(&dir);
}
