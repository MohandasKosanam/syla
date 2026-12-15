//! P1-01 C99 reclamation, exercised by execution.
//!
//! The generated C runtime counts live bytes of tracked values (objects plus
//! their payload buffers). `SYLA_REPORT_LIVE=1` prints `live_bytes=...` at
//! exit and `SYLA_MAX_ALLOC_BYTES=<n>` makes exceeding `n` live bytes a hard
//! failure. These tests run real C99 binaries and check that:
//!
//! - a loop that creates, copies, borrows and drops values keeps live bytes
//!   bounded (no leak of bindings or per-iteration temporaries);
//! - truthful reports are required: live bytes at exit must be small relative
//!   to the bytes allocated over the whole run;
//! - the ceiling really fires for a program that keeps every value alive, so a
//!   stubbed allocator that never frees cannot pass.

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
        "syla_c99_reclaim_{}_{}_{}",
        tag,
        std::process::id(),
        nanos
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("create work dir");
    dir
}

fn c99_available() -> bool {
    syla_codegen::c99::find_c_compiler().is_some()
}

/// Build `src` for the C99 backend and run it with the given environment.
/// Returns `None` only when no host C compiler exists and `SYLA_REQUIRE_CC`
/// is not set; that is the same contract the other C99 tests use.
fn build_and_run(src: &str, tag: &str, envs: &[(&str, &str)]) -> Option<Output> {
    let dir = work_dir(tag);
    let prog = dir.join("main.syla");
    fs::write(&prog, src).expect("write program");
    let exe = dir.join(if cfg!(windows) { "probe.exe" } else { "probe" });
    let build = Command::new(syla_bin())
        .args([
            "build",
            prog.to_str().unwrap(),
            "--target",
            "native-c",
            "-o",
            exe.to_str().unwrap(),
        ])
        .output()
        .expect("build c99");
    if !build.status.success() {
        let err = String::from_utf8_lossy(&build.stderr);
        if std::env::var("SYLA_REQUIRE_CC").as_deref() == Ok("1") {
            panic!("SYLA_REQUIRE_CC=1 but C99 build failed:\n{}", err);
        }
        assert!(
            err.contains("No C99 compiler found"),
            "unexpected C99 failure:\n{}",
            err
        );
        return None;
    }
    let mut cmd = Command::new(&exe);
    for (k, v) in envs {
        cmd.env(k, v);
    }
    let out = cmd.output().expect("run c99 probe");
    let _ = fs::remove_dir_all(&dir);
    Some(out)
}

fn stderr_text(out: &Output) -> String {
    String::from_utf8_lossy(&out.stderr).replace("\r\n", "\n")
}

fn live_bytes(out: &Output) -> Option<u64> {
    stderr_text(out)
        .lines()
        .find_map(|l| l.strip_prefix("live_bytes="))
        .and_then(|rest| rest.split_whitespace().next())
        .and_then(|n| n.parse().ok())
}

fn peak_bytes(out: &Output) -> Option<u64> {
    stderr_text(out)
        .lines()
        .find_map(|l| l.split_whitespace().find_map(|f| f.strip_prefix("peak_bytes=")))
        .and_then(|n| n.parse().ok())
}

const CHURN: &str = r#"Edition 2026.

Define record Node with
    label: String,
    weight: Integer
End.

fn make_node(k: Integer) -> Node {
    return Node { label: to_string(k), weight: k }.
}

fn classify(n: Integer) -> String {
    if n > 3 {
        return "big".
    }
    return "small".
}

fn pick(flag: Boolean) -> String {
    Let mutable a be "alpha".
    let b = "beta".
    if flag {
        return a.
    }
    a = a + "-x".
    return b.
}

Let mutable acc be 0.
Let mutable i be 0.
while i < 20000 {
    let n = make_node(i).
    let alias = Clone n.label.
    let total = n.weight + len(alias).
    let s = pick(i % 2 == 0).
    let c = classify(total).
    Let mutable xs: List<Integer> be [].
    xs.push(total).
    xs.push(len(s)).
    xs.push(len(c)).
    xs[0] = total + 1.
    acc = acc + len(xs) + xs[0].
    i = i + 1.
}
Yield acc.
"#;

