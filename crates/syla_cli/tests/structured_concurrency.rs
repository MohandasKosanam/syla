//! SYLA-004B Phases D, E, F & G: Structured task scopes, cooperative cancellation,
//! channel wakeup under cancellation, runtime resource limits, ownership safety,
//! WebAssembly execution profile boundaries, and C99 rejection.
//!
//! Zero sleeps are used anywhere in these tests.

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
    let dir = std::env::temp_dir().join(format!("syla_sc_{}_{}_{}", tag, std::process::id(), nanos));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("create work dir");
    dir
}

fn write_program(dir: &Path, name: &str, src: &str) -> PathBuf {
    let path = dir.join(name);
    fs::write(&path, src).expect("write program");
    path
}

fn run_vm(path: &Path) -> Output {
    Command::new(syla_bin())
        .args(["run", path.to_str().unwrap()])
        .output()
        .expect("run vm")
}

fn run_native(path: &Path, dir: &Path, name: &str) -> Output {
    let exe = dir.join(if cfg!(windows) {
        format!("{}.exe", name)
    } else {
        name.to_string()
    });
    let build = Command::new(syla_bin())
        .args([
            "build",
            path.to_str().unwrap(),
            "--target",
            "native",
            "-o",
            exe.to_str().unwrap(),
        ])
        .output()
        .expect("build native");
    assert!(
        build.status.success(),
        "native build failed:\n{}",
        String::from_utf8_lossy(&build.stderr)
    );
    Command::new(&exe).output().expect("exec native")
}

fn run_wasm_single_threaded(path: &Path, dir: &Path, name: &str) -> Output {
    let wasm = dir.join(format!("{}.wasm", name));
    let build = Command::new(syla_bin())
        .args([
            "build",
            path.to_str().unwrap(),
            "--target",
            "wasm",
            "--execution-profile",
            "single-threaded",
            "-o",
            wasm.to_str().unwrap(),
        ])
        .output()
        .expect("build wasm");
    assert!(
        build.status.success(),
        "wasm build failed:\n{}",
        String::from_utf8_lossy(&build.stderr)
    );
    let script = r#"
const fs = require('fs');
const bytes = fs.readFileSync(process.argv[1]);
let mem;
const fmtF64 = v => Number.isInteger(v) ? v.toFixed(1) : String(v);
WebAssembly.instantiate(bytes, {
  env: {
    syla_yield_i64: v => console.log(v.toString()),
    syla_yield_f64: v => console.log(fmtF64(v)),
    syla_yield_bool: v => console.log(v !== 0 ? 'true' : 'false'),
    syla_yield_str: (p, l) => console.log(Buffer.from(mem.buffer, p, l).toString('utf8')),
  }
}).then(res => {
  mem = res.instance.exports.memory;
  res.instance.exports._start();
}).catch(err => {
  console.error(err);
  process.exit(1);
});
"#;
    Command::new("node")
        .arg("-e")
        .arg(script)
        .arg(&wasm)
        .output()
        .expect("run node")
}

