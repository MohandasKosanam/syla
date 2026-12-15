//! SYLA-004 Phase 1: control-flow-sensitive loop ownership.
//!
//! Replacing a moved value before a loop repeats is accepted; leaving a moved
//! value on a continuing path is rejected with E0305; `break` exits merge their
//! moved state into the state after the loop.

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
    let dir = std::env::temp_dir().join(format!("loop_own_{}_{}_{}", tag, std::process::id(), nanos));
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
    let rendered = String::from_utf8_lossy(&out.stderr).to_string();
    assert!(
        !out.status.success(),
        "expected `{}` to be rejected, but it passed",
        path.display()
    );
    assert!(
        rendered.contains(code),
        "expected diagnostic {}, got:\n{}",
        code,
        rendered
    );
}

fn assert_vm_and_native(path: &Path, dir: &Path, expected: &[&str]) {
    let vm = lines(&run_vm(path));
    let native = lines(&run_native(path, dir));
    let expected: Vec<String> = expected.iter().map(|s| s.to_string()).collect();
    assert_eq!(vm, expected, "VM result mismatch for {}", path.display());
    assert_eq!(
        native,
        expected,
        "native result mismatch for {}",
        path.display()
    );
}

/// Consumes the list and returns a fresh prefix, so replacing it restores
/// ownership without an implicit clone.
const STEP_FN: &str = r#"
fn step(items: List<Integer>) -> List<Integer> {
    return items.slice(0, 2).
}
"#;

