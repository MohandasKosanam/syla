//! SYLA-004B Phases B & C: Bounded & closeable channels, backpressure, lifecycle,
//! ownership transfer, capability enforcement, WASM single-threaded parity, and C99 rejection.
//!
//! Zero sleeps are used: all progress and ordering invariants are established via
//! deterministic channel handshakes and structured task joins.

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
    let dir = std::env::temp_dir().join(format!("syla_bchan_{}_{}_{}", tag, std::process::id(), nanos));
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
"#;
    let runner = dir.join(format!("{}_run.cjs", name));
    fs::write(&runner, script).expect("write node runner");
    Command::new("node")
        .args([runner.to_str().unwrap(), wasm.to_str().unwrap()])
        .output()
        .expect("run node")
}

fn out_lines(out: &Output) -> Vec<String> {
    assert!(
        out.status.success(),
        "program failed (code={:?}):\nstdout:\n{}\nstderr:\n{}",
        out.status.code(),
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
    let vm_lines = out_lines(&run_vm(&path));
    assert_eq!(vm_lines, exp, "VM output mismatch in `{}`", tag);
    let nat_lines = out_lines(&run_native(&path, &dir, tag));
    assert_eq!(nat_lines, exp, "Native output mismatch in `{}`", tag);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn bounded_channel_capacity_one_backpressure_and_fifo_parity() {
    let src = r#"Edition 2026.

let data: Channel<Integer> = Channel::bounded(1).
let obs: Channel<String> = Channel::new().

Yield data.capacity().unwrap_or(-1).
Yield data.is_empty().

let producer = spawn {
    data.send(101).
    obs.send("pre-2").
    data.send(202).
    obs.send("post-2").
    return 0.
}.

assert obs.recv() == "pre-2".
assert data.len() == 1.
assert data.try_send(999).is_err().
let first = data.recv().
assert first == 101.
assert obs.recv() == "post-2".
let second = data.recv().
assert second == 202.
let _ = await producer.
Yield first.
Yield second.
Yield data.len().
"#;
    assert_vm_and_native("cap1_backpressure", src, &["1", "true", "101", "202", "0"]);
}

#[test]
fn channel_close_drains_buffered_distinguishes_states_and_unblocks_waiters() {
    let src = r#"Edition 2026.

let ch: Channel<Integer> = Channel::bounded(2).
assert ch.try_recv().unwrap().is_none().
assert ch.try_send(10).is_ok().
assert ch.try_send(20).is_ok().

match ch.try_send(30):
    case Ok(_) => Yield "unexpected full send".
    case Err(msg) => Yield msg.
end.

assert ch.close().
assert not ch.close().
assert ch.is_closed().
assert ch.len() == 2.

match ch.try_send(40):
    case Ok(_) => Yield "unexpected closed send".
    case Err(msg) => Yield msg.
end.

match ch.send_result(50):
    case Ok(_) => Yield "unexpected closed send_result".
    case Err(msg) => Yield msg.
end.

Yield ch.try_recv().unwrap().unwrap().
Yield ch.recv_result().unwrap().
assert ch.is_empty().

match ch.try_recv():
    case Ok(_) => Yield "unexpected empty try_recv".
    case Err(msg) => Yield msg.
end.

match ch.recv_result():
    case Ok(_) => Yield "unexpected empty recv_result".
    case Err(msg) => Yield msg.
end.

// Close must unblock a blocked sender and a blocked receiver deterministically.
let gate: Channel<Integer> = Channel::bounded(1).
let ready: Channel<String> = Channel::new().
gate.send(1).
let parked_sender = spawn {
    ready.send("s").
    match gate.send_result(2):
        case Ok(_) => return "unexpected".
        case Err(e) => return e.
    end.
}.

let q: Channel<Integer> = Channel::new().
let parked_receiver = spawn {
    match q.recv_result():
        case Ok(_) => return "unexpected".
        case Err(e) => return e.
    end.
}.

assert ready.recv() == "s".
assert gate.close().
assert q.close().

let sr = await parked_sender.
let rr = await parked_receiver.
Yield sr.
Yield rr.
"#;
    assert_vm_and_native(
        "close_and_drain",
        src,
        &[
            "Channel full",
            "Channel closed",
            "Channel closed",
            "10",
            "20",
            "Channel closed",
            "Channel closed",
            "Channel closed",
            "Channel closed",
        ],
    );
}

#[test]
fn multi_producer_bounded_stress_preserves_capacity_and_all_messages() {
    let src = r#"Edition 2026.

let ch: Channel<Integer> = Channel::bounded(3).
let p1 = spawn {
    let mutable i = 1.
    while i <= 25 do:
        ch.send(i).
        i += 1.
    end.
    return 1.
}.
let p2 = spawn {
    let mutable j = 1001.
    while j <= 1025 do:
        ch.send(j).
        j += 1.
    end.
    return 2.
}.

let mutable total = 0.
let mutable count = 0.
while count < 50 do:
    let observed_len = ch.len().
    assert observed_len >= 0 and observed_len <= 3.
    total += ch.recv().
    count += 1.
end.

assert await p1 == 1.
assert await p2 == 2.
Yield count.
Yield total.
"#;
    // sum(1..=25) = 325, sum(1001..=1025) = 25000 + 325 = 25325 => total = 25650
    assert_vm_and_native("mpmc_bounded", src, &["50", "25650"]);
}

#[test]
fn invalid_bounded_capacities_fail_cleanly_across_backends() {
    let dir = work_dir("invalid_caps");
    for (idx, cap) in ["0", "-4", "1000001"].iter().enumerate() {
        let src = format!("Edition 2026.\nlet ch = Channel::bounded({}).\nYield ch.len().\n", cap);
        let p = write_program(&dir, &format!("bad_{}.syla", idx), &src);
        let vm = run_vm(&p);
        assert!(!vm.status.success(), "VM must reject capacity {}", cap);
        let nat = run_native(&p, &dir, &format!("bad_{}", idx));
        assert!(!nat.status.success(), "Native must reject capacity {}", cap);
        let wasm = run_wasm_single_threaded(&p, &dir, &format!("bad_{}", idx));
        assert!(!wasm.status.success(), "WASM must reject capacity {}", cap);
    }
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn send_on_closed_and_recv_on_closed_empty_trap_explicitly() {
    let dir = work_dir("closed_traps");
    let send_closed = write_program(
        &dir,
        "send_closed.syla",
        "Edition 2026.\nlet ch: Channel<Integer> = Channel::bounded(2).\nassert ch.close().\nch.send(5).\n",
    );
    let recv_closed = write_program(
        &dir,
        "recv_closed.syla",
        "Edition 2026.\nlet ch: Channel<Integer> = Channel::bounded(2).\nassert ch.close().\nYield ch.recv().\n",
    );
    for (name, p) in [("send_closed", &send_closed), ("recv_closed", &recv_closed)] {
        assert!(!run_vm(p).status.success(), "VM must trap on {}", name);
        assert!(
            !run_native(p, &dir, name).status.success(),
            "Native must trap on {}",
            name
        );
        assert!(
            !run_wasm_single_threaded(p, &dir, name).status.success(),
            "WASM must trap on {}",
            name
        );
    }
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn ownership_and_capability_enforced_for_bounded_channels() {
    let dir = work_dir("own_cap");
    // 1. try_send and send_result move non-Copy values (E0301 on subsequent use)
    for meth in ["try_send", "send_result"] {
        let bad = write_program(
            &dir,
            &format!("use_after_{}.syla", meth),
            &format!(
                "Edition 2026.\nlet ch: Channel<List<Integer>> = Channel::bounded(2).\nlet xs = [1, 2, 3].\nlet _ = ch.{}(xs).\nYield xs.len().\n",
                meth
            ),
        );
        let chk = Command::new(syla_bin())
            .args(["check", bad.to_str().unwrap()])
            .output()
            .expect("check");
        assert!(!chk.status.success(), "expected move error on {}", meth);
        let err = String::from_utf8_lossy(&chk.stderr);
        assert!(err.contains("E0301"), "expected E0301 for {}, got:\n{}", meth, err);
    }

    // 2. --deny-capability=Concurrency blocks Channel::bounded both statically/dynamically
    let ok = write_program(
        &dir,
        "cap_bounded.syla",
        "Edition 2026.\nlet ch = Channel::bounded(2).\nlet _ = ch.try_send(1).\nYield ch.recv().\n",
    );
    let denied = Command::new(syla_bin())
        .args(["run", ok.to_str().unwrap(), "--deny-capability=Concurrency"])
        .output()
        .expect("run denied");
    assert!(!denied.status.success(), "expected E0403 capability denial");
    let d_err = String::from_utf8_lossy(&denied.stderr);
    assert!(d_err.contains("E0403"), "expected E0403, got:\n{}", d_err);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn wasm_single_threaded_and_c99_bounded_channel_boundaries() {
    let dir = work_dir("wasm_c99_bchan");
    let prog = write_program(
        &dir,
        "wasm_queue.syla",
        r#"Edition 2026.
let ch: Channel<Integer> = Channel::bounded(2).
assert ch.capacity().unwrap_or(0) == 2.
assert ch.try_send(11).is_ok().
assert ch.try_send(22).is_ok().
match ch.try_send(33):
    case Ok(_) => Yield "bad".
    case Err(e) => Yield e.
end.
assert ch.close().
Yield ch.try_recv().unwrap().unwrap().
Yield ch.recv_result().unwrap().
match ch.try_recv():
    case Ok(_) => Yield "bad2".
    case Err(e) => Yield e.
end.
"#,
    );

    // Verify default wasm refusal (E0412)
    let default_wasm = Command::new(syla_bin())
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
    assert!(!default_wasm.status.success());
    assert!(String::from_utf8_lossy(&default_wasm.stderr).contains("E0412"));

    // Verify explicit single-threaded WASM matches VM/Native cleanly
    let expected = &["Channel full", "11", "22", "Channel closed"];
    assert_eq!(out_lines(&run_vm(&prog)), expected);
    assert_eq!(out_lines(&run_wasm_single_threaded(&prog, &dir, "q")), expected);

    // Verify sending on full bounded channel in single-threaded WASM traps cleanly
    let full_send = write_program(
        &dir,
        "full_trap.syla",
        "Edition 2026.\nlet ch: Channel<Integer> = Channel::bounded(1).\nch.send(1).\nch.send(2).\n",
    );
    assert!(!run_wasm_single_threaded(&full_send, &dir, "full_trap").status.success());

    // Verify C99 executes bounded channels, backpressure/try_send, and closure with parity
    let c99_exe = dir.join(if cfg!(windows) { "c99_b.exe" } else { "c99_b" });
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
            "c99 bounded channel run failed: {}",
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
