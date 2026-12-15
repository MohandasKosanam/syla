//! SYLA-006 opaque foreign handle acceptance suite.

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
#include <stdlib.h>

#if defined(_WIN32)
#define SYLA_EXPORT __declspec(dllexport)
#else
#define SYLA_EXPORT
#endif

static int live = 0;

SYLA_EXPORT int64_t handle_create(void) {
    live++;
    return (int64_t)(live * 100 + 7);
}

SYLA_EXPORT int64_t handle_live_count(void) {
    return (int64_t)live;
}

SYLA_EXPORT int64_t handle_null(void) {
    return 0;
}

SYLA_EXPORT int64_t handle_is_null(int64_t h) {
    return h == 0 ? 1 : 0;
}

SYLA_EXPORT void handle_release(int64_t h) {
    (void)h;
    if (live > 0) live--;
}
"#;

fn build_fixture(dir: &std::path::Path) -> PathBuf {
    let src = dir.join("handle_fixture.c");
    fs::write(&src, FIXTURE_C).expect("write fixture");
    syla_codegen::c99::compile_c_shared_library(&src, dir, "handle_fixture")
        .expect("compile C shared library fixture")
}

#[test]
fn handle_create_and_release_native() {
    if !compiler_available() { return; }
    let dir = temp_dir("syla_ffi_handle");
    let lib = build_fixture(&dir);
    let lib = lib.to_string_lossy().replace('\\', "/");
    let prog = dir.join("handle.syla");
    fs::write(&prog, format!(r#"Edition 2026.
Require capability Ffi.
Extern "C" from "{lib}" fn handle_create() -> Handle.
Extern "C" from "{lib}" fn handle_live_count() -> Integer.
Extern "C" from "{lib}" fn handle_release(h: Handle).

Let h be handle_create().
Yield handle_live_count().
handle_release(h).
Yield handle_live_count().
"#)).expect("write");
    let exe = dir.join(if cfg!(windows) { "handle_nat.exe" } else { "handle_nat" });
    let build = Command::new(syla_bin()).args(["build", prog.to_str().unwrap(), "--target", "native", "-o", exe.to_str().unwrap()]).output().expect("build");
    assert!(build.status.success(), "build failed:\n{}", String::from_utf8_lossy(&build.stderr));
    let run = Command::new(&exe).output().expect("run");
    assert!(run.status.success(), "run failed:\n{}\nstdout:{}", String::from_utf8_lossy(&run.stderr), String::from_utf8_lossy(&run.stdout));
    assert_eq!(lines(&run.stdout), vec!["1", "0"]);
}

#[test]
fn handle_use_after_release_rejected_by_ownership() {
    if !compiler_available() { return; }
    let dir = temp_dir("syla_ffi_handle_uar");
    let lib = build_fixture(&dir);
    let lib = lib.to_string_lossy().replace('\\', "/");
    let prog = dir.join("uar.syla");
    fs::write(&prog, format!(r#"Edition 2026.
Require capability Ffi.
Extern "C" from "{lib}" fn handle_create() -> Handle.
Extern "C" from "{lib}" fn handle_release(h: Handle).
Extern "C" from "{lib}" fn handle_live_count() -> Integer.

Let h be handle_create().
handle_release(h).
Yield handle_live_count().
Yield h.
"#)).expect("write");
    let check = Command::new(syla_bin()).args(["check", prog.to_str().unwrap()]).output().expect("check");
    assert!(!check.status.success(), "use-after-release must be rejected");
}

#[test]
fn handle_double_release_rejected_by_ownership() {
    if !compiler_available() { return; }
    let dir = temp_dir("syla_ffi_handle_dr");
    let lib = build_fixture(&dir);
    let lib = lib.to_string_lossy().replace('\\', "/");
    let prog = dir.join("dr.syla");
    fs::write(&prog, format!(r#"Edition 2026.
Require capability Ffi.
Extern "C" from "{lib}" fn handle_create() -> Handle.
Extern "C" from "{lib}" fn handle_release(h: Handle).

Let h be handle_create().
handle_release(h).
handle_release(h).
"#)).expect("write");
    let check = Command::new(syla_bin()).args(["check", prog.to_str().unwrap()]).output().expect("check");
    assert!(!check.status.success(), "double release must be rejected");
}

#[test]
fn handle_works_in_vm() {
    if !compiler_available() { return; }
    let dir = temp_dir("syla_ffi_handle_vm");
    let lib = build_fixture(&dir);
    let lib = lib.to_string_lossy().replace('\\', "/");
    let prog = dir.join("handle_vm.syla");
    fs::write(&prog, format!(r#"Edition 2026.
Require capability Ffi.
Extern "C" from "{lib}" fn handle_create() -> Handle.
Extern "C" from "{lib}" fn handle_live_count() -> Integer.
Extern "C" from "{lib}" fn handle_release(h: Handle).

Let h be handle_create().
Yield handle_live_count().
handle_release(h).
Yield handle_live_count().
"#)).expect("write");
    let run = Command::new(syla_bin()).args(["run", prog.to_str().unwrap()]).output().expect("run");
    assert!(run.status.success(), "vm run failed:\n{}\nstdout:{}", String::from_utf8_lossy(&run.stderr), String::from_utf8_lossy(&run.stdout));
    assert_eq!(lines(&run.stdout), vec!["1", "0"]);
}

fn write_program(dir: &std::path::Path, name: &str, lib: &std::path::Path, body: &str) -> PathBuf {
    let lib = lib.to_string_lossy().replace('\\', "/");
    let prog = dir.join(name);
    fs::write(&prog, format!("Edition 2026.\nRequire capability Ffi.\nExtern \"C\" from \"{lib}\" fn handle_create() -> Handle.\nExtern \"C\" from \"{lib}\" fn handle_live_count() -> Integer.\nExtern \"C\" from \"{lib}\" fn handle_null() -> Handle.\nExtern \"C\" from \"{lib}\" fn handle_is_null(h: Handle) -> Integer.\nExtern \"C\" from \"{lib}\" fn handle_release(h: Handle).\n\n{body}\n")).expect("write");
    prog
}

#[test]
fn handle_clone_is_rejected() {
    if !compiler_available() { return; }
    let dir = temp_dir("syla_ffi_handle_clone");
    let lib = build_fixture(&dir);
    let prog = write_program(&dir, "clone.syla", &lib, "Let h be handle_create().\nLet h2 be Clone h.\nhandle_release(h).\nhandle_release(h2).");
    let check = Command::new(syla_bin()).args(["check", prog.to_str().unwrap()]).output().expect("check");
    assert!(!check.status.success(), "cloning a handle must be rejected");
    let err = String::from_utf8_lossy(&check.stderr);
    assert!(err.contains("E0232") || err.contains("Cannot duplicate a foreign handle"), "got:\n{}", err);
}

#[test]
fn handle_container_clone_is_rejected() {
    if !compiler_available() { return; }
    let dir = temp_dir("syla_ffi_handle_cont");
    let lib = build_fixture(&dir);
    let prog = write_program(&dir, "cont.syla", &lib, "Let h be handle_create().\nLet hs be [h].\nLet hs2 be Clone hs.\nYield hs2.len().");
    let check = Command::new(syla_bin()).args(["check", prog.to_str().unwrap()]).output().expect("check");
    assert!(!check.status.success(), "cloning a container holding a handle must be rejected");
}

#[test]
fn handle_spawn_capture_is_rejected() {
    if !compiler_available() { return; }
    let dir = temp_dir("syla_ffi_handle_spawn");
    let lib = build_fixture(&dir);
    let prog = write_program(&dir, "spawn.syla", &lib, "Let h be handle_create().\nLet t be spawn { handle_release(h). return 0. }.\nYield await t.");
    let check = Command::new(syla_bin()).args(["check", prog.to_str().unwrap()]).output().expect("check");
    assert!(!check.status.success(), "moving a handle into spawn must be rejected");
    let err = String::from_utf8_lossy(&check.stderr);
    assert!(err.contains("E0307") || err.contains("foreign handle"), "got:\n{}", err);
}

#[test]
fn integer_cannot_be_cast_to_handle() {
    if !compiler_available() { return; }
    let dir = temp_dir("syla_ffi_handle_cast");
    let lib = build_fixture(&dir);
    let prog = write_program(&dir, "cast.syla", &lib, "Let x be 7.\nLet h be x as Handle.\nYield 1.");
    let check = Command::new(syla_bin()).args(["check", prog.to_str().unwrap()]).output().expect("check");
    assert!(!check.status.success(), "casting an Integer to a Handle must be rejected");
}

#[test]
fn null_handle_is_a_distinct_value_not_an_integer() {
    if !compiler_available() { return; }
    let dir = temp_dir("syla_ffi_handle_null");
    let lib = build_fixture(&dir);
    let prog = write_program(&dir, "null.syla", &lib, "Let h be handle_null().\nYield handle_is_null(h).");
    let exe = dir.join(if cfg!(windows) { "null_nat.exe" } else { "null_nat" });
    let build = Command::new(syla_bin()).args(["build", prog.to_str().unwrap(), "--target", "native", "-o", exe.to_str().unwrap()]).output().expect("build");
    assert!(build.status.success(), "build failed:\n{}", String::from_utf8_lossy(&build.stderr));
    let run = Command::new(&exe).output().expect("run");
    assert!(run.status.success(), "run failed:\n{}", String::from_utf8_lossy(&run.stderr));
    assert_eq!(lines(&run.stdout), vec!["1"]);
}

#[test]
fn two_handles_have_independent_ownership() {
    if !compiler_available() { return; }
    let dir = temp_dir("syla_ffi_handle_two");
    let lib = build_fixture(&dir);
    let prog = write_program(&dir, "two.syla", &lib, "Let a be handle_create().\nLet b be handle_create().\nYield handle_live_count().\nhandle_release(a).\nYield handle_live_count().\nhandle_release(b).\nYield handle_live_count().");
    let exe = dir.join(if cfg!(windows) { "two_nat.exe" } else { "two_nat" });
    let build = Command::new(syla_bin()).args(["build", prog.to_str().unwrap(), "--target", "native", "-o", exe.to_str().unwrap()]).output().expect("build");
    assert!(build.status.success(), "build failed:\n{}", String::from_utf8_lossy(&build.stderr));
    let run = Command::new(&exe).output().expect("run");
    assert!(run.status.success(), "run failed:\n{}", String::from_utf8_lossy(&run.stderr));
    assert_eq!(lines(&run.stdout), vec!["2", "1", "0"]);
}