#[test]
fn unconditional_replacement_inside_a_loop_is_accepted() {
    let dir = work_dir("replace");
    let path = write_program(
        &dir,
        "replace.syla",
        &format!(
            r#"Edition 2026.
{STEP_FN}
let mutable items = [1, 2, 3].
let mut total = 0.
For i from 1 to 3 inclusive do:
    items = step(items).
    total += len(items).
End.
Yield total.
Yield len(items).
"#
        ),
    );
    assert_vm_and_native(&path, &dir, &["6", "2"]);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn while_loop_replacement_is_accepted() {
    let dir = work_dir("while");
    let path = write_program(
        &dir,
        "while.syla",
        &format!(
            r#"Edition 2026.
{STEP_FN}
let mutable items = [1, 2, 3, 4].
let mut rounds = 0.
While rounds < 2 do:
    items = step(items).
    rounds += 1.
End.
Yield rounds.
Yield len(items).
"#
        ),
    );
    assert_vm_and_native(&path, &dir, &["2", "2"]);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn conditional_reinitialization_is_rejected_on_the_back_edge() {
    let dir = work_dir("conditional");
    let path = write_program(
        &dir,
        "conditional.syla",
        r#"Edition 2026.

let mutable items = [1, 2, 3].
let mut total = 0.
For i from 1 to 2 inclusive do:
    If i == 1 then:
        let taken = items.
        total += len(taken).
    Else:
        items = [9].
    End.
End.
Yield total.
"#,
    );
    assert_rejected(&path, "E0305");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn move_then_continue_without_replacement_is_rejected() {
    let dir = work_dir("continue_move");
    let path = write_program(
        &dir,
        "continue_move.syla",
        r#"Edition 2026.

let mutable items = [1, 2, 3].
For i from 1 to 2 inclusive do:
    let taken = items.
    Yield len(taken).
    Continue.
End.
"#,
    );
    assert_rejected(&path, "E0305");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn replacement_before_continue_is_accepted() {
    let dir = work_dir("continue_replace");
    let path = write_program(
        &dir,
        "continue_replace.syla",
        r#"Edition 2026.

let mutable items = [1, 2].
let mut total = 0.
For i from 1 to 2 inclusive do:
    let old = items.
    items = Clone old.
    total += len(old).
    Continue.
End.
Yield total.
Yield len(items).
"#,
    );
    assert_vm_and_native(&path, &dir, &["4", "2"]);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn break_after_move_is_safe_when_the_value_is_dead_afterwards() {
    let dir = work_dir("break_move");
    let path = write_program(
        &dir,
        "break_move.syla",
        r#"Edition 2026.

let mutable items = [1, 2, 3].
let mut seen = 0.
For i from 1 to 3 inclusive do:
    let taken = items.
    seen += len(taken).
    Break.
End.
Yield seen.
"#,
    );
    // The loop exits on the first iteration, so no back edge consumes `items` again.
    assert_vm_and_native(&path, &dir, &["3"]);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn using_a_value_moved_on_a_break_path_is_rejected() {
    let dir = work_dir("break_use");
    let path = write_program(
        &dir,
        "break_use.syla",
        r#"Edition 2026.

let mutable items = [1, 2, 3].
For i from 1 to 3 inclusive do:
    If i == 2 then:
        let taken = items.
        Yield len(taken).
        Break.
    End.
End.
Yield len(items).
"#,
    );
    // The loop may run zero iterations or break before/after the move.
    assert_rejected(&path, "E0301");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn early_return_ends_the_loop_without_a_back_edge() {
    let dir = work_dir("return");
    let path = write_program(
        &dir,
        "return.syla",
        r#"Edition 2026.

fn take_first(items: List<Integer>) -> List<Integer> {
    For i from 1 to 1 inclusive do:
        let taken = items.
        Return taken.
    End.
    Return [].
}

Yield take_first([1, 2, 3]).
"#,
    );
    assert_vm_and_native(&path, &dir, &["[1, 2, 3]"]);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn nested_loops_discharge_their_own_back_edges() {
    let dir = work_dir("nested_ok");
    let path = write_program(
        &dir,
        "nested_ok.syla",
        &format!(
            r#"Edition 2026.
{STEP_FN}
let mutable items = [1, 2, 3].
let mut total = 0.
For i from 1 to 2 inclusive do:
    For j from 1 to 2 inclusive do:
        items = step(items).
        total += 1.
    End.
End.
Yield total.
Yield len(items).
"#
        ),
    );
    assert_vm_and_native(&path, &dir, &["4", "2"]);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn nested_loop_move_without_replacement_is_rejected() {
    let dir = work_dir("nested_bad");
    let path = write_program(
        &dir,
        "nested_bad.syla",
        r#"Edition 2026.

let mutable items = [1, 2, 3].
For i from 1 to 2 inclusive do:
    For j from 1 to 2 inclusive do:
        let taken = items.
        Yield len(taken).
    End.
End.
"#,
    );
    assert_rejected(&path, "E0305");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn partial_field_replacement_inside_a_loop_is_accepted() {
    let dir = work_dir("field_replace");
    let path = write_program(
        &dir,
        "field_replace.syla",
        r#"Edition 2026.

record Pair { a: String, b: String.}

let mutable pair = Pair { a: "x", b: "y" }.
let mut n = 0.
For i from 1 to 2 inclusive do:
    let old = pair.a.
    n += old.len().
    pair.a = "z".
End.
Yield n.
Yield pair.a.
Yield pair.b.
"#,
    );
    assert_vm_and_native(&path, &dir, &["2", "z", "y"]);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn partial_field_move_without_replacement_is_rejected() {
    let dir = work_dir("field_bad");
    let path = write_program(
        &dir,
        "field_bad.syla",
        r#"Edition 2026.

record Pair { a: String, b: String.}

let mutable pair = Pair { a: "x", b: "y" }.
For i from 1 to 2 inclusive do:
    let old = pair.a.
    Yield old.
End.
Yield pair.b.
"#,
    );
    assert_rejected(&path, "E0305");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn replacement_through_a_generic_call_is_accepted() {
    let dir = work_dir("generic");
    let path = write_program(
        &dir,
        "generic.syla",
        r#"Edition 2026.

fn identity<T>(value: T) -> T {
    return value.
}

let mutable items = [1, 2, 3].
For i from 1 to 2 inclusive do:
    items = identity(items).
End.
Yield len(items).
"#,
    );
    assert_vm_and_native(&path, &dir, &["3"]);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn error_propagation_during_replacement_is_sound() {
    let dir = work_dir("propagate");
    let path = write_program(
        &dir,
        "propagate.syla",
        r#"Edition 2026.

fn sized(n: Integer) -> Result<List<Integer>, String> {
    If n > 0 then:
        Return Ok([n]).
    End.
    Return Err("bad").
}

fn run() -> Result<Integer, String> {
    let mutable items = [1, 2].
    let mut total = 0.
    For i from 1 to 2 inclusive do:
        items = sized(i)?.
        total += len(items).
    End.
    Return Ok(total).
}

Yield run().
"#,
    );
    assert_vm_and_native(&path, &dir, &["Ok(2)"]);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn replacing_a_value_with_a_live_borrow_is_rejected() {
    let dir = work_dir("live_borrow");
    let path = write_program(
        &dir,
        "live_borrow.syla",
        r#"Edition 2026.

let mutable items = [1, 2].
For i from 1 to 2 inclusive do:
    let view = Borrow items.
    items = [3].
    Yield view.
End.
"#,
    );
    assert_rejected(&path, "E0304");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn zero_iteration_entry_state_is_preserved() {
    let dir = work_dir("zero");
    let path = write_program(
        &dir,
        "zero.syla",
        r#"Edition 2026.

let mutable items = [1, 2, 3].
let mut total = 0.
For i from 1 to 0 inclusive do:
    let old = items.
    items = Clone old.
    total += 1.
End.
Yield total.
Yield len(items).
"#,
    );
    assert_vm_and_native(&path, &dir, &["0", "3"]);
    let _ = fs::remove_dir_all(&dir);
}
