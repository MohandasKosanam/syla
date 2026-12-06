//! SYLA-006 mutable foreign output buffer acceptance suite.

use std::fs;
use std::path::PathBuf;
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

const FIXTURE_C: &str = r#"
#include <stdint.h>
#include <stddef.h>

#if defined(_WIN32)
#define SYLA_EXPORT __declspec(dllexport)
#else
#define SYLA_EXPORT
#endif

SYLA_EXPORT int64_t fill_seq(unsigned char *buf, size_t cap) {
    size_t n = cap < 4 ? cap : 4;
    for (size_t i = 0; i < n; i++) buf[i] = (unsigned char)(i + 1);
    return (int64_t)n;
}
"#;

fn build_fixture(dir: &std::path::Path) -> PathBuf {
    let src = dir.join("buf_fixture.c");
    fs::write(&src, FIXTURE_C).expect("write fixture");
    syla_codegen::c99::compile_c_shared_library(&src, dir, "buf_fixture")
        .expect("compile C shared library fixture")
}

fn program(lib: &std::path::Path) -> String {
    let lib = lib.to_string_lossy().replace('\\', "/");
    format!(
        r#"Edition 2026.
Require capability Ffi.
Extern "C" from "{lib}" fn fill_seq(mutably borrow buf: Bytes) -> Integer.

Let mutable buf be bytes::from_list([0, 0, 0, 0, 0]).unwrap().
Let n be fill_seq(Mutably borrow buf).
Yield n.
Yield buf.len().
"#
    )
}

#[test]
fn mutable_bytes_buffer_updates_caller_length() {
    if !compiler_available() {
        return;
    }
    let dir = temp_dir("syla_ffi_mutbuf");
    let lib = build_fixture(&dir);
    let prog = dir.join("mutbuf.syla");
    fs::write(&prog, program(&lib)).expect("write program");

    let exe = dir.join(if cfg!(windows) { "mutbuf_nat.exe" } else { "mutbuf_nat" });
    let build = Command::new(syla_bin())
        .args(["build", prog.to_str().unwrap(), "--target", "native", "-o", exe.to_str().unwrap()])
        .output()
        .expect("spawn native build");
    assert!(build.status.success(), "native build failed:\n{}", String::from_utf8_lossy(&build.stderr));

    let run = Command::new(&exe).output().expect("run native binary");
    assert!(run.status.success(), "native execution failed:\n{}\nstdout:{}", String::from_utf8_lossy(&run.stderr), String::from_utf8_lossy(&run.stdout));
    assert_eq!(lines(&run.stdout), vec!["4", "4"], "mutable buffer results diverged");
}

#[test]
fn vm_rejects_mutable_bytes_buffers() {
    if !compiler_available() {
        return;
    }
    let dir = temp_dir("syla_ffi_mutbuf_vm");
    let lib = build_fixture(&dir);
    let prog = dir.join("mutbuf.syla");
    fs::write(&prog, program(&lib)).expect("write program");
    let run = Command::new(syla_bin())
        .args(["run", prog.to_str().unwrap()])
        .output()
        .expect("spawn syla run");
    assert!(!run.status.success(), "VM must not fake a mutable Bytes buffer call");
    let err = String::from_utf8_lossy(&run.stderr);
    assert!(err.contains("borrowed `Bytes` span") && err.contains("--target native"), "VM diagnostic must name limitation, got:\n{}", err);
}