#[test]
fn c99_loop_churn_reclaims_bindings_and_temporaries() {
    if !c99_available() {
        if std::env::var("SYLA_REQUIRE_CC").as_deref() == Ok("1") {
            panic!("SYLA_REQUIRE_CC=1 but no host C compiler");
        }
        return;
    }
    let out = build_and_run(CHURN, "churn", &[("SYLA_REPORT_LIVE", "1")])
        .expect("C99 compiler present");
    assert!(
        out.status.success(),
        "probe failed:\n{}",
        stderr_text(&out)
    );
    // acc = sum(i + len(to_string(i)) + 4) for i in 0..20000.
    assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "200158890");
    let live = live_bytes(&out).expect("live_bytes report");
    let peak = peak_bytes(&out).expect("peak_bytes report");
    // 20,000 iterations each allocate well over 200 bytes; a leaking run keeps
    // tens of megabytes live (measured 22,960,048 before reclamation existed).
    assert!(
        live < 2_000_000,
        "live bytes at exit too high: {} (peak {})",
        live,
        peak
    );
}

/// A function that builds and returns a fresh value owns it; the caller may
/// release the unnamed result. A function that returns a parameter does not
/// own it, so its result must stay borrowed.
const CALL_RESULTS: &str = r#"Edition 2026.

fn label(n: Integer) -> String {
    return "item-" + to_string(n).
}

fn echo(s: String) -> String {
    return s.
}

Let mutable seen be 0.
Let mutable i be 0.
while i < 200000 {
    seen = seen + len(label(i)).
    i = i + 1.
}
let back = echo("literal").
Yield seen + len(back).
"#;

#[test]
fn c99_owned_call_results_are_released_and_borrowed_ones_kept() {
    if !c99_available() {
        if std::env::var("SYLA_REQUIRE_CC").as_deref() == Ok("1") {
            panic!("SYLA_REQUIRE_CC=1 but no host C compiler");
        }
        return;
    }
    let out = build_and_run(
        CALL_RESULTS,
        "call_results",
        &[("SYLA_REPORT_LIVE", "1"), ("SYLA_MAX_ALLOC_BYTES", "2000000")],
    )
    .expect("C99 compiler present");
    assert!(
        out.status.success(),
        "probe failed:\n{}",
        stderr_text(&out)
    );
    // seen = sum(5 + len(to_string(i))) for i in 0..200000 = 2088890,
    // plus len("literal") = 7.
    assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "2088897");
    let live = live_bytes(&out).expect("live_bytes report");
    assert!(
        live < 2_000_000,
        "owned call results leaked: live bytes at exit {}",
        live
    );
}

#[test]
fn c99_allocation_ceiling_trips_only_for_retained_values() {
    if !c99_available() {
        if std::env::var("SYLA_REQUIRE_CC").as_deref() == Ok("1") {
            panic!("SYLA_REQUIRE_CC=1 but no host C compiler");
        }
        return;
    }
    // The churn program never keeps more than a handful of values alive, so a
    // 2 MB ceiling must not fire across 20,000 iterations.
    let ok = build_and_run(
        CHURN,
        "ceiling_ok",
        &[("SYLA_MAX_ALLOC_BYTES", "2000000")],
    )
    .expect("C99 compiler present");
    assert!(
        ok.status.success(),
        "ceiling fired for a reclaiming program:\n{}",
        stderr_text(&ok)
    );

    // A program that keeps every string it makes must exceed the same ceiling.
    let retain_all = r#"Edition 2026.
Let mutable keep: List<String> be [].
Let mutable i be 0.
while i < 40000 {
    keep.push("item-" + to_string(i)).
    i = i + 1.
}
Yield len(keep).
"#;
    let over = build_and_run(
        retain_all,
        "ceiling_over",
        &[("SYLA_MAX_ALLOC_BYTES", "2000000")],
    )
    .expect("C99 compiler present");
    assert!(
        !over.status.success(),
        "ceiling did not fire for retained values; stderr:\n{}",
        stderr_text(&over)
    );
    let err = stderr_text(&over);
    assert!(
        err.contains("allocation limit exceeded"),
        "expected an explicit allocation-limit error, got:\n{}",
        err
    );
}
