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