fn out_lines(out: &Output) -> Vec<String> {
    assert!(
        out.status.success(),
        "program failed:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout)
        .replace("\r\n", "\n")
        .lines()
        .map(|s| s.to_string())
        .collect()
}

fn assert_vm_and_native(tag: &str, src: &str, expected: &[&str]) {
    let dir = work_dir(tag);
    let path = write_program(&dir, &format!("{}.syla", tag), src);
    let exp: Vec<String> = expected.iter().map(|s| s.to_string()).collect();
    assert_eq!(out_lines(&run_vm(&path)), exp, "VM mismatch for {}", tag);
    assert_eq!(out_lines(&run_native(&path, &dir, tag)), exp, "Native mismatch for {}", tag);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn task_scope_joins_unawaited_children_and_nested_scopes_before_exit() {
    let src = r#"Edition 2026.

let log: Channel<String> = Channel::bounded(4).

let outer = TaskScope::run(fn(scope) {
    let a = scope.spawn(fn() { return 15. }).
    let _unawaited = scope.spawn(fn() {
        let inner = TaskScope::run(fn(sub) {
            let b = sub.spawn(fn() { return 27. }).
            return await b.
        }).
        log.send("inner:" + to_string(inner.unwrap())).
        return 0.
    }).
    return await a.
}).

Yield outer.unwrap().
// Unawaited child MUST have completed before TaskScope::run returned (no sleep needed).
Yield log.try_recv().unwrap().unwrap().
Yield Concurrency::active_tasks().
"#;
    assert_vm_and_native("scope_join_unawaited", src, &["15", "inner:27", "0"]);
}

#[test]
fn child_failure_cancels_siblings_wakes_blocked_channels_and_joins_cleanly() {
    let src = r#"Edition 2026.

let ch: Channel<Integer> = Channel::bounded(1).
let gate: Channel<String> = Channel::new().
let cleanup_log: Channel<String> = Channel::bounded(2).

let outcome = TaskScope::run(fn(scope) {
    let _blocked = scope.spawn(fn() {
        gate.send("blocked-ready").
        match ch.recv_result():
            case Ok(v) => return v.
            case Err(e) => {
                cleanup_log.send("woke:" + e).
                return -1.
            }
        end.
    }).
    let _failing = scope.spawn(fn() {
        assert gate.recv() == "blocked-ready".
        Assert 1 == 2.
        return 0.
    }).
    return 999.
}).

Yield outcome.is_err().
Yield cleanup_log.try_recv().unwrap().unwrap().
Yield Concurrency::active_tasks().
"#;
    assert_vm_and_native("failure_cancels_sibling", src, &["true", "woke:Cancelled", "0"]);
}

#[test]
fn cancellation_token_hierarchy_and_blocked_send_recv_wakeup() {
    let src = r#"Edition 2026.

let root = CancellationToken::new().
let child = root.child().
let isolated = CancellationToken::new().

assert not root.is_cancelled().
assert not child.is_cancelled().
assert isolated.check().is_ok().
assert child.cancel().
assert child.is_cancelled().
assert not child.cancel().
assert not root.is_cancelled().

// Cancelling parent propagates to a fresh linked descendant without touching unrelated tokens.
let descendant = root.child().
assert root.cancel().
assert descendant.is_cancelled().
assert root.check().is_err().
assert not isolated.is_cancelled().

// Scope cancellation wakes both a blocked full-channel sender AND a blocked empty-channel receiver.
let full_ch: Channel<Integer> = Channel::bounded(1).
full_ch.send(1).
let empty_ch: Channel<Integer> = Channel::new().
let ready: Channel<String> = Channel::new().

let res = TaskScope::run(fn(scope) {
    let s_task = scope.spawn(fn() {
        ready.send("s").
        match full_ch.send_result(2):
            case Ok(_) => return "bad".
            case Err(e) => return "send:" + e.
        end.
    }).
    let r_task = scope.spawn(fn() {
        ready.send("r").
        match empty_ch.recv_result():
            case Ok(_) => return "bad".
            case Err(e) => return "recv:" + e.
        end.
    }).
    let _a = ready.recv().
    let _b = ready.recv().
    assert scope.cancel().
    assert Concurrency::is_cancelled().
    assert Concurrency::check_cancelled().is_err().
    return (await s_task) + "|" + (await r_task).
}).

Yield res.unwrap().
"#;
    assert_vm_and_native(
        "cancel_tokens",
        src,
        &["send:Cancelled|recv:Cancelled"],
    );
}

#[test]
fn resource_limits_enforced_and_slots_recycled_after_completion() {
    let src = r#"Edition 2026.

Yield Concurrency::max_tasks().
Yield Concurrency::max_channel_capacity().

let invalid_zero = TaskScope::run_limited(0, fn(s) { return 1. }).
Yield invalid_zero.is_err().
let invalid_huge = TaskScope::run_limited(1025, fn(s) { return 1. }).
Yield invalid_huge.is_err().

// Sequential waves within max_tasks = 2 must succeed cleanly because completed tasks release slots.
let seq_ok = TaskScope::run_limited(2, fn(s) {
    let t1 = s.spawn(fn() { return 10. }).
    let t2 = s.spawn(fn() { return 20. }).
    let sum12 = (await t1) + (await t2).
    let t3 = s.spawn(fn() { return 30. }).
    return sum12 + (await t3).
}).
Yield seq_ok.unwrap().

// Spawning 3 concurrent active children inside run_limited(2, ...) must fail explicitly.
let gate: Channel<String> = Channel::new().
let over_limit = TaskScope::run_limited(2, fn(s) {
    let _t1 = s.spawn(fn() { return gate.recv(). }).
    let _t2 = s.spawn(fn() { return gate.recv(). }).
    let _t3 = s.spawn(fn() { return gate.recv(). }).
    return "unexpected".
}).
Yield over_limit.is_err().
Yield Concurrency::active_tasks().
"#;
    assert_vm_and_native("resource_limits", src, &["1024", "1000000", "true", "true", "60", "true", "0"]);
}

#[test]
fn scope_escape_ownership_and_capability_checks_are_enforced() {
    let dir = work_dir("scope_safety");

    // 1. Static E0306: cannot return TaskScope from TaskScope::run
    let escape = write_program(
        &dir,
        "escape_scope.syla",
        r#"Edition 2026.
let bad = TaskScope::run(fn(scope) {
    return scope.
}).
"#,
    );
    let chk1 = Command::new(syla_bin())
        .args(["check", escape.to_str().unwrap()])
        .output()
        .expect("check");
    assert!(!chk1.status.success(), "returning TaskScope must fail");
    assert!(
        String::from_utf8_lossy(&chk1.stderr).contains("E0306"),
        "expected E0306, got:\n{}",
        String::from_utf8_lossy(&chk1.stderr)
    );

    // 2. Static E0306: scope.spawn cannot capture a local reference &x
    let ref_escape = write_program(
        &dir,
        "ref_escape.syla",
        r#"Edition 2026.
let x = 42.
let r = &x.
let res = TaskScope::run(fn(scope) {
    let t = scope.spawn(fn() {
        Yield r.
        return 0.
    }).
    return await t.
}).
"#,
    );
    let chk2 = Command::new(syla_bin())
        .args(["check", ref_escape.to_str().unwrap()])
        .output()
        .expect("check");
    assert!(!chk2.status.success(), "capturing ref in scope.spawn must fail");
    assert!(
        String::from_utf8_lossy(&chk2.stderr).contains("E0306"),
        "expected E0306, got:\n{}",
        String::from_utf8_lossy(&chk2.stderr)
    );

    // 3. Static E0301: scope.spawn moves non-Copy outer variable
    let use_after_spawn = write_program(
        &dir,
        "move_spawn.syla",
        r#"Edition 2026.
let items = [1, 2, 3].
let res = TaskScope::run(fn(scope) {
    let t = scope.spawn(fn() { return items.len(). }).
    return await t.
}).
Yield items.len().
"#,
    );
    let chk3 = Command::new(syla_bin())
        .args(["check", use_after_spawn.to_str().unwrap()])
        .output()
        .expect("check");
    assert!(!chk3.status.success(), "using moved items after scope.spawn must fail");
    assert!(
        String::from_utf8_lossy(&chk3.stderr).contains("E0301"),
        "expected E0301, got:\n{}",
        String::from_utf8_lossy(&chk3.stderr)
    );

    // 4. Runtime capability denial --deny-capability=Concurrency blocks TaskScope::run
    let ok = write_program(
        &dir,
        "cap_scope.syla",
        "Edition 2026.\nlet r = TaskScope::run(fn(s) { return 7. }).\nYield r.unwrap().\n",
    );
    let denied = Command::new(syla_bin())
        .args(["run", ok.to_str().unwrap(), "--deny-capability=Concurrency"])
        .output()
        .expect("run denied");
    assert!(!denied.status.success());
    assert!(String::from_utf8_lossy(&denied.stderr).contains("E0403"));

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn wasm_and_c99_profile_boundaries_for_scopes_and_cancellation() {
    let dir = work_dir("wasm_c99_scope");
    let prog = write_program(
        &dir,
        "scoped.syla",
        r#"Edition 2026.
let tok = CancellationToken::new().
let child = tok.child().
assert tok.run(fn() { return not Concurrency::is_cancelled(). }).
assert tok.cancel().
assert child.is_cancelled().
assert child.check().is_err().
Yield Concurrency::max_tasks().

let r = TaskScope::run(fn(scope) {
    let t = scope.spawn(fn() { return 21 + 21. }).
    return await t.
}).
Yield r.unwrap().
"#,
    );

    // Default WASM must fail with E0412
    let refused = Command::new(syla_bin())
        .args([
            "build",
            prog.to_str().unwrap(),
            "--target",
            "wasm",
            "-o",
            dir.join("refused.wasm").to_str().unwrap(),
        ])
        .output()
        .expect("build default wasm");
    assert!(!refused.status.success());
    assert!(String::from_utf8_lossy(&refused.stderr).contains("E0412"));

    // Explicit --execution-profile single-threaded executes identically to VM
    let expected = &["1024", "42"];
    assert_eq!(out_lines(&run_vm(&prog)), expected);
    assert_eq!(out_lines(&run_wasm_single_threaded(&prog, &dir, "scoped")), expected);

    // C99 executes structured concurrency / cancellation with parity
    let c99_exe = dir.join(if cfg!(windows) { "sc_c99.exe" } else { "sc_c99" });
    let c99_build = Command::new(syla_bin())
        .args([
            "build",
            prog.to_str().unwrap(),
            "--target",
            "native-c",
            "-o",
            c99_exe.to_str().unwrap(),
        ])
        .output()
        .expect("build c99");
    if c99_build.status.success() {
        let c99_run = Command::new(&c99_exe).output().expect("run c99");
        assert!(
            c99_run.status.success(),
            "c99 TaskScope run failed: {}",
            String::from_utf8_lossy(&c99_run.stderr)
        );
        assert_eq!(out_lines(&c99_run), expected);
    } else if std::env::var("SYLA_REQUIRE_CC").as_deref() == Ok("1") {
        panic!(
            "SYLA_REQUIRE_CC=1 but C99 build failed:\n{}",
            String::from_utf8_lossy(&c99_build.stderr)
        );
    }

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn lambda_return_divergence_does_not_hide_following_ownership_checks() {
    // Regression (SYLA-004B recovery): a `return` inside any lambda body used to
    // mark the enclosing statement as diverged, which suppressed all later
    // ownership diagnostics. Control flow inside a lambda is local to it.
    let dir = work_dir("lambda_divergence");

    let moved_after_scope = write_program(
        &dir,
        "moved_after_scope.syla",
        r#"Edition 2026.
let items = [1, 2, 3].
let res = TaskScope::run(fn(scope) {
    let t = scope.spawn(fn() { return items.len(). }).
    return await t.
}).
Yield items.len().
"#,
    );
    let out = Command::new(syla_bin())
        .args(["check", moved_after_scope.to_str().unwrap()])
        .output()
        .expect("check");
    assert!(!out.status.success(), "use after scope.spawn move must fail");
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("E0301"),
        "expected E0301, got:\n{}",
        String::from_utf8_lossy(&out.stderr)
    );

    // Plain closure with a `return` must not suppress a later use-after-move either.
    let plain = write_program(
        &dir,
        "plain_lambda.syla",
        r#"Edition 2026.
let take = fn(xs: List<Integer>) {
    return xs.len().
}.
let items = [1, 2, 3].
let n = take(items).
let m = take(items).
Yield n + m.
"#,
    );
    let out = Command::new(syla_bin())
        .args(["check", plain.to_str().unwrap()])
        .output()
        .expect("check");
    assert!(!out.status.success(), "second move of items must fail");
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("E0301"),
        "expected E0301, got:\n{}",
        String::from_utf8_lossy(&out.stderr)
    );

    // Borrowing inside a lambda that returns must still be accepted.
    let ok = write_program(
        &dir,
        "borrow_ok.syla",
        r#"Edition 2026.
let items = [1, 2, 3].
let res = TaskScope::run(fn(scope) {
    let n = items.len().
    return n.
}).
Yield res.unwrap().
"#,
    );
    let out = Command::new(syla_bin())
        .args(["check", ok.to_str().unwrap()])
        .output()
        .expect("check");
    assert!(
        out.status.success(),
        "borrow-only lambda must pass, got:\n{}",
        String::from_utf8_lossy(&out.stderr)
    );

    let _ = fs::remove_dir_all(&dir);
}
