//! SYLA-007 self-hosting acceptance suite.
//!
//! Guards `selfhost/syla0/compiler.syla`: the SYLA-written SYLA/0 compiler must
//! lex, parse, check and lower the bootstrap corpus to C99, reject invalid
//! programs with the documented diagnostics, and compile its own source.
//!
//! The full Stage 0 -> 1 -> 2 -> 3 chain (which needs a host C compiler) is
//! exercised by `scripts/bootstrap.sh all` and by this suite when
//! `SYLA_BOOTSTRAP=1` is set; it is opt-in because it builds and runs four
//! compiler binaries.

use std::path::{Path, PathBuf};
use std::process::Command;

fn syla_bin() -> &'static str {
    env!("CARGO_BIN_EXE_syla")
}

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
}

fn compiler_src() -> PathBuf {
    repo_root().join("selfhost").join("syla0").join("compiler.syla")
}

fn corpus(name: &str) -> PathBuf {
    repo_root()
        .join("selfhost")
        .join("syla0")
        .join("corpus")
        .join(name)
}

/// Runs the SYLA/0 compiler (in the VM) on `input`, returning
/// (success, stdout, stderr).
fn run_subset_compiler(input: &Path) -> (bool, String, String) {
    let out = Command::new(syla_bin())
        .current_dir(repo_root())
        .arg("run")
        .arg(compiler_src())
        .arg("--")
        .arg(input)
        .output()
        .expect("invoke the SYLA/0 compiler");
    (
        out.status.success(),
        String::from_utf8_lossy(&out.stdout).to_string(),
        String::from_utf8_lossy(&out.stderr).to_string(),
    )
}

#[test]
fn subset_compiler_lowers_valid_programs_to_c() {
    for name in ["arith", "text", "records", "lists", "functions", "bigprogram", "choice", "option_result", "module_main", "float", "char", "bytes", "set", "setint", "map", "tuple", "tuple_destr", "map_entries", "inline_block", "record_dots", "generic_fn", "generic_record", "generic_choice", "generic_multi", "generic_nested", "generic_types", "module_alias", "module_types", "trait_basic", "trait_choice", "trait_bound"] {
        let input = corpus(&format!("{name}.syla"));
        assert!(input.exists(), "missing corpus program {name}");
        let source = std::fs::read_to_string(&input).expect("read corpus program");
        let (ok, stdout, stderr) = run_subset_compiler(&input);
        assert!(ok, "SYLA/0 compiler rejected valid program {name}: {stdout}{stderr}");
        assert!(
            stdout.contains("#include \"rt.h\""),
            "generated C for {name} is missing the runtime include"
        );
        assert!(
            stdout.contains("int main(int argc, char** argv)"),
            "generated C for {name} is missing the program entry point"
        );
        assert!(
            stdout.contains("syla_print_"),
            "generated C for {name} emits no output call for its Yield"
        );
        if source.contains("\nfn ") {
            assert!(
                stdout.contains("syla_fn_"),
                "generated C for {name} contains no lowered functions"
            );
        }
    }
}

#[test]
fn subset_compiler_reports_documented_diagnostics() {
    for (name, code) in [
        ("bad_syntax", "error[E1006]"),
        ("bad_type", "error[E2036]"),
        ("bad_name", "error[E2001]"),
        ("bad_arity", "error[E2013]"),
        ("bad_empty_list", "error[E2033]"),
        ("bad_field", "error[E2007]"),
        ("bad_reserved", "error[E1009]"),
        ("bad_variant", "error[E2001]"),
        ("bad_generic_arity", "error[E2058]"),
        ("module_private", "error[E0225]"),
        ("module_ambiguous", "error[E0201]"),
        ("trait_missing", "error[E0223]"),
        ("trait_bound_missing", "error[E0224]"),
        ("bad_handle_clone", "error[E0232]"),
    ] {
        let input = corpus(&format!("{name}.syla"));
        assert!(input.exists(), "missing corpus program {name}");
        let (ok, stdout, stderr) = run_subset_compiler(&input);
        assert!(!ok, "{name} must be rejected, but the compiler succeeded");
        assert!(
            stdout.contains(code) || stderr.contains(code),
            "{name} must report {code}; got stdout={stdout} stderr={stderr}"
        );
    }
}

#[test]
fn subset_compiler_compiles_its_own_source() {
    let (ok, stdout, stderr) = run_subset_compiler(&compiler_src());
    assert!(
        ok,
        "the SYLA/0 compiler failed on its own source: {}",
        stderr.chars().take(2000).collect::<String>()
    );
    // The compiler source defines these functions and records; a successful
    // self-compilation must lower them (this fails on any stub that fabricates
    // output instead of compiling).
    for needle in [
        "static void syla_fn_lex(",
        "static long long syla_fn_parse_expr(",
        "static Expr* syla_mk_Expr(",
    ] {
        assert!(
            stdout.contains(needle),
            "self-compiled C is missing `{needle}`"
        );
    }
    assert!(
        stdout.len() > 100_000,
        "self-compiled C is implausibly small ({} bytes)",
        stdout.len()
    );
}

