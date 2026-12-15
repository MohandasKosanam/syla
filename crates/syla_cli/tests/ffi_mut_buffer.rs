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

SYLA_EXPORT int64_t fill_negative(unsigned char *buf, size_t cap) {
    (void)buf; (void)cap;
    return -1;
}

SYLA_EXPORT int64_t fill_overflow(unsigned char *buf, size_t cap) {
    (void)buf;
    return (int64_t)cap + 1;
}

SYLA_EXPORT int64_t fill_zero(unsigned char *buf, size_t cap) {
    (void)buf; (void)cap;
    return 0;
}

SYLA_EXPORT int64_t span_sum(const unsigned char *p, size_t n) {
    int64_t total = 0;
    for (size_t i = 0; i < n; i++) total += (int64_t)p[i];
    return total;
}
"#;

fn build_fixture(dir: &std::path::Path) -> PathBuf {
    let src = dir.join("buf_fixture.c");
    fs::write(&src, FIXTURE_C).expect("write fixture");
    syla_codegen::c99::compile_c_shared_library(&src, dir, "buf_fixture")
        .expect("compile C shared library fixture")
}

fn program(lib: &std::path::Path, body: &str) -> String {
    let lib = lib.to_string_lossy().replace('\\', "/");
    format!(
        "Edition 2026.\nRequire capability Ffi.\nExtern \"C\" from \"{lib}\" fn fill_seq(mutably borrow buf: Bytes) -> Integer.\nExtern \"C\" from \"{lib}\" fn fill_negative(mutably borrow buf: Bytes) -> Integer.\nExtern \"C\" from \"{lib}\" fn fill_overflow(mutably borrow buf: Bytes) -> Integer.\nExtern \"C\" from \"{lib}\" fn fill_zero(mutably borrow buf: Bytes) -> Integer.\nExtern \"C\" from \"{lib}\" fn span_sum(borrow data: Bytes) -> Integer.\n\n{body}\n"
    )
}

#[test]
fn mutable_bytes_buffer_updates_caller_length() {
    if !compiler_available() { return; }
    let dir = temp_dir("syla_ffi_mutbuf");
    let lib = build_fixture(&dir);
    let prog = dir.join("mutbuf.syla");
    fs::write(&prog, program(&lib, "Let mutable buf be bytes::from_list([0, 0, 0, 0, 0]).unwrap().\nLet n be fill_seq(Mutably borrow buf).\nYield n.\nYield buf.len().\nYield span_sum(Borrow buf).")).expect("write");
    let exe = dir.join(if cfg!(windows) { "mutbuf_nat.exe" } else { "mutbuf_nat" });
    let build = Command::new(syla_bin()).args(["build", prog.to_str().unwrap(), "--target", "native", "-o", exe.to_str().unwrap()]).output().expect("build");
    assert!(build.status.success(), "build failed:\n{}", String::from_utf8_lossy(&build.stderr));
    let run = Command::new(&exe).output().expect("run");
    assert!(run.status.success(), "run failed:\n{}\nstdout:{}", String::from_utf8_lossy(&run.stderr), String::from_utf8_lossy(&run.stdout));
    assert_eq!(lines(&run.stdout), vec!["4", "4", "10"]);
}

#[test]
fn zero_capacity_buffer() {
    if !compiler_available() { return; }
    let dir = temp_dir("syla_ffi_mutbuf_zero");
    let lib = build_fixture(&dir);
    let prog = dir.join("zero.syla");
    fs::write(&prog, program(&lib, "Let mutable buf be bytes::from_list([]).unwrap().\nLet n be fill_zero(Mutably borrow buf).\nYield n.\nYield buf.len().")).expect("write");
    let exe = dir.join(if cfg!(windows) { "zero_nat.exe" } else { "zero_nat" });
    let build = Command::new(syla_bin()).args(["build", prog.to_str().unwrap(), "--target", "native", "-o", exe.to_str().unwrap()]).output().expect("build");
    assert!(build.status.success(), "build failed:\n{}", String::from_utf8_lossy(&build.stderr));
    let run = Command::new(&exe).output().expect("run");
    assert!(run.status.success(), "run failed:\n{}\nstdout:{}", String::from_utf8_lossy(&run.stderr), String::from_utf8_lossy(&run.stdout));
    assert_eq!(lines(&run.stdout), vec!["0", "0"]);
}

