//! End-to-end integration tests for Stage 4A:
//! - Live zero-dependency C ABI dynamic FFI (`syla run` + `syla build --target native` + E0401 denial)
//! - Capability-gated Python stdio JSON bridge (`py::eval_json`, `py::call` + E0401 denial)
//! - Local package `[dependencies]`, deterministic SHA-256 `syla.lock`, `syla pkg lock`, `syla pkg audit`,
//!   and transitive capability violation enforcement.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

fn unique_temp_dir(prefix: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!("{}_{}_{}", prefix, std::process::id(), nanos));
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

fn syla_bin() -> &'static str {
    env!("CARGO_BIN_EXE_syla")
}

fn shared_lib_filename(stem: &str) -> String {
    if cfg!(windows) {
        format!("{}.dll", stem)
    } else if cfg!(target_os = "macos") {
        format!("lib{}.dylib", stem)
    } else {
        format!("lib{}.so", stem)
    }
}

fn compile_test_cdylib(dir: &Path, stem: &str) -> PathBuf {
    let rs_path = dir.join(format!("{}.rs", stem));
    let out_lib = dir.join(shared_lib_filename(stem));
    let c_src = r#"
use std::ffi::CStr;
use std::os::raw::c_char;

#[unsafe(no_mangle)]
pub extern "C" fn add_i64(a: i64, b: i64) -> i64 {
    a + b
}

#[unsafe(no_mangle)]
pub extern "C" fn mul_f64(a: f64, b: f64) -> f64 {
    a * b
}

#[unsafe(no_mangle)]
pub extern "C" fn negate_bool(v: bool) -> bool {
    !v
}

#[unsafe(no_mangle)]
pub extern "C" fn greet_len(name: *const c_char) -> i64 {
    if name.is_null() {
        return 0;
    }
    let s = unsafe { CStr::from_ptr(name) };
    s.to_bytes().len() as i64
}

#[unsafe(no_mangle)]
pub extern "C" fn c_banner() -> *const c_char {
    b"ffi_ok\0".as_ptr() as *const c_char
}
"#;
    fs::write(&rs_path, c_src).expect("write test cdylib rust source");
    let status = Command::new("rustc")
        .args(["--edition", "2024", "--crate-type", "cdylib"])
        .arg(&rs_path)
        .arg("-o")
        .arg(&out_lib)
        .status()
        .expect("invoke rustc for test cdylib");
    assert!(status.success(), "rustc failed building cdylib `{}`", out_lib.display());
    assert!(out_lib.is_file(), "expected cdylib `{}`", out_lib.display());
    out_lib
}

fn run_syla(args: &[&str], cwd: Option<&Path>) -> std::process::Output {
    let mut cmd = Command::new(syla_bin());
    if let Some(dir) = cwd {
        cmd.current_dir(dir);
    }
    cmd.args(args).output().expect("execute syla binary")
}

