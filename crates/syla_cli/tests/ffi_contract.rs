//! SYLA-005 Phase D: the foreign-call contract is validated before code
//! generation.
//!
//! Foreign declarations are an explicit trust boundary. An unsupported
//! signature must be rejected at compile time (it previously lowered silently to
//! an integer word), the ABI must be one with a defined contract, and the library
//! must be named by an explicit confined path so the host loader search order can
//! never pick an unintended library.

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
    let dir = std::env::temp_dir().join(format!(
        "syla_fficontract_{}_{}_{}",
        tag,
        std::process::id(),
        nanos
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("create work dir");
    dir
}

fn check_source(dir: &Path, tag: &str, src: &str) -> Output {
    let path = dir.join(format!("{}.syla", tag));
    fs::write(&path, src).expect("write program");
    Command::new(syla_bin())
        .args(["check", path.to_str().unwrap()])
        .output()
        .expect("run syla check")
}

fn combined(out: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    )
}

fn assert_rejected(dir: &Path, tag: &str, src: &str, needles: &[&str]) {
    let out = check_source(dir, tag, src);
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
            "expected `{}` diagnostic to mention `{}`, got:\n{}",
            tag,
            needle,
            text
        );
    }
}

#[test]
fn unsupported_foreign_abi_types_are_rejected_at_compile_time() {
    let dir = work_dir("unsupported_types");

    // A container has no C ABI representation; it must not become an i64.
    assert_rejected(
        &dir,
        "list_param",
        r#"Edition 2026.
Require capability Ffi.
Extern "C" from "./lib/libdemo.dll" fn total(xs: List<Integer>) -> Integer.
Yield total([1, 2]).
"#,
        &["E0414", "List<Integer>", "total"],
    );

    // Choices and records are likewise unsupported.
    assert_rejected(
        &dir,
        "option_return",
        r#"Edition 2026.
Require capability Ffi.
Extern "C" from "./lib/libdemo.dll" fn probe() -> Option<Integer>.
Yield probe().
"#,
        &["E0414", "Option<Integer>"],
    );

    // Character has no defined C contract either (unlike Text/String).
    assert_rejected(
        &dir,
        "char_param",
        r#"Edition 2026.
Require capability Ffi.
Extern "C" from "./lib/libdemo.dll" fn echo_char(c: Character) -> Integer.
Yield echo_char("a").
"#,
        &["E0414", "Character"],
    );

    // Supported scalar signatures are still accepted.
    let ok = check_source(
        &dir,
        "supported_signature",
        r#"Edition 2026.
Require capability Ffi.
Extern "C" from "./lib/libdemo.dll" fn mix(a: Integer, b: Float, c: Boolean, d: Text) -> Text.
Yield mix(1, 2.0, true, "x").
"#,
    );
    assert!(
        ok.status.success(),
        "supported scalar FFI signature must be accepted:\n{}",
        combined(&ok)
    );

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn non_c_abi_foreign_declarations_are_rejected() {
    let dir = work_dir("non_c_abi");
    assert_rejected(
        &dir,
        "stdcall",
        r#"Edition 2026.
Require capability Ffi.
Extern "stdcall" from "./lib/libdemo.dll" fn legacy(a: Integer) -> Integer.
Yield legacy(1).
"#,
        &["E0413", "stdcall"],
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn unconfined_foreign_library_paths_are_rejected() {
    let dir = work_dir("library_paths");

    // A bare name would be resolved through the host loader search order.
    assert_rejected(
        &dir,
        "bare_name",
        r#"Edition 2026.
Require capability Ffi.
Extern "C" from "demo.dll" fn f() -> Integer.
Yield f().
"#,
        &["E0415", "demo.dll"],
    );

    // Parent traversal is not reproducible and is rejected.
    assert_rejected(
        &dir,
        "traversal",
        r#"Edition 2026.
Require capability Ffi.
Extern "C" from "../outside/libdemo.dll" fn f() -> Integer.
Yield f().
"#,
        &["E0415", "../outside/libdemo.dll"],
    );

    assert_rejected(
        &dir,
        "empty_path",
        r#"Edition 2026.
Require capability Ffi.
Extern "C" from "" fn f() -> Integer.
Yield f().
"#,
        &["E0415"],
    );

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn missing_foreign_library_reports_an_actionable_runtime_diagnostic() {
    let dir = work_dir("missing_library");
    let missing = dir.join("absent_library_file.dll");
    let escaped = missing.to_string_lossy().replace('\\', "/");
    let path = dir.join("missing.syla");
    fs::write(
        &path,
        format!(
            r#"Edition 2026.
Require capability Ffi.
Extern "C" from "{lib}" fn nothing_here(a: Integer) -> Integer.
Yield nothing_here(1).
"#,
            lib = escaped
        ),
    )
    .expect("write program");

    let out = Command::new(syla_bin())
        .args(["run", path.to_str().unwrap()])
        .output()
        .expect("run syla");
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(!out.status.success(), "expected a missing-library failure");
    assert!(
        text.contains("Failed to load FFI shared library"),
        "expected an actionable load diagnostic, got:\n{}",
        text
    );
    assert!(
        text.contains("absent_library_file.dll"),
        "diagnostic must name the requested library, got:\n{}",
        text
    );

    let _ = fs::remove_dir_all(&dir);
}
