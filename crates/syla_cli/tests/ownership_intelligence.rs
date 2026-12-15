//! SYLA-003 Phase 2: ownership intelligence across control flow and borrows.
//!
//! Positive programs are executed on the VM and on the Rust-mediated native
//! backend with independently derived expectations; negative programs must be
//! rejected by the ownership analyzer with a specific diagnostic code.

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
    let dir = std::env::temp_dir().join(format!("own_{}_{}_{}", tag, std::process::id(), nanos));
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
    assert!(
        !out.status.success(),
        "expected `{}` to be rejected, but it passed:\n{}",
        path.display(),
        String::from_utf8_lossy(&out.stdout)
    );
    let rendered = String::from_utf8_lossy(&out.stderr).to_string();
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

#[test]
fn implicit_borrow_arguments_do_not_move_and_mutably_borrow_updates_caller() {
    let dir = work_dir("implicit");
    let path = write_program(
        &dir,
        "borrow.syla",
        r#"Edition 2026.

record Point { x: Integer, y: Integer.}

fn show(borrow p: Point) -> Integer {
    return p.x.
}

fn bump(mutably borrow p: Point, by: Integer) {
    p.x = p.x + by.
}

let mutable point = Point { x: 10, y: 2 }.
Yield show(point).
Yield show(point).
bump(point, 5).
Yield point.x.
Yield show(point).
"#,
    );
    // Two reads through `borrow` must not move `point`; the mutable borrow must
    // write through to the caller.
    assert_vm_and_native(&path, &dir, &["10", "10", "15", "15"]);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn local_reference_reborrows_into_borrow_parameters() {
    let dir = work_dir("reborrow");
    let path = write_program(
        &dir,
        "reborrow.syla",
        r#"Edition 2026.

record Point { x: Integer, y: Integer.}

fn read_x(borrow p: Point) -> Integer { return p.x. }

let point = Point { x: 9, y: 2 }.
let view = Borrow point.
Yield read_x(view).
Yield view.y.
Yield point.x.
"#,
    );
    assert_vm_and_native(&path, &dir, &["9", "2", "9"]);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn conflicting_shared_and_exclusive_borrows_are_rejected() {
    let dir = work_dir("alias");
    let path = write_program(
        &dir,
        "alias.syla",
        r#"Edition 2026.

record Point { x: Integer, y: Integer.}

let mutable point = Point { x: 1, y: 2 }.
let shared = Borrow point.
let exclusive = Mutably borrow point.
Yield shared.x + exclusive.x.
"#,
    );
    assert_rejected(&path, "E0302");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn field_mutation_through_a_live_shared_borrow_is_rejected() {
    let dir = work_dir("field_mut");
    let path = write_program(
        &dir,
        "field_mut.syla",
        r#"Edition 2026.

record Point { x: Integer, y: Integer.}

let mutable point = Point { x: 1, y: 2 }.
let shared = Borrow point.
Yield shared.x.
point.x = 99.
Yield shared.x.
"#,
    );
    // Without this rule the shared borrow would silently observe the mutation.
    assert_rejected(&path, "E0304");

    let compound = write_program(
        &dir,
        "field_compound.syla",
        r#"Edition 2026.

record Point { x: Integer, y: Integer.}

let mutable point = Point { x: 1, y: 2 }.
let shared = Borrow point.
Yield shared.x.
point.x += 3.
Yield shared.x.
"#,
    );
    assert_rejected(&compound, "E0304");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn mutation_through_a_shared_borrow_parameter_is_rejected() {
    let dir = work_dir("shared_param");
    let path = write_program(
        &dir,
        "shared_param.syla",
        r#"Edition 2026.

record Point { x: Integer, y: Integer.}

fn poke(borrow p: Point) {
    p.x = 5.
}

let point = Point { x: 1, y: 2 }.
poke(point).
"#,
    );
    assert_rejected(&path, "E0303");

    let mut_ok = write_program(
        &dir,
        "mut_param.syla",
        r#"Edition 2026.

record Point { x: Integer, y: Integer.}

fn poke(mutably borrow p: Point) {
    p.x = 5.
}

let mutable point = Point { x: 1, y: 2 }.
poke(point).
Yield point.x.
"#,
    );
    assert_vm_and_native(&mut_ok, &dir, &["5"]);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn reads_and_moves_while_exclusively_borrowed_are_rejected() {
    let dir = work_dir("excl");
    let read = write_program(
        &dir,
        "read.syla",
        r#"Edition 2026.

record Point { x: Integer, y: Integer.}

let mutable point = Point { x: 1, y: 2 }.
let exclusive = Mutably borrow point.
let q = point.y.
Yield q + exclusive.x.
"#,
    );
    assert_rejected(&read, "E0302");

    let moved = write_program(
        &dir,
        "move.syla",
        r#"Edition 2026.

record Point { x: Integer, y: Integer.}

let mutable point = Point { x: 1, y: 2 }.
let shared = Borrow point.
let moved = point.
Yield moved.x + shared.x.
"#,
    );
    assert_rejected(&moved, "E0304");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn partial_moves_keep_siblings_usable_and_reject_the_moved_field() {
    let dir = work_dir("partial");
    let ok = write_program(
        &dir,
        "partial.syla",
        r#"Edition 2026.

record Pair { a: String, b: String.}

let pair = Pair { a: "left", b: "right" }.
let first = pair.a.
Yield first.
Yield pair.b.
"#,
    );
    assert_vm_and_native(&ok, &dir, &["left", "right"]);

    let moved_field = write_program(
        &dir,
        "moved_field.syla",
        r#"Edition 2026.

record Pair { a: String, b: String.}

let pair = Pair { a: "left", b: "right" }.
let first = pair.a.
Yield first.
Yield pair.a.
"#,
    );
    assert_rejected(&moved_field, "E0301");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn reinitialization_after_a_move_is_allowed_and_observable() {
    let dir = work_dir("reinit");
    let path = write_program(
        &dir,
        "reinit.syla",
        r#"Edition 2026.

let mutable items = [1, 2, 3].
let taken = items.
Yield len(taken).
items = [7, 8].
Yield len(items).
"#,
    );
    assert_vm_and_native(&path, &dir, &["3", "2"]);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn loop_carried_moves_are_rejected_after_transfer() {
    let dir = work_dir("loop_move");
    let path = write_program(
        &dir,
        "loop_move.syla",
        r#"Edition 2026.

let items = [1, 2, 3].
let mut total = 0.
For i from 1 to 2 inclusive do:
    let taken = items.
    total += len(taken).
End.
Yield total.
Yield items.
"#,
    );
    // A move inside a loop would run twice; the second iteration must be rejected
    // with the dedicated loop-transfer diagnostic.
    assert_rejected(&path, "E0305");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn methods_with_borrow_and_mutably_borrow_receivers_work_and_respect_aliasing() {
    let dir = work_dir("methods");
    let path = write_program(
        &dir,
        "counter.syla",
        r#"Edition 2026.

record Counter { count: Integer.}

impl Counter {
    fn bump(mutably borrow self) {
        self.count = self.count + 1.
    }
    fn value(borrow self) -> Integer {
        return self.count.
    }
}

let mutable counter = Counter { count: 0 }.
counter.bump().
counter.bump().
Yield counter.value().
"#,
    );
    assert_vm_and_native(&path, &dir, &["2"]);

    let shared_receiver_mutation = write_program(
        &dir,
        "shared_receiver.syla",
        r#"Edition 2026.

let values = [1, 2].
let view = Borrow values.
view.push(3).
Yield len(values).
"#,
    );
    assert_rejected(&shared_receiver_mutation, "E0303");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn closure_captures_and_generic_calls_respect_ownership() {
    let dir = work_dir("closures");
    let path = write_program(
        &dir,
        "closures.syla",
        r#"Edition 2026.

fn first_of<T>(items: List<T>) -> T {
    return items[0].
}

let items = [4, 5, 6].
let taken = first_of(items).
Yield taken.
Yield items.
"#,
    );
    // `first_of` takes ownership, so using `items` afterwards must be rejected.
    let out = run_vm(&path);
    assert!(!out.status.success(), "use after move must be rejected");
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("E0301"),
        "expected E0301, got: {}",
        String::from_utf8_lossy(&out.stderr)
    );

    let capture = write_program(
        &dir,
        "capture.syla",
        r#"Edition 2026.

let base = 10.
let add_base = |value| value + base.
Yield add_base(5).
Yield base.
"#,
    );
    assert_vm_and_native(&capture, &dir, &["15", "10"]);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn borrowed_collections_are_iterable_indexable_and_length_aware() {
    let dir = work_dir("borrow_iter");
    let path = write_program(
        &dir,
        "borrow_iter.syla",
        r#"Edition 2026.

record Entry { label: String, amount: Integer.}

fn first_label(borrow items: List<Entry>) -> String {
    return items[0].label.
}

fn total(borrow items: List<Entry>) -> Integer {
    let mutable sum = 0.
    for each item in items {
        sum = sum + item.amount.
    }
    return sum.
}

fn describe(borrow items: List<Entry>) -> String {
    return first_label(items) + " " + to_string(total(items)) + " of " + to_string(len(items)).
}

let entries = [
    Entry { label: "a", amount: 4 },
    Entry { label: "b", amount: 6 },
].
let view = Borrow entries.
Yield describe(view).
Yield entries[1].amount.
"#,
    );
    assert_vm_and_native(&path, &dir, &["a 10 of 2", "6"]);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn reference_argument_mismatch_explains_safe_alternatives() {
    let dir = work_dir("ref_diag");
    let path = write_program(
        &dir,
        "ref_diag.syla",
        r#"Edition 2026.

fn shout(text: String) -> String {
    return text.upper().
}

let name = "Ada".
Yield shout(Borrow name).
"#,
    );
    let out = check(&path);
    assert!(!out.status.success());
    let rendered = String::from_utf8_lossy(&out.stderr).to_string();
    assert!(rendered.contains("E0202"), "got: {}", rendered);
    assert!(
        rendered.contains("shared reference") && rendered.contains("borrow"),
        "expected an explanation of the shared-reference mismatch, got: {}",
        rendered
    );
    let _ = fs::remove_dir_all(&dir);
}