#[test]
fn negative_returned_length_traps() {
    if !compiler_available() { return; }
    let dir = temp_dir("syla_ffi_mutbuf_neg");
    let lib = build_fixture(&dir);
    let prog = dir.join("neg.syla");
    fs::write(&prog, program(&lib, "Let mutable buf be bytes::from_list([0, 0, 0, 0, 0]).unwrap().\nLet n be fill_negative(Mutably borrow buf).\nYield n.")).expect("write");
    let exe = dir.join(if cfg!(windows) { "neg_nat.exe" } else { "neg_nat" });
    let build = Command::new(syla_bin()).args(["build", prog.to_str().unwrap(), "--target", "native", "-o", exe.to_str().unwrap()]).output().expect("build");
    assert!(build.status.success(), "build failed:\n{}", String::from_utf8_lossy(&build.stderr));
    let run = Command::new(&exe).output().expect("run");
    assert!(!run.status.success(), "negative length must trap");
    let err = String::from_utf8_lossy(&run.stderr);
    assert!(err.contains("initialized length exceeds capacity"), "got:\n{}", err);
}

#[test]
fn overflowing_returned_length_traps() {
    if !compiler_available() { return; }
    let dir = temp_dir("syla_ffi_mutbuf_ovf");
    let lib = build_fixture(&dir);
    let prog = dir.join("ovf.syla");
    fs::write(&prog, program(&lib, "Let mutable buf be bytes::from_list([0, 0, 0, 0, 0]).unwrap().\nLet n be fill_overflow(Mutably borrow buf).\nYield n.")).expect("write");
    let exe = dir.join(if cfg!(windows) { "ovf_nat.exe" } else { "ovf_nat" });
    let build = Command::new(syla_bin()).args(["build", prog.to_str().unwrap(), "--target", "native", "-o", exe.to_str().unwrap()]).output().expect("build");
    assert!(build.status.success(), "build failed:\n{}", String::from_utf8_lossy(&build.stderr));
    let run = Command::new(&exe).output().expect("run");
    assert!(!run.status.success(), "overflow length must trap");
    let err = String::from_utf8_lossy(&run.stderr);
    assert!(err.contains("initialized length exceeds capacity"), "got:\n{}", err);
}

#[test]
fn repeated_foreign_calls_update_buffer() {
    if !compiler_available() { return; }
    let dir = temp_dir("syla_ffi_mutbuf_rep");
    let lib = build_fixture(&dir);
    let prog = dir.join("rep.syla");
    fs::write(&prog, program(&lib, "Let mutable buf be bytes::from_list([0, 0, 0, 0, 0, 0, 0, 0]).unwrap().\nLet n1 be fill_seq(Mutably borrow buf).\nYield n1.\nYield buf.len().\nLet n2 be fill_seq(Mutably borrow buf).\nYield n2.\nYield buf.len().")).expect("write");
    let exe = dir.join(if cfg!(windows) { "rep_nat.exe" } else { "rep_nat" });
    let build = Command::new(syla_bin()).args(["build", prog.to_str().unwrap(), "--target", "native", "-o", exe.to_str().unwrap()]).output().expect("build");
    assert!(build.status.success(), "build failed:\n{}", String::from_utf8_lossy(&build.stderr));
    let run = Command::new(&exe).output().expect("run");
    assert!(run.status.success(), "run failed:\n{}\nstdout:{}", String::from_utf8_lossy(&run.stderr), String::from_utf8_lossy(&run.stdout));
    assert_eq!(lines(&run.stdout), vec!["4", "4", "4", "4"]);
}

#[test]
fn capability_denial_rejects_foreign_call() {
    if !compiler_available() { return; }
    let dir = temp_dir("syla_ffi_mutbuf_cap");
    let lib = build_fixture(&dir);
    let lib = lib.to_string_lossy().replace('\\', "/");
    let prog = dir.join("cap.syla");
    fs::write(&prog, format!("Edition 2026.\nExtern \"C\" from \"{lib}\" fn fill_seq(mutably borrow buf: Bytes) -> Integer.\nLet mutable buf be bytes::from_list([0, 0, 0, 0, 0]).unwrap().\nLet n be fill_seq(Mutably borrow buf).\nYield n.\n")).expect("write");
    let check = Command::new(syla_bin()).args(["check", prog.to_str().unwrap()]).output().expect("check");
    assert!(!check.status.success(), "missing capability must be rejected");
}

#[test]
fn vm_rejects_mutable_bytes_buffers() {
    if !compiler_available() { return; }
    let dir = temp_dir("syla_ffi_mutbuf_vm");
    let lib = build_fixture(&dir);
    let prog = dir.join("mutbuf.syla");
    fs::write(&prog, program(&lib, "Let mutable buf be bytes::from_list([0, 0, 0, 0, 0]).unwrap().\nLet n be fill_seq(Mutably borrow buf).\nYield n.\nYield buf.len().")).expect("write");
    let run = Command::new(syla_bin()).args(["run", prog.to_str().unwrap()]).output().expect("run");
    assert!(!run.status.success(), "VM must not fake a mutable Bytes buffer call");
    let err = String::from_utf8_lossy(&run.stderr);
    assert!(err.contains("borrowed `Bytes` span") && err.contains("--target native"), "VM diagnostic must name limitation, got:\n{}", err);
}