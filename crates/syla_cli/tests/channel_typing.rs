//! SYLA-005 Phase A: channel element-type integrity.
//!
//! A channel's generic element type must be semantically meaningful: the element
//! type is fixed by the first send (or by an explicit annotation or declaration)
//! and every later send/receive is checked against it. Before SYLA-005 an
//! inferred `channel()` produced `Channel<Any>`, which accepted payloads of any
//! type and made `recv` untyped.

use std::fs;
use std::path::PathBuf;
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
    let dir = std::env::temp_dir().join(format!(
        "syla_chanty_{}_{}_{}",
        tag,
        std::process::id(),
        nanos
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("create work dir");
    dir
}

fn check_source(tag: &str, src: &str) -> Output {
    let dir = work_dir(tag);
    let path = dir.join(format!("{}.syla", tag));
    fs::write(&path, src).expect("write program");
    let out = Command::new(syla_bin())
        .args(["check", path.to_str().unwrap()])
        .output()
        .expect("run syla check");
    let _ = fs::remove_dir_all(&dir);
    out
}

fn combined(out: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    )
}

fn assert_rejected(tag: &str, src: &str, needles: &[&str]) {
    let out = check_source(tag, src);
    let text = combined(&out);
    assert!(
        !out.status.success(),
        "expected `{}` to be rejected, but `syla check` succeeded:\n{}",
        tag,
        text
    );
    for needle in needles {
        assert!(
            text.contains(needle),
            "expected diagnostic for `{}` to mention `{}`, got:\n{}",
            tag,
            needle,
            text
        );
    }
}