#[test]
fn c_abi_dynamic_ffi_works_across_vm_and_native_and_enforces_capability() {
    let dir = unique_temp_dir("syla_ffi_cdylib");
    let lib_path = compile_test_cdylib(&dir, "syla_native_testlib");
    let lib_escaped = lib_path.to_string_lossy().replace('\\', "/");

    let prog_src = format!(
        r#"Edition 2026.
Require capability Ffi.

Extern "C" from "{lib}" fn add_i64(a: Integer, b: Integer) -> Integer.
Use foreign C function mul_f64 from "{lib}" given x as Float, y as Float returning Float.
Extern "C" from "{lib}" fn negate_bool(v: Boolean) -> Boolean.
Use foreign C function greet_len from "{lib}" given s as Text returning Integer.
Extern "C" from "{lib}" fn c_banner() -> Text.

Yield add_i64(19, 23).
Yield mul_f64(2.5, 4.0).
Yield negate_bool(false).
Yield greet_len("syla-ffi").
Yield c_banner().
"#,
        lib = lib_escaped
    );

    let syl_path = dir.join("ffi_main.syla");
    fs::write(&syl_path, &prog_src).expect("write ffi_main.syla");

    // 1. Run via SYLA VM
    let vm_out = run_syla(&["run", &syl_path.to_string_lossy()], Some(&dir));
    assert!(
        vm_out.status.success(),
        "VM `syla run` failed: stderr={}",
        String::from_utf8_lossy(&vm_out.stderr)
    );
    let expected = "42\n10.0\ntrue\n8\nffi_ok";
    let vm_stdout = String::from_utf8_lossy(&vm_out.stdout)
        .replace("\r\n", "\n")
        .trim()
        .to_string();
    assert_eq!(vm_stdout, expected);

    // 2. Build & run native executable
    let native_exe = dir.join(if cfg!(windows) {
        "ffi_app.exe"
    } else {
        "ffi_app"
    });
    let build_out = run_syla(
        &[
            "build",
            &syl_path.to_string_lossy(),
            "--target",
            "native",
            "-o",
            &native_exe.to_string_lossy(),
        ],
        Some(&dir),
    );
    assert!(
        build_out.status.success(),
        "Native `syla build` failed: stderr={}",
        String::from_utf8_lossy(&build_out.stderr)
    );
    let nat_out = Command::new(&native_exe).output().expect("run native ffi exe");
    assert!(nat_out.status.success());
    let nat_stdout = String::from_utf8_lossy(&nat_out.stdout)
        .replace("\r\n", "\n")
        .trim()
        .to_string();
    assert_eq!(nat_stdout, expected);

    // 3. Verify compile-time E0401 denial without `Require capability Ffi.`
    let denied_src = format!(
        r#"Edition 2026.
Extern "C" from "{lib}" fn add_i64(a: Integer, b: Integer) -> Integer.
Yield add_i64(1, 2).
"#,
        lib = lib_escaped
    );
    let denied_path = dir.join("ffi_denied.syla");
    fs::write(&denied_path, denied_src).expect("write ffi_denied.syla");
    let chk = run_syla(&["check", &denied_path.to_string_lossy()], Some(&dir));
    assert!(!chk.status.success(), "Expected compile failure without Ffi capability");
    let combined = format!(
        "{}{}",
        String::from_utf8_lossy(&chk.stdout),
        String::from_utf8_lossy(&chk.stderr)
    );
    assert!(
        combined.contains("E0401") && combined.contains("Ffi"),
        "Expected E0401 citing Ffi capability, got:\n{}",
        combined
    );
}

