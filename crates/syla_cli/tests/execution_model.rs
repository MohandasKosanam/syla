//! SYLA-004 Phase 2-4: verified task and channel execution semantics.
//!
//! These tests exercise the existing thread-based runtime on the VM and the
//! native backend. They never sleep: progress is established by channel
//! handshakes or by `await`, so repeated runs are not timing-dependent.

use std::collections::HashMap;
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
    let dir = std::env::temp_dir().join(format!("exec_{}_{}_{}", tag, std::process::id(), nanos));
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
        .expect("spawn vm")
}

fn run_native(path: &Path, dir: &Path) -> Output {
    let exe = dir.join(if cfg!(windows) { "prog.exe" } else { "prog" });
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
        .expect("spawn native build");
    assert!(
        build.status.success(),
        "native build failed: {}\n{}",
        String::from_utf8_lossy(&build.stderr),
        String::from_utf8_lossy(&build.stdout)
    );
    Command::new(&exe).output().expect("run native")
}

fn lines(out: &Output) -> Vec<String> {
    assert!(
        out.status.success(),
        "execution failed:\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout)
        .replace("\r\n", "\n")
        .lines()
        .map(|l| l.trim().to_string())
        .collect()
}

fn check(path: &Path) -> Output {
    Command::new(syla_bin())
        .args(["check", path.to_str().unwrap()])
        .output()
        .expect("spawn check")
}

fn assert_rejected(path: &Path, code: &str) {
    let out = check(path);
    assert!(!out.status.success(), "expected rejection");
    let rendered = String::from_utf8_lossy(&out.stderr).to_string();
    assert!(
        rendered.contains(code),
        "expected {}, got:\n{}",
        code,
        rendered
    );
}

fn assert_vm_and_native(path: &Path, dir: &Path, expected: &[&str]) {
    let vm = lines(&run_vm(path));
    let native = lines(&run_native(path, dir));
    let expected: Vec<String> = expected.iter().map(|s| s.to_string()).collect();
    assert_eq!(vm, expected, "VM mismatch");
    assert_eq!(native, expected, "native mismatch");
}

#[test]
fn channel_delivers_in_fifo_order_per_producer() {
    let dir = work_dir("fifo");
    let path = write_program(
        &dir,
        "fifo.syla",
        r#"Edition 2026.

let channel = Channel::new().
let left = spawn {
    For i from 1 to 3 inclusive do:
        channel.send("L" + to_string(i)).
    End.
    return 0.
}.
let right = spawn {
    For i from 1 to 3 inclusive do:
        channel.send("R" + to_string(i)).
    End.
    return 0.
}.
let mut received = [].
Repeat 6 times:
    received.push(channel.recv()).
End.
await left.
await right.
Yield received.join(",").
"#,
    );
    for (backend, out) in [("vm", run_vm(&path)), ("native", run_native(&path, &dir))] {
        let received = lines(&out);
        let joined = &received[0];
        let parts: Vec<&str> = joined.split(',').collect();
        assert_eq!(parts.len(), 6, "{} lost messages: {}", backend, joined);
        // Per-producer FIFO is guaranteed; the interleaving between producers is not,
        // so only the order within each producer is asserted.
        let left: Vec<&str> = parts.iter().copied().filter(|p| p.starts_with('L')).collect();
        let right: Vec<&str> = parts.iter().copied().filter(|p| p.starts_with('R')).collect();
        assert_eq!(left, vec!["L1", "L2", "L3"], "{} left order", backend);
        assert_eq!(right, vec!["R1", "R2", "R3"], "{} right order", backend);
    }
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn receive_blocks_until_a_producer_sends() {
    let dir = work_dir("handshake");
    let path = write_program(
        &dir,
        "handshake.syla",
        r#"Edition 2026.

let channel = Channel::new().
let producer = spawn {
    channel.send(41).
    return 1.
}.
// The consumer runs first; `recv` can only return after the send completes.
let value = channel.recv().
Yield value + 1.
Yield await producer.
"#,
    );
    assert_vm_and_native(&path, &dir, &["42", "1"]);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn sending_owned_values_transfers_ownership() {
    let dir = work_dir("owned");
    let path = write_program(
        &dir,
        "owned.syla",
        r#"Edition 2026.

let channel = Channel::new().
let payload = [1, 2, 3].
let worker = spawn {
    channel.send(payload).
    return 0.
}.
let received = channel.recv().
await worker.
Yield len(received).
Yield payload.
"#,
    );
    // `payload` is moved into the task before it is sent onward.
    assert_rejected(&path, "E0301");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn task_failure_propagates_through_await() {
    let dir = work_dir("failure");
    let path = write_program(
        &dir,
        "failure.syla",
        r#"Edition 2026.

fn fail() -> Integer {
    Assert 1 == 2.
    return 0.
}

let worker = spawn {
    return fail().
}.
let result = await worker.
Yield result.
"#,
    );
    let out = run_vm(&path);
    assert!(!out.status.success(), "task failure must not be ignored");
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("Assertion failure"),
        "got: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn awaiting_the_same_task_twice_is_an_explicit_error() {
    let dir = work_dir("twice");
    let path = write_program(
        &dir,
        "twice.syla",
        r#"Edition 2026.

let worker = spawn { return 1. }.
Yield await worker.
Yield await worker.
"#,
    );
    let out = run_vm(&path);
    assert!(!out.status.success());
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("already joined"),
        "got: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn nested_tasks_join_deterministically() {
    let dir = work_dir("nested");
    let path = write_program(
        &dir,
        "nested.syla",
        r#"Edition 2026.

let outer = spawn {
    let inner = spawn { return 10. }.
    return (await inner) + 5.
}.
Yield await outer.
"#,
    );
    assert_vm_and_native(&path, &dir, &["15"]);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn parallel_ranges_are_summed_after_both_tasks_join() {
    let dir = work_dir("parallel");
    let path = write_program(
        &dir,
        "parallel.syla",
        r#"Edition 2026.

fn sum_range(start: Integer, finish: Integer) -> Integer {
    let mut total = 0.
    For i from start to finish inclusive do:
        total += i.
    End.
    return total.
}

let a = spawn { return sum_range(1, 500). }.
let b = spawn { return sum_range(501, 1000). }.
let total = await a + await b.
Yield total.
Yield total == 500500.
"#,
    );
    assert_vm_and_native(&path, &dir, &["500500", "true"]);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn borrowing_across_a_task_boundary_is_rejected() {
    let dir = work_dir("borrow_task");
    let path = write_program(
        &dir,
        "borrow_task.syla",
        r#"Edition 2026.

let items = [1, 2, 3].
let worker = spawn {
    Yield len(items).
    return 0.
}.
Yield await worker.
"#,
    );
    // Non-Copy values are moved into a task; the program must not use `items` again.
    let out = check(&path);
    assert!(
        out.status.success(),
        "first program is valid: {}",
        String::from_utf8_lossy(&out.stderr)
    );

    let borrowed = write_program(
        &dir,
        "borrowed.syla",
        r#"Edition 2026.

fn task_with_view(borrow items: List<Integer>) {
    let worker = spawn {
        Yield len(items).
        return 0.
    }.
    Yield await worker.
}

let items = [1, 2, 3].
task_with_view(items).
"#,
    );
    assert_rejected(&borrowed, "E0306");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn channel_accepts_multiple_consumers_without_duplication() {
    let dir = work_dir("consumers");
    let path = write_program(
        &dir,
        "consumers.syla",
        r#"Edition 2026.

let channel = Channel::new().
For i from 1 to 50 inclusive do:
    channel.send(i).
End.
let first = spawn { return channel.recv(). }.
let second = spawn { return channel.recv(). }.
let a = await first.
let b = await second.
Yield a == b.
Yield [a, b].sort().join(",").
"#,
    );
    let vm = lines(&run_vm(&path));
    assert_eq!(vm[0], "false");
    assert!(vm[1] == "1,2" || vm[1] == "2,1" || vm[1].parse::<u32>().is_ok());
    let mut seen = HashMap::new();
    for part in vm[1].split(',') {
        *seen.entry(part.to_string()).or_insert(0) += 1;
    }
    assert_eq!(seen.len(), 2, "two distinct values must be received: {:?}", vm);
    let _ = fs::remove_dir_all(&dir);
}