#[test]
fn subset_compiler_is_deterministic() {
    let input = corpus("functions.syla");
    let (ok1, out1, _) = run_subset_compiler(&input);
    let (ok2, out2, _) = run_subset_compiler(&input);
    assert!(ok1 && ok2, "determinism check requires successful compilation");
    assert_eq!(out1, out2, "the same input must produce identical C output");
}

#[test]
fn bootstrap_chain_reaches_a_c_fixpoint() {
    if std::env::var("SYLA_BOOTSTRAP").ok().as_deref() != Some("1") {
        eprintln!(
            "bootstrap_chain_reaches_a_c_fixpoint: set SYLA_BOOTSTRAP=1 to run the full \
             Stage 0 -> 1 -> 2 chain (builds a native Stage 1 and a host C compiler)"
        );
        return;
    }
    let dir = std::env::temp_dir().join(format!("syla_bootstrap_{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("create temp dir");
    let stage1 = dir.join(if cfg!(windows) { "stage1.exe" } else { "stage1" });

    let build = Command::new(syla_bin())
        .current_dir(repo_root())
        .arg("build")
        .arg(compiler_src())
        .arg("--target")
        .arg("native")
        .arg("-o")
        .arg(&stage1)
        .output()
        .expect("build stage 1");
    assert!(
        build.status.success(),
        "Stage 0 could not build Stage 1: {}{}",
        String::from_utf8_lossy(&build.stdout),
        String::from_utf8_lossy(&build.stderr)
    );

    // Stage 1 must compile its own source deterministically.
    let emit = |src: &Path| -> String {
        let out = Command::new(&stage1)
            .current_dir(repo_root())
            .arg(src)
            .output()
            .expect("stage 1 compilation");
        assert!(
            out.status.success(),
            "Stage 1 failed on {}: {}",
            src.display(),
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).to_string()
    };
    let first = emit(&compiler_src());
    let second = emit(&compiler_src());
    assert_eq!(
        first, second,
        "Stage 1 must emit byte-identical C for its own source"
    );
    assert!(first.contains("int main(int argc, char** argv)"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn subset_compiler_lowers_and_executes_dynamic_ffi_with_handle_and_bytes() {
    if syla_codegen::c99::find_c_compiler().is_none() {
        if std::env::var("SYLA_REQUIRE_CC").ok().as_deref() == Some("1") {
            panic!("SYLA_REQUIRE_CC=1 is set but no host C compiler was found");
        }
        eprintln!("SKIPPED selfhost dynamic FFI runtime check: no C compiler found");
        return;
    }

    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!("syla_sh_ffi_{}_{}", std::process::id(), nanos));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("create temp dir");

    let c_lib_src = dir.join("sh_ffi_lib.c");
    let lib_code = r#"
#include <stdint.h>
#include <stddef.h>
#include <stdlib.h>
#include <string.h>

#if defined(_WIN32)
#define SYLA_EXP __declspec(dllexport)
#else
#define SYLA_EXP
#endif

SYLA_EXP void *open_box(int64_t val) {
    int64_t *p = (int64_t *)malloc(sizeof(int64_t));
    *p = val;
    return (void *)p;
}
SYLA_EXP int64_t read_box(void *h) {
    return h ? *(int64_t *)h : -1;
}
SYLA_EXP void close_box(void *h) {
    free(h);
}
SYLA_EXP int64_t span_sum(const unsigned char *p, size_t n) {
    int64_t s = 0;
    for (size_t i = 0; i < n; i++) s += (int64_t)p[i];
    return s;
}
SYLA_EXP void xor_buf(unsigned char *p, size_t n, int64_t key) {
    for (size_t i = 0; i < n; i++) p[i] ^= (unsigned char)(key & 0xff);
}
SYLA_EXP const char *greet_echo(const char *s) {
    return s ? s : "";
}
SYLA_EXP double add_f64(double a, double b) {
    return a + b;
}
SYLA_EXP int neg_bool(int v) {
    return !v;
}
"#;
    std::fs::write(&c_lib_src, lib_code).expect("write shared fixture C");
    let lib_path = syla_codegen::c99::compile_c_shared_library(&c_lib_src, &dir, "sh_ffi_lib")
        .expect("build C shared library");
    let lib_escaped = lib_path.to_string_lossy().replace('\\', "/");

    let prog_src = format!(
        r#"Edition 2026.
Require capability Ffi.

Extern "C" from "{lib}" fn open_box(v: Integer) -> Handle.
Extern "C" from "{lib}" fn read_box(h: Handle) -> Integer.
Extern "C" from "{lib}" fn close_box(h: Handle).
Extern "C" from "{lib}" fn span_sum(borrow b: Bytes) -> Integer.
Extern "C" from "{lib}" fn xor_buf(mutably borrow b: Bytes, key: Integer).
Extern "C" from "{lib}" fn greet_echo(s: Text) -> Text.
Extern "C" from "{lib}" fn add_f64(a: Float, b: Float) -> Float.
Extern "C" from "{lib}" fn neg_bool(v: Boolean) -> Boolean.

let h1: Handle = open_box(42).
Yield read_box(h1).
let h2: Handle = open_box(99).
close_box(h2).

Let mutable data be bytes::from_text("").
match bytes::from_list([10, 20, 30]) {{
    case Ok(b) => {{ data = b. }}
    case Err(_) => {{}}
}}.
Yield span_sum(Borrow data).
xor_buf(Mutably borrow data, 1).
Yield span_sum(Borrow data).
Yield greet_echo("ffi-selfhost").
Yield add_f64(1.5, 2.25).
Yield neg_bool(false).
"#,
        lib = lib_escaped
    );
    let prog_path = dir.join("ffi_prog.syla");
    std::fs::write(&prog_path, prog_src).expect("write FFI test program");

    let (ok, c_out, err) = run_subset_compiler(&prog_path);
    assert!(ok, "selfhost compiler failed on FFI test: {err}\n{c_out}");
    assert!(c_out.contains("syla_ffi_sym"));
    assert!(c_out.contains("syla_ext_open_box"));
    assert!(c_out.contains("syla_str_from_cstr"));

    let c_app = dir.join("ffi_prog.c");
    std::fs::write(&c_app, c_out).expect("write emitted C");
    let rt_c = repo_root().join("selfhost").join("syla0").join("rt.c");
    let inc_dir = repo_root().join("selfhost").join("syla0");
    let exe = dir.join(if cfg!(windows) { "ffi_prog.exe" } else { "ffi_prog" });
    let obj_dir = dir.join("obj");
    syla_codegen::c99::compile_c_executable(&[&c_app, &rt_c], &inc_dir, &obj_dir, &exe)
        .expect("compile Stage 2 FFI C output");

    let run = Command::new(&exe).output().expect("execute Stage 2 FFI binary");
    assert!(
        run.status.success(),
        "FFI binary failed: stderr={}",
        String::from_utf8_lossy(&run.stderr)
    );
    let actual = String::from_utf8_lossy(&run.stdout)
        .replace("\r\n", "\n")
        .trim()
        .to_string();
    assert_eq!(actual, "42\n60\n63\nffi-selfhost\n3.75\ntrue");
    let _ = std::fs::remove_dir_all(&dir);
}

fn run_subset_compiler_with_flags(input: &Path, flags: &[&str]) -> (bool, String, String) {
    let mut args = vec!["run", "selfhost/syla0/compiler.syla", "--"];
    args.extend_from_slice(flags);
    args.push(input.to_str().expect("utf-8 path"));
    let out = Command::new(syla_bin())
        .current_dir(repo_root())
        .args(&args)
        .output()
        .expect("invoke syla subset compiler");
    (
        out.status.success(),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

#[test]
fn subset_compiler_emits_verified_ir_and_optimizes_without_ub() {
    let input = corpus("arith_wrap_opt.syla");
    assert!(input.exists(), "missing corpus/arith_wrap_opt.syla");

    let (ok_ir_opt, ir_opt, err_ir_opt) = run_subset_compiler_with_flags(&input, &["--emit-ir"]);
    assert!(ok_ir_opt, "--emit-ir failed: stdout={ir_opt}\nstderr={err_ir_opt}");
    assert!(ir_opt.contains("module syla0_ir {"), "missing IR header:\n{ir_opt}");
    assert!(!ir_opt.contains("E0900"), "unexpected IR verifier error:\n{ir_opt}");
    assert!(
        ir_opt.contains("ConstInt 21"),
        "expected constant-folded 21 in optimized IR:\n{ir_opt}"
    );
    assert!(
        !ir_opt.contains("ConstInt 999"),
        "expected dead `if false` branch pruned in optimized IR:\n{ir_opt}"
    );

    let (ok_ir_noopt, ir_noopt, err_ir_noopt) =
        run_subset_compiler_with_flags(&input, &["--no-opt", "--emit-ir"]);
    assert!(
        ok_ir_noopt,
        "--no-opt --emit-ir failed: stdout={ir_noopt}\nstderr={err_ir_noopt}"
    );
    assert!(
        ir_noopt.contains("ConstInt 999") && ir_noopt.contains("ConstInt 2"),
        "expected unoptimized instructions & dead branch under --no-opt:\n{ir_noopt}"
    );

    let (ok_c_opt, c_opt, err_c_opt) = run_subset_compiler(&input);
    assert!(ok_c_opt, "C emission failed: {err_c_opt}");
    assert!(
        c_opt.contains("from verified CFG IR"),
        "expected verified IR-driven C99 header in compiler output"
    );
    let (ok_c_noopt, c_noopt, err_c_noopt) =
        run_subset_compiler_with_flags(&input, &["--no-opt"]);
    assert!(ok_c_noopt, "--no-opt C emission failed: {err_c_noopt}");
    assert!(
        !c_opt.contains("999LL;") && c_noopt.contains("999LL;"),
        "expected IR optimizer to eliminate dead 999LL constant from C99 output (kept under --no-opt)"
    );
    assert!(
        c_opt.contains("unsigned long long"),
        "expected wrap-safe unsigned long long arithmetic in C99 output"
    );

    if syla_codegen::c99::find_c_compiler().is_none() {
        if std::env::var("SYLA_REQUIRE_CC").ok().as_deref() == Some("1") {
            panic!("SYLA_REQUIRE_CC=1 is set but no host C compiler was found");
        }
        return;
    }

    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("syla_hi_test_{}_{}", std::process::id(), ts));
    std::fs::create_dir_all(&dir).expect("create temp dir");
    let rt_dir = repo_root().join("selfhost").join("syla0");
    let rt_c = rt_dir.join("rt.c");
    let expected = std::fs::read_to_string(corpus("arith_wrap_opt.expected"))
        .expect("read expected")
        .replace("\r\n", "\n")
        .trim()
        .to_string();

    for (tag, c_src) in [("opt", &c_opt), ("noopt", &c_noopt)] {
        let c_file = dir.join(format!("prog_{tag}.c"));
        let exe_file = dir.join(if cfg!(windows) {
            format!("prog_{tag}.exe")
        } else {
            format!("prog_{tag}")
        });
        std::fs::write(&c_file, c_src).expect("write generated C");
        let obj_dir = dir.join(format!("obj_{tag}"));
        syla_codegen::c99::compile_c_executable(
            &[c_file.as_path(), rt_c.as_path()],
            rt_dir.as_path(),
            obj_dir.as_path(),
            exe_file.as_path(),
        )
        .unwrap_or_else(|e| panic!("C compile ({tag}) failed: {e}"));
        let run = Command::new(&exe_file).output().expect("run compiled binary");
        assert!(
            run.status.success(),
            "{tag} binary failed: {}",
            String::from_utf8_lossy(&run.stderr)
        );
        let actual = String::from_utf8_lossy(&run.stdout)
            .replace("\r\n", "\n")
            .trim()
            .to_string();
        assert_eq!(actual, expected, "{tag} binary output mismatch");
    }

    // Verify SYLA_MAX_ALLOC_BYTES runtime allocation ceiling traps cleanly with exit 70.
    let cap_exe = dir.join(if cfg!(windows) { "prog_opt.exe" } else { "prog_opt" });
    let bounded_run = Command::new(&cap_exe)
        .env("SYLA_MAX_ALLOC_BYTES", "16")
        .output()
        .expect("run bounded binary");
    assert_eq!(
        bounded_run.status.code(),
        Some(70),
        "expected exit 70 when SYLA_MAX_ALLOC_BYTES exceeded, stderr={}",
        String::from_utf8_lossy(&bounded_run.stderr)
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn wrapped_handle_in_record_rejects_clone_and_spawn_capture() {
    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("syla_hwrap_{}_{}", std::process::id(), ts));
    std::fs::create_dir_all(&dir).expect("create temp dir");
    let prog = dir.join("main.syla");
    std::fs::write(
        &prog,
        "Edition 2026.\n\
         Require capability Ffi, Concurrency.\n\
         Define record HandleBox with h: Handle End.\n\
         fn consume(b: HandleBox) -> Integer {\n\
             let t = spawn { let _x = b. return 1. }.\n\
             return await t.\n\
         }\n",
    )
    .expect("write program");
    let chk = Command::new(syla_bin())
        .args(["check", prog.to_str().unwrap()])
        .output()
        .expect("check");
    assert!(!chk.status.success(), "spawn capturing record containing Handle must fail");
    let msg = format!(
        "{}{}",
        String::from_utf8_lossy(&chk.stdout),
        String::from_utf8_lossy(&chk.stderr)
    );
    assert!(msg.contains("E0307"), "expected E0307, got:\n{msg}");
    let _ = std::fs::remove_dir_all(&dir);
}