fn assert_accepted(tag: &str, src: &str) {
    let out = check_source(tag, src);
    let text = combined(&out);
    assert!(
        out.status.success(),
        "expected `{}` to be accepted, but `syla check` failed:\n{}",
        tag,
        text
    );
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
    let path = dir.join(format!("{}.syla", tag));
    fs::write(&path, src).expect("write program");
    let exp: Vec<String> = expected.iter().map(|s| s.to_string()).collect();

    let vm = Command::new(syla_bin())
        .args(["run", path.to_str().unwrap()])
        .output()
        .expect("run vm");
    assert_eq!(out_lines(&vm), exp, "VM output mismatch in `{}`", tag);

    let exe = dir.join(if cfg!(windows) {
        format!("{}.exe", tag)
    } else {
        tag.to_string()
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
        "native build failed for `{}`:\n{}",
        tag,
        String::from_utf8_lossy(&build.stderr)
    );
    let nat = Command::new(&exe).output().expect("run native");
    assert_eq!(out_lines(&nat), expected, "Native output mismatch in `{}`", tag);

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn inferred_channel_element_type_is_fixed_by_first_send() {
    // The first send fixes `Channel<?T>` to `Integer`; the String payload must
    // then be rejected rather than silently erasing the element type.
    assert_rejected(
        "inferred_mixed_payload",
        r#"Edition 2026.
Require capability Concurrency.
let ch = channel().
ch.send(1).
ch.send("hello").
Yield "done".
"#,
        &["E0202", "channel send", "expected `Integer`", "found `String`"],
    );
}

#[test]
fn inferred_bounded_channel_element_type_is_fixed_by_first_send() {
    assert_rejected(
        "inferred_bounded_mixed",
        r#"Edition 2026.
Require capability Concurrency.
let ch = Channel::bounded(2).
ch.send("text").
ch.send(2.5).
Yield "done".
"#,
        &["E0202", "expected `String`", "found `Float`"],
    );
}

#[test]
fn annotated_channel_rejects_incompatible_payload() {
    assert_rejected(
        "annotated_mixed",
        r#"Edition 2026.
Require capability Concurrency.
let ch: Channel<Integer> = Channel::new().
ch.send("hello").
Yield "done".
"#,
        &["E0202", "expected `Integer`", "found `String`"],
    );
}

#[test]
fn receive_result_is_typed_by_channel_element() {
    // `recv` must return the element type, not `Any`: arithmetic on a String
    // element is a type error and string-only operations fail on Integer.
    assert_rejected(
        "recv_string_arithmetic",
        r#"Edition 2026.
Require capability Concurrency.
let ch: Channel<String> = Channel::new().
let count = ch.recv().
let total = count + 1.
Yield total.
"#,
        &["E0202", "Cannot add `String` and `Integer`"],
    );
    assert_rejected(
        "recv_integer_text",
        r#"Edition 2026.
Require capability Concurrency.
let ch: Channel<Integer> = Channel::new().
let n = ch.recv().
let label = "n=" + n.
Yield label.
"#,
        &["E0202"],
    );
    assert_accepted(
        "recv_integer_arithmetic",
        r#"Edition 2026.
Require capability Concurrency.
let ch: Channel<Integer> = Channel::new().
let n = ch.recv().
let total = n * 2.
Yield total.
"#,
    );
}

#[test]
fn channel_result_types_track_the_element_type() {
    assert_rejected(
        "try_recv_wrong_use",
        r#"Edition 2026.
Require capability Concurrency.
let ch: Channel<Integer> = Channel::new().
let item = ch.try_recv().unwrap().unwrap().
let bad = "x" + item.
Yield bad.
"#,
        &["E0202"],
    );
    assert_accepted(
        "recv_result_ok",
        r#"Edition 2026.
Require capability Concurrency.
let ch: Channel<Integer> = Channel::new().
match ch.recv_result():
    case Ok(v) => Yield v + 1.
    case Err(_) => Yield 0.
End.
"#,
    );
}

#[test]
fn nested_channel_element_types_are_preserved() {
    // `Channel<List<Integer>>` keeps the list element type through send/recv.
    assert_rejected(
        "nested_list_wrong_element",
        r#"Edition 2026.
Require capability Concurrency.
let ch: Channel<List<Integer>> = Channel::new().
ch.send(["a", "b"]).
Yield "done".
"#,
        &["E0202"],
    );
    assert_accepted(
        "nested_list_ok",
        r#"Edition 2026.
Require capability Concurrency.
let ch: Channel<List<Integer>> = Channel::new().
ch.send([1, 2, 3]).
let xs = ch.recv().
Yield xs.len().
"#,
    );
    // A channel of channels keeps the inner element type.
    assert_rejected(
        "nested_channel_wrong_element",
        r#"Edition 2026.
Require capability Concurrency.
let ch: Channel<Channel<Integer>> = Channel::new().
let inner: Channel<Integer> = Channel::new().
ch.send(inner).
let got = ch.recv().
got.send("not an integer").
Yield "done".
"#,
        &["E0202", "channel send"],
    );
}

#[test]
fn generic_channel_parameters_and_return_types_are_enforced() {
    assert_accepted(
        "generic_channel_signature",
        r#"Edition 2026.
Require capability Concurrency.

Define function tag_all(source: Channel<Integer>) returning Channel<String>:
    Let out be Channel::new().
    out.send("v=" + str(source.recv())).
    Return out.
End.

Let input: Channel<Integer> = Channel::new().
input.send(7).
Let labels be tag_all(input).
Yield labels.recv().
"#,
    );
    // Returning a differently typed channel is rejected. (A freshly constructed,
    // still unconstrained channel is polymorphic like an empty collection, so the
    // mismatch must involve a channel whose element type is already fixed.)
    assert_rejected(
        "generic_channel_return_mismatch",
        r#"Edition 2026.
Require capability Concurrency.

Define function wrong_return(source: Channel<Integer>) returning Channel<String>:
    Let out: Channel<Integer> = Channel::new().
    out.send(source.recv()).
    Return out.
End.

Let input: Channel<Integer> = Channel::new().
Let labels be wrong_return(input).
Yield "done".
"#,
        &["E0202", "expected `Channel<String>`", "found `Channel<Integer>`"],
    );
}

#[test]
fn shared_channel_api_metadata_matches_compiler_behaviour() {
    // The compiler's accepted method set and the documented/editor metadata are
    // the same table; every declared method must type-check, and an unknown one
    // must be rejected while naming the available methods.
    for method in syla_types::CHANNEL_METHODS {
        let body = if method.arity == 1 {
            format!("ch.{}(1).", method.name)
        } else {
            format!("let _ = ch.{}().", method.name)
        };
        let src = format!(
            "Edition 2026.\nRequire capability Concurrency.\nlet ch: Channel<Integer> = Channel::new().\n{}\n",
            body
        );
        let out = check_source(method.name, &src);
        let text = combined(&out);
        assert!(
            out.status.success(),
            "declared channel method `{}` was rejected by the compiler:\n{}",
            method.name,
            text
        );
    }

    assert_rejected(
        "unknown_channel_method",
        r#"Edition 2026.
Require capability Concurrency.
let ch: Channel<Integer> = Channel::new().
ch.sneak(1).
Yield 0.
"#,
        &["E0211", "sneak", "Available channel methods", "send"],
    );
}

#[test]
fn typed_channel_pipeline_runs_identically_on_vm_and_native() {
    let src = r#"Edition 2026.
Require capability Concurrency.

let data: Channel<Integer> = Channel::bounded(4).

let producer = spawn {
    data.send(7).
    data.send(14).
    data.send(21).
    return 0.
}.

let a = data.recv().
let b = data.recv().
let c = data.recv().
let _ = await producer.
Yield a + b + c.
Yield a * b - c.
Yield str(a) + "/" + str(b) + "/" + str(c).
"#;
    assert_vm_and_native("typed_pipeline", src, &["42", "77", "7/14/21"]);
}
