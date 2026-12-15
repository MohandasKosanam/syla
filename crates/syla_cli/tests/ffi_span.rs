//! SYLA-006 foreign-span acceptance suite.
//!
//! A `Bytes` foreign parameter is one logical argument that expands to two
//! physical C arguments: `const unsigned char*` and `size_t`. The buffer is
//! borrowed read-only for the duration of the call and stays owned by SYLA, so
//! the callee receives an explicit length and cannot justify reading past it.
//!
//! These tests build a real C shared library with the host compiler, call it
//! from a generated native executable, and check the observed values. The VM
//! dispatcher is arity-compositional and cannot perform the expansion, so its
//! refusal is asserted explicitly instead of being papered over.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

fn syla_bin() -> &'static str {
    env!("CARGO_BIN_EXE_syla")
}

fn temp_dir(prefix: &str) -> PathBuf {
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
    let dir = std::env::temp_dir().join(format!("{}_{}_{}", prefix, std::process::id(), nanos));
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

fn lines(raw: &[u8]) -> Vec<String> {
    String::from_utf8_lossy(raw)
        .replace("\r\n", "\n")
        .lines()
        .map(|l| l.to_string())
        .collect()
}

fn compiler_available() -> bool {
    let found = syla_codegen::c99::find_c_compiler().is_some();
    if !found {
        if syla_diagnostics::require_cc_strict() {
            panic!("SYLA_REQUIRE_CC=1 is set but no host C compiler was found");
        }
        eprintln!("SKIPPED C fixture: no host C compiler found");
    }
    found
}

const SPAN_FIXTURE_C: &str = r#"
#include <stdint.h>
#include <stddef.h>

#if defined(_WIN32)
#define SYLA_EXPORT __declspec(dllexport)
#else
#define SYLA_EXPORT
#endif

/* Reads exactly `n` bytes: the caller supplies the bound. */
SYLA_EXPORT int64_t span_sum(const unsigned char *p, size_t n) {
    int64_t total = 0;
    for (size_t i = 0; i < n; i++) total += (int64_t)p[i];
    return total;
}

SYLA_EXPORT int64_t span_count(const unsigned char *p, size_t n) {
    (void)p;
    return (int64_t)n;
}

SYLA_EXPORT int64_t span_has_zero(const unsigned char *p, size_t n) {
    for (size_t i = 0; i < n; i++) if (p[i] == 0) return 1;
    return 0;
}
"#;

fn build_fixture(dir: &Path) -> PathBuf {
    let src = dir.join("span_fixture.c");
    fs::write(&src, SPAN_FIXTURE_C).expect("write fixture");
    syla_codegen::c99::compile_c_shared_library(&src, dir, "span_fixture")
        .expect("compile C shared library fixture")
}

fn span_program(lib: &Path) -> String {
    let lib = lib.to_string_lossy().replace('\\', "/");
    format!(
        r#"Edition 2026.
Require capability Ffi.
Extern "C" from "{lib}" fn span_sum(borrow data: Bytes) -> Integer.
Extern "C" from "{lib}" fn span_count(borrow data: Bytes) -> Integer.
Extern "C" from "{lib}" fn span_has_zero(borrow data: Bytes) -> Integer.

Let data be bytes::from_list([1, 2, 250, 0, 255]).unwrap().
Yield span_sum(Borrow data).
Yield span_count(Borrow data).
Yield span_has_zero(Borrow data).

Let empty be bytes::from_list([]).unwrap().
Yield span_sum(Borrow empty).
Yield span_count(Borrow empty).
Yield span_has_zero(Borrow empty).
"#
    )
}

#[test]
fn borrowed_bytes_span_expands_to_pointer_and_length_on_native() {
    if !compiler_available() {
        return;
    }
    let dir = temp_dir("syla_ffi_span");
    let lib = build_fixture(&dir);
    let prog = dir.join("span.syla");
    fs::write(&prog, span_program(&lib)).expect("write span program");

    let exe = dir.join(if cfg!(windows) {
        "span_nat.exe"
    } else {
        "span_nat"
    });
    let build = Command::new(syla_bin())
        .args([
            "build",
            prog.to_str().unwrap(),
            "--target",
            "native",
            "-o",
            exe.to_str().unwrap(),
        ])
        .output()
        .expect("spawn native build");
    assert!(
        build.status.success(),
        "native build failed:\n{}",
        String::from_utf8_lossy(&build.stderr)
    );

    let run = Command::new(&exe).output().expect("run native binary");
    assert!(
        run.status.success(),
        "native execution failed:\n{}",
        String::from_utf8_lossy(&run.stderr)
    );
    // Independently computed: 1+2+250+0+255 = 508, five bytes, contains a zero;
    // an empty span is a zero-length borrowed view.
    assert_eq!(
        lines(&run.stdout),
        vec!["508", "5", "1", "0", "0", "0"],
        "borrowed span results diverged"
    );
}

#[test]
fn vm_rejects_borrowed_bytes_spans_explicitly() {
    if !compiler_available() {
        return;
    }
    let dir = temp_dir("syla_ffi_span_vm");
    let lib = build_fixture(&dir);
    let prog = dir.join("span.syla");
    fs::write(&prog, span_program(&lib)).expect("write span program");
    let run = Command::new(syla_bin())
        .args(["run", prog.to_str().unwrap()])
        .output()
        .expect("spawn syla run");
    assert!(!run.status.success(), "VM must not fake a Bytes span call");
    let err = String::from_utf8_lossy(&run.stderr);
    assert!(
        err.contains("borrowed `Bytes` span") && err.contains("--target native"),
        "VM diagnostic must name the span limitation, got:\n{}",
        err
    );
}

#[test]
fn bytes_is_rejected_as_a_foreign_return_type() {
    let dir = temp_dir("syla_ffi_span_ret");
    let prog = dir.join("span_ret.syla");
    fs::write(
        &prog,
        "Edition 2026.\nRequire capability Ffi.\nExtern \"C\" from \"./nope.dll\" fn span_out() -> Bytes.\n",
    )
    .expect("write program");
    let check = Command::new(syla_bin())
        .args(["check", prog.to_str().unwrap()])
        .output()
        .expect("spawn syla check");
    assert!(!check.status.success(), "Bytes return must be rejected");
    let err = String::from_utf8_lossy(&check.stderr);
    assert!(
        err.contains("E0414"),
        "expected E0414 for a Bytes return type, got:\n{}",
        err
    );
}
