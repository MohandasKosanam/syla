//! SYLA-003 Phase 1: independent semantic reliability.
//!
//! Expectations here are derived from the language specification rather than
//! from another backend's output: equality/hashing key contracts, container
//! semantics, evaluation order and optimizer equivalence.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::{SystemTime, UNIX_EPOCH};

fn syla_bin() -> &'static str {
    env!("CARGO_BIN_EXE_syla")
}

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .to_path_buf()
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
    let dir = std::env::temp_dir().join(format!("sem_{}_{}_{}", tag, std::process::id(), nanos));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("create work dir");
    dir
}

fn write_program(dir: &Path, name: &str, src: &str) -> PathBuf {
    let path = dir.join(name);
    fs::write(&path, src).expect("write program");
    path
}

fn run_with(path: &Path, extra: &[&str]) -> Output {
    let mut args = vec!["run".to_string(), path.to_str().unwrap().to_string()];
    args.extend(extra.iter().map(|s| s.to_string()));
    Command::new(syla_bin())
        .args(&args)
        .output()
        .expect("spawn run")
}

fn check(path: &Path) -> Output {
    Command::new(syla_bin())
        .args(["check", path.to_str().unwrap()])
        .output()
        .expect("spawn check")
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

fn assert_vm_and_native(path: &Path, dir: &Path, expected: &[&str]) {
    let expected: Vec<String> = expected.iter().map(|s| s.to_string()).collect();
    assert_eq!(lines(&run_with(path, &[])), expected, "VM mismatch");
    let exe = dir.join(if cfg!(windows) { "sem.exe" } else { "sem" });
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
        .expect("native build");
    assert!(
        build.status.success(),
        "native build failed: {}",
        String::from_utf8_lossy(&build.stderr)
    );
    let native = Command::new(&exe).output().expect("run native");
    assert_eq!(lines(&native), expected, "native mismatch");
}

#[test]
fn map_keys_are_restricted_to_scalar_types_at_compile_time() {
    let dir = work_dir("keys");
    let literal = write_program(
        &dir,
        "float_key.syla",
        "Edition 2026.\nlet m = {1.5: \"half\"}.\nYield m[1.5].\n",
    );
    let out = check(&literal);
    assert!(!out.status.success(), "Float map keys must be rejected");
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("E0227"),
        "expected E0227, got: {}",
        String::from_utf8_lossy(&out.stderr)
    );

    let annotated = write_program(
        &dir,
        "annotated.syla",
        "Edition 2026.\nlet m: Map<Float, String> = {}.\nYield len(m).\n",
    );
    let out = check(&annotated);
    assert!(
        !out.status.success(),
        "Map<Float, String> annotations must be rejected"
    );
    assert!(String::from_utf8_lossy(&out.stderr).contains("E0227"));
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn scalar_map_keys_round_trip_on_vm_and_native() {
    let dir = work_dir("scalarkeys");
    let path = write_program(
        &dir,
        "scalars.syla",
        r#"Edition 2026.

let numbers = {1: "one", 2: "two"}.
let words = {"a": 1, "b": 2}.
let flags = {true: "yes", false: "no"}.
let characters = {'x': 1, 'y': 2}.
Yield numbers[1].
Yield numbers[2].
Yield words["b"].
Yield flags[true].
Yield characters['y'].
"#,
    );
    assert_vm_and_native(&path, &dir, &["one", "two", "2", "yes", "2"]);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn float_sets_keep_the_equality_contract_for_negative_zero() {
    let dir = work_dir("negzero");
    let path = write_program(
        &dir,
        "negzero.syla",
        r#"Edition 2026.

let mutable values: Set<Float> = Set::new().
let negative = -0.0.
Yield negative == 0.0.
Yield values.insert(negative).
Yield values.contains(0.0).
Yield values.insert(0.0).
Yield values.len().
"#,
    );
    // -0.0 == 0.0, so inserting the second must not create a second element.
    assert_vm_and_native(&path, &dir, &["true", "true", "true", "false", "1"]);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn structural_equality_covers_nested_composites() {
    let dir = work_dir("equality");
    let path = write_program(
        &dir,
        "equality.syla",
        r#"Edition 2026.

record Point { x: Integer, y: Integer.}
choice Shape { Circle(Float), Square(Float).}

Yield (1, (2, 3)) == (1, (2, 3)).
Yield (1, (2, 3)) == (1, (2, 4)).
Yield [[1], [2]] == [[1], [2]].
Yield [[1], [2]] == [[2], [1]].
Yield [1, 2] == [2, 1].
Yield Point { x: 1, y: 2 } == Point { x: 1, y: 2 }.
Yield Point { x: 1, y: 2 } == Point { x: 2, y: 2 }.
Yield Shape::Circle(1.5) == Shape::Circle(1.5).
Yield Shape::Circle(1.5) == Shape::Square(1.5).
Yield Some(3) == Some(3).
Yield Some(3) == None.
Yield Ok(1) == Ok(1).
Yield Ok(1) == Err("no").
Yield "abc" == "abc".
Yield 'a' < 'b'.
"#,
    );
    assert_vm_and_native(
        &path,
        &dir,
        &[
            "true", "false", "true", "false", "false", "true", "false", "true", "false",
            "true", "false", "true", "false", "true", "true",
        ],
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn nested_tuple_and_list_keys_hash_consistently_in_sets() {
    let dir = work_dir("nestedkeys");
    let path = write_program(
        &dir,
        "nested_keys.syla",
        r#"Edition 2026.

let mutable points: Set<(Integer, Integer)> = Set::new().
Yield points.insert((1, 2)).
Yield points.insert((1, 2)).
Yield points.insert((2, 1)).
Yield points.len().
Yield points.contains((1, 2)).

let mutable lists: Set<List<Integer>> = Set::new().
Yield lists.insert([1, 2]).
Yield lists.insert([1, 2]).
Yield lists.len().
Yield lists.contains([1, 2]).
"#,
    );
    assert_vm_and_native(&path, &dir, &["true", "false", "true", "2", "true", "true", "false", "1", "true"]);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn optimizer_preserves_observable_order_and_traps() {
    let dir = work_dir("optimizer");
    let effects = write_program(
        &dir,
        "effects.syla",
        r#"Edition 2026.

fn left() -> Integer {
    Yield 1.
    return 1.
}

fn right() -> Integer {
    Yield 2.
    return 2.
}

fn fail() -> Integer {
    return 1 / 0.
}

let total = left() + right().
Yield total.
let mutable sum = 0.
For i from 1 to 4 inclusive do:
    sum += i.
End.
Yield sum.
Yield 2 ** 10.
Yield (5 % 3) + (2 * 3).
"#,
    );
    let optimized = lines(&run_with(&effects, &[]));
    let unoptimized = lines(&run_with(&effects, &["--no-opt"]));
    assert_eq!(optimized, unoptimized, "optimizer changed observable order");
    assert_eq!(
        optimized,
        vec!["1", "2", "3", "10", "1024", "8"],
        "unexpected optimized result"
    );

    let trap = write_program(
        &dir,
        "trap.syla",
        r#"Edition 2026.

fn fail() -> Integer {
    return 1 / 0.
}

Yield fail() + 1.
"#,
    );
    let with_opt = run_with(&trap, &[]);
    let without_opt = run_with(&trap, &["--no-opt"]);
    assert!(!with_opt.status.success(), "division by zero must trap");
    assert!(!without_opt.status.success(), "division by zero must trap");
    let opt_err = String::from_utf8_lossy(&with_opt.stderr).to_string();
    let no_opt_err = String::from_utf8_lossy(&without_opt.stderr).to_string();
    assert_eq!(opt_err.trim(), no_opt_err.trim(), "trap message changed");
    assert!(opt_err.contains("division by zero"), "got: {}", opt_err);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn optimizer_preserves_the_whole_example_corpus() {
    let root = repo_root();
    let mut examples = Vec::new();
    for entry in fs::read_dir(root.join("examples")).expect("read examples") {
        let path = entry.expect("dir entry").path();
        if path.extension().and_then(|e| e.to_str()) == Some("syla") {
            examples.push(path);
        }
    }
    examples.sort();
    assert!(examples.len() >= 10, "expected the example corpus");

    for path in examples {
        let unique = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("example");
        // `run` resolves module imports relative to the file, so run in place.
        let optimized = run_with(&path, &[]);
        let unoptimized = run_with(&path, &["--no-opt"]);
        assert_eq!(
            optimized.status.success(),
            unoptimized.status.success(),
            "optimizer changed success for `{}`",
            unique
        );
        assert_eq!(
            String::from_utf8_lossy(&optimized.stdout),
            String::from_utf8_lossy(&unoptimized.stdout),
            "optimizer changed output for `{}`",
            unique
        );
    }
}

#[test]
fn wasm_build_rejects_tasks_unless_the_single_threaded_profile_is_selected() {
    let dir = work_dir("wasm_warn");
    let path = write_program(
        &dir,
        "tasks.syla",
        r#"Edition 2026.

let channel = Channel::new().
let worker = spawn {
    channel.send(7).
    return 7.
}.
Yield channel.recv().
Yield await worker.
"#,
    );
    let out = Command::new(syla_bin())
        .args([
            "build",
            path.to_str().unwrap(),
            "--target",
            "wasm",
            "-o",
            dir.join("tasks.wasm").to_str().unwrap(),
        ])
        .output()
        .expect("wasm build");
    assert!(
        !out.status.success(),
        "concurrent programs must not silently lower to sequential execution"
    );
    let refused = String::from_utf8_lossy(&out.stderr).to_string();
    assert!(
        refused.contains("E0412") && refused.contains("--execution-profile"),
        "expected an explicit profile refusal, got: {}",
        refused
    );

    let explicit = Command::new(syla_bin())
        .args([
            "build",
            path.to_str().unwrap(),
            "--target",
            "wasm",
            "--execution-profile",
            "single-threaded",
            "-o",
            dir.join("tasks.wasm").to_str().unwrap(),
        ])
        .output()
        .expect("wasm build with profile");
    assert!(
        explicit.status.success(),
        "explicit profile build failed: {}",
        String::from_utf8_lossy(&explicit.stderr)
    );
    let note = String::from_utf8_lossy(&explicit.stderr).to_string();
    assert!(
        note.contains("single-threaded") && note.contains("inline"),
        "expected an explicit profile note, got: {}",
        note
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn function_typed_parameters_accept_closures_on_vm_and_native() {
    let dir = work_dir("hof");
    let path = write_program(
        &dir,
        "hof.syla",
        r#"Edition 2026.

fn fold<T, U>(borrow items: List<T>, start: U, step: (U, T) -> U) -> U {
    let mutable acc = start.
    for each item in items {
        acc = step(Clone acc, item).
    }
    return acc.
}

fn select<T>(borrow items: List<T>, keep: (T) -> Boolean) -> List<T> {
    let mutable kept: List<T> = [].
    for each item in items {
        if keep(item) {
            kept.push(item).
        }
    }
    return kept.
}

let numbers = [1, 2, 3, 4, 5].
let doubled = fold(numbers, 0, |acc, n| acc + n * 2).
Yield doubled.
let evens = select(numbers, |n| n % 2 == 0).
Yield len(evens).
Yield fold(select(numbers, |n| n > 3), "", |acc, n| acc + to_string(n)).
"#,
    );
    assert_vm_and_native(&path, &dir, &["30", "2", "45"]);
    let _ = fs::remove_dir_all(&dir);
}