#[test]
fn python_bridge_enforces_python_host_capability_and_executes_when_available() {
    let dir = unique_temp_dir("syla_py_bridge");

    // 1. Compile-time check MUST reject py::call / py::eval_json when `PythonHost` is omitted,
    // EVEN if `Process` is granted (`Process` does not imply arbitrary Python host execution).
    let no_cap_path = dir.join("py_no_cap.syla");
    fs::write(
        &no_cap_path,
        r#"Edition 2026.
Use module std::py.
Let res be py::call("math", "sqrt", "[16]").
Yield res.
"#,
    )
    .expect("write py_no_cap.syla");
    let chk = run_syla(&["check", &no_cap_path.to_string_lossy()], Some(&dir));
    assert!(!chk.status.success(), "Expected E0401 without PythonHost capability");
    let err_txt = format!(
        "{}{}",
        String::from_utf8_lossy(&chk.stdout),
        String::from_utf8_lossy(&chk.stderr)
    );
    assert!(
        err_txt.contains("E0401") && err_txt.contains("PythonHost"),
        "Expected E0401 mentioning PythonHost, got:\n{}",
        err_txt
    );

    let proc_only_path = dir.join("py_proc_only.syla");
    fs::write(
        &proc_only_path,
        r#"Edition 2026.
Require capability Process.
Use module std::py.
Let res be py::eval_json("1 + 1", "").
Yield res.
"#,
    )
    .expect("write py_proc_only.syla");
    let chk_proc = run_syla(&["check", &proc_only_path.to_string_lossy()], Some(&dir));
    assert!(!chk_proc.status.success(), "Process alone must NOT authorize py::eval_json");
    let proc_err = format!(
        "{}{}",
        String::from_utf8_lossy(&chk_proc.stdout),
        String::from_utf8_lossy(&chk_proc.stderr)
    );
    assert!(
        proc_err.contains("E0401") && proc_err.contains("PythonHost"),
        "Expected E0401 mentioning PythonHost for Process-only program, got:\n{}",
        proc_err
    );

    // Conversely, `PythonHost` alone must NOT authorize `sys::exec` (`Process`).
    let py_only_exec = dir.join("exec_needs_proc.syla");
    fs::write(
        &py_only_exec,
        r#"Edition 2026.
Require capability PythonHost.
Use module std::sys.
Let res be sys::exec("echo", ["hi"]).
Yield res.
"#,
    )
    .expect("write exec_needs_proc.syla");
    let chk_exec = run_syla(&["check", &py_only_exec.to_string_lossy()], Some(&dir));
    assert!(!chk_exec.status.success(), "PythonHost alone must NOT authorize sys::exec");
    let exec_err = format!(
        "{}{}",
        String::from_utf8_lossy(&chk_exec.stdout),
        String::from_utf8_lossy(&chk_exec.stderr)
    );
    assert!(
        exec_err.contains("E0401") && exec_err.contains("Process"),
        "Expected E0401 mentioning Process for PythonHost-only sys::exec, got:\n{}",
        exec_err
    );

    // 2. Runtime capability denial (`--deny-capability=PythonHost`) MUST halt execution with E0403
    // BEFORE invoking Python (checked even if Python is absent or present).
    let py_ok_src = r#"Edition 2026.
Require capability PythonHost.
Use module std::py.

Let a be py::call("math", "sqrt", "[16]").
Match a:
    case Ok(v) => Yield v.
    case Err(e) => Yield "ERR:" + e.
End.

Let b be py::eval_json("data['x'] * 2 + 1", "{\"x\": 20}").
Match b:
    case Ok(v) => Yield v.
    case Err(e) => Yield "ERR:" + e.
End.
"#;
    let ok_path = dir.join("py_ok.syla");
    fs::write(&ok_path, py_ok_src).expect("write py_ok.syla");

    let denied_run = run_syla(
        &["run", &ok_path.to_string_lossy(), "--deny-capability", "PythonHost"],
        Some(&dir),
    );
    assert!(
        !denied_run.status.success(),
        "Expected runtime denial with --deny-capability PythonHost"
    );
    let deny_txt = format!(
        "{}{}",
        String::from_utf8_lossy(&denied_run.stdout),
        String::from_utf8_lossy(&denied_run.stderr)
    );
    assert!(
        deny_txt.contains("E0403") || deny_txt.contains("PythonHost"),
        "Expected E0403/PythonHost denial, got:\n{}",
        deny_txt
    );

    // Check if a working python3/python interpreter exists on PATH.
    let Some(py_exe) = syla_stdlib::find_python_executable() else {
        eprintln!("SKIPPED live Python bridge execution: python3/python not found on PATH");
        return;
    };
    let probe = Command::new(&py_exe).args(["-c", "print('ok')"]).output();
    let Ok(probe_out) = probe else {
        return;
    };
    if !probe_out.status.success() {
        eprintln!("SKIPPED live Python bridge execution: python stub non-functional");
        return;
    }

    // Verify VM execution
    let vm_out = run_syla(&["run", &ok_path.to_string_lossy()], Some(&dir));
    assert!(
        vm_out.status.success(),
        "VM python bridge failed: {}",
        String::from_utf8_lossy(&vm_out.stderr)
    );
    let vm_lines: Vec<String> = String::from_utf8_lossy(&vm_out.stdout)
        .lines()
        .map(|l| l.trim().to_string())
        .collect();
    assert_eq!(vm_lines, vec!["4.0", "41"]);

    // Verify Native execution
    let py_exe_out = dir.join(if cfg!(windows) { "py_app.exe" } else { "py_app" });
    let bld = run_syla(
        &[
            "build",
            &ok_path.to_string_lossy(),
            "--target",
            "native",
            "-o",
            &py_exe_out.to_string_lossy(),
        ],
        Some(&dir),
    );
    assert!(
        bld.status.success(),
        "Native build failed: {}",
        String::from_utf8_lossy(&bld.stderr)
    );
    let nat = Command::new(&py_exe_out).output().expect("run native py app");
    assert!(nat.status.success());
    let nat_lines: Vec<String> = String::from_utf8_lossy(&nat.stdout)
        .lines()
        .map(|l| l.trim().to_string())
        .collect();
    assert_eq!(nat_lines, vec!["4.0", "41"]);
}

#[test]
fn local_dependencies_lockfile_and_transitive_capability_audit() {
    let base = unique_temp_dir("syla_pkg_lock_audit");
    let dep_dir = base.join("net_helper");
    let app_dir = base.join("root_app");
    fs::create_dir_all(dep_dir.join("src")).unwrap();
    fs::create_dir_all(app_dir.join("src")).unwrap();

    fs::write(
        dep_dir.join("syla.toml"),
        r#"[package]
name = "net_helper"
version = "0.2.0"
edition = "2026"
entry = "src/lib.syla"

[capabilities]
allow = ["Network"]
"#,
    )
    .unwrap();
    fs::write(
        dep_dir.join("src").join("lib.syla"),
        r#"Require capability Network.
Use module std::net.

Define function dep_double(n: Integer) returning Integer:
    Return n * 2.
End.

Define function fetch_flag(url: String) returning String:
    Let r be net::http_get(url).
    Return "checked".
End.
"#,
    )
    .unwrap();

    // 1. Root app grants Network -> lock & audit & run must succeed.
    fs::write(
        app_dir.join("syla.toml"),
        r#"[package]
name = "root_app"
version = "0.1.0"
edition = "2026"
entry = "src/main.syla"

[capabilities]
allow = ["Network"]

[dependencies]
net_helper = { path = "../net_helper", version = "^0.2.0" }
"#,
    )
    .unwrap();
    fs::write(
        app_dir.join("src").join("main.syla"),
        r#"Edition 2026.
Require capability Network.
Use module net_helper.

Yield dep_double(21).
"#,
    )
    .unwrap();

    let lock1 = run_syla(&["pkg", "lock", &app_dir.to_string_lossy()], Some(&app_dir));
    assert!(
        lock1.status.success(),
        "`syla pkg lock` failed: {}",
        String::from_utf8_lossy(&lock1.stderr)
    );
    let lock_file = app_dir.join("syla.lock");
    assert!(lock_file.is_file());
    let lock_txt1 = fs::read_to_string(&lock_file).unwrap();
    assert!(lock_txt1.contains("name = \"net_helper\""));
    assert!(lock_txt1.contains("sha256 = \""));
    assert!(lock_txt1.contains("\"Network\""));

    // Determinism check: running lock a second time yields identical syla.lock.
    let lock2 = run_syla(&["pkg", "lock", &app_dir.to_string_lossy()], Some(&app_dir));
    assert!(lock2.status.success());
    let lock_txt2 = fs::read_to_string(&lock_file).unwrap();
    assert_eq!(lock_txt1, lock_txt2, "syla.lock must be deterministic");

    let audit_ok = run_syla(&["pkg", "audit", &app_dir.to_string_lossy()], Some(&app_dir));
    assert!(
        audit_ok.status.success(),
        "`syla pkg audit` unexpectedly failed: {}",
        String::from_utf8_lossy(&audit_ok.stderr)
    );

    let run_ok = run_syla(&["run"], Some(&app_dir));
    assert!(
        run_ok.status.success(),
        "`syla run` with local dependency failed: {}",
        String::from_utf8_lossy(&run_ok.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&run_ok.stdout).trim(), "42");

    // 2. Root app revokes Network -> transitive audit and `syla check` MUST fail naming package & capability.
    fs::write(
        app_dir.join("syla.toml"),
        r#"[package]
name = "root_app"
version = "0.1.0"
edition = "2026"
entry = "src/main.syla"

[capabilities]
allow = ["FileRead"]

[dependencies]
net_helper = { path = "../net_helper", version = "^0.2.0" }
"#,
    )
    .unwrap();
    fs::write(
        app_dir.join("src").join("main.syla"),
        r#"Edition 2026.
Use module net_helper.

Yield dep_double(10).
"#,
    )
    .unwrap();

    let audit_fail = run_syla(&["pkg", "audit", &app_dir.to_string_lossy()], Some(&app_dir));
    assert!(!audit_fail.status.success(), "Expected transitive capability audit failure");
    let audit_err = format!(
        "{}{}",
        String::from_utf8_lossy(&audit_fail.stdout),
        String::from_utf8_lossy(&audit_fail.stderr)
    );
    assert!(
        audit_err.contains("net_helper") && audit_err.contains("Network"),
        "Audit failure must name offending package `net_helper` and capability `Network`, got:\n{}",
        audit_err
    );

    let check_fail = run_syla(&["check"], Some(&app_dir));
    assert!(!check_fail.status.success(), "Expected `syla check` to reject disallowed transitive dependency capability");
    let check_err = format!(
        "{}{}",
        String::from_utf8_lossy(&check_fail.stdout),
        String::from_utf8_lossy(&check_fail.stderr)
    );
    assert!(
        check_err.contains("net_helper") && check_err.contains("Network"),
        "Compile diagnostic must name offending package `net_helper` and capability `Network`, got:\n{}",
        check_err
    );
}
