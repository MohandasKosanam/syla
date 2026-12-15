//! SYLA-IDENTITY-001 acceptance suite: canonical identity, executable name,
//! manifest name, environment variables, generated-symbol prefixes and the
//! documented legacy compatibility paths.
//!
//! Every assertion here fails if the identity regresses to the pre-migration
//! `Syle` form, and the legacy tests fail if the compatibility path is removed
//! without a replacement. Nothing is asserted about the GitHub repository name:
//! the rename is a separate, authorization-gated operation.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::{SystemTime, UNIX_EPOCH};

/// The canonical executable, as Cargo names it for this package's `[[bin]]`.
const SYLA: &str = env!("CARGO_BIN_EXE_syla");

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

fn run_in(dir: &Path, args: &[&str], envs: &[(&str, &str)]) -> Output {
    let mut cmd = Command::new(SYLA);
    cmd.current_dir(dir).args(args);
    // Keep the ambient environment from leaking other identity variables in.
    for name in ["SYLA_TIMINGS", "SYLE_TIMINGS", "SYLA_CC", "SYLE_CC"] {
        cmd.env_remove(name);
    }
    for (k, v) in envs {
        cmd.env(k, v);
    }
    cmd.output().expect("spawn syla")
}

fn stdout(out: &Output) -> String {
    String::from_utf8_lossy(&out.stdout).replace("\r\n", "\n")
}

fn stderr(out: &Output) -> String {
    String::from_utf8_lossy(&out.stderr).replace("\r\n", "\n")
}

/// A tiny program that exercises the VM and prints one line.
const HELLO: &str = "Edition 2026.\n\nYield 1 + 1.\n";

#[test]
fn executable_is_named_syla() {
    let stem = Path::new(SYLA)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("");
    assert_eq!(
        stem, "syla",
        "canonical executable must be `syla`, found `{}`",
        stem
    );
}

#[test]
fn version_reports_canonical_identity() {
    let dir = temp_dir("syla_id_version");
    let out = run_in(&dir, &["--version"], &[]);
    assert!(out.status.success(), "`syla --version` failed");
    let text = stdout(&out);
    assert!(
        text.starts_with("SYLA "),
        "version banner must start with `SYLA `, got `{}`",
        text.trim()
    );
    assert!(text.contains("Edition 2026"), "version must name the edition");
    assert!(
        !text.to_lowercase().contains("syle"),
        "version banner still carries the historical identity: {}",
        text.trim()
    );
}

#[test]
fn help_advertises_canonical_command_and_tagline() {
    let dir = temp_dir("syla_id_help");
    let out = run_in(&dir, &["--help"], &[]);
    assert!(out.status.success(), "`syla --help` failed");
    let text = stdout(&out);
    assert!(
        text.contains("syla <command>"),
        "usage line must name `syla`, got:\n{}",
        text
    );
    assert!(
        text.contains("Human Expression. Machine Precision."),
        "help banner must carry the official tagline"
    );
    assert!(
        !text.contains("syle") && !text.contains("Syle"),
        "help still mentions the historical command name"
    );
    // The historical command must not be advertised as an alias.
    assert!(
        !text.contains("syle"),
        "help must not offer a legacy `syle` command"
    );
}

#[test]
fn init_scaffolds_canonical_manifest_and_program_runs() {
    let dir = temp_dir("syla_id_init");
    let out = run_in(&dir, &["init", "hello_app"], &[]);
    assert!(
        out.status.success(),
        "`syla init` failed:\n{}",
        stderr(&out)
    );
    let project = dir.join("hello_app");
    let manifest = project.join("syla.toml");
    let main = project.join("src").join("main.syla");
    assert!(manifest.is_file(), "init must write `syla.toml`");
    assert!(main.is_file(), "init must write `src/main.syla`");
    assert!(
        !project.join("syle.toml").exists(),
        "init must not write the legacy manifest name"
    );

    let check = run_in(&project, &["check"], &[]);
    assert!(
        check.status.success(),
        "scaffolded project must pass `syla check`:\n{}",
        stderr(&check)
    );

    // The readme quick-start also runs the scaffolded program.
    let run = run_in(&project, &["run"], &[]);
    assert!(
        run.status.success(),
        "scaffolded project must run:\n{}",
        stderr(&run)
    );
}

#[test]
fn legacy_manifest_name_loads_with_a_deprecation_warning() {
    let dir = temp_dir("syla_id_legacy_manifest");
    fs::write(dir.join("syle.toml"), "[package]\nname = \"legacy_app\"\nversion = \"0.1.0\"\nedition = \"2026\"\nentry = \"main.syla\"\n").expect("write legacy manifest");
    fs::write(dir.join("main.syla"), HELLO).expect("write program");

    let out = run_in(&dir, &["check", "main.syla"], &[]);
    assert!(
        out.status.success(),
        "a project on the legacy manifest name must still compile:\n{}",
        stderr(&out)
    );
    let err = stderr(&out);
    assert!(
        err.contains("deprecated") && err.contains("syla.toml"),
        "legacy manifest use must warn and name the canonical file, got:\n{}",
        err
    );
}

#[test]
fn timings_use_the_canonical_variable_and_accept_the_legacy_one_with_a_warning() {
    let dir = temp_dir("syla_id_timings");
    fs::write(dir.join("main.syla"), HELLO).expect("write program");

    let canonical = run_in(&dir, &["check", "main.syla"], &[("SYLA_TIMINGS", "1")]);
    assert!(canonical.status.success());
    assert!(
        stderr(&canonical).contains("[timings]"),
        "`SYLA_TIMINGS=1` must enable phase timings"
    );
    assert!(
        !stderr(&canonical).contains("deprecated"),
        "the canonical variable must not warn"
    );

    let legacy = run_in(&dir, &["check", "main.syla"], &[("SYLE_TIMINGS", "1")]);
    assert!(legacy.status.success());
    let err = stderr(&legacy);
    assert!(
        err.contains("[timings]"),
        "the legacy variable must keep working during migration"
    );
    assert!(
        err.contains("deprecated") && err.contains("SYLA_TIMINGS"),
        "the legacy variable must warn and name the canonical variable, got:\n{}",
        err
    );
}

#[test]
fn canonical_variable_wins_over_the_legacy_one() {
    let dir = temp_dir("syla_id_precedence");
    fs::write(dir.join("main.syla"), HELLO).expect("write program");
    // Canonical explicitly disables; the legacy name must not override it.
    let out = run_in(
        &dir,
        &["check", "main.syla"],
        &[("SYLA_TIMINGS", "0"), ("SYLE_TIMINGS", "1")],
    );
    assert!(out.status.success());
    assert!(
        !stderr(&out).contains("[timings]"),
        "SYLA_TIMINGS=0 must win over SYLE_TIMINGS=1"
    );
}

#[test]
fn generated_native_and_c99_sources_use_the_canonical_symbol_prefix() {
    let dir = temp_dir("syla_id_codegen");
    let prog = dir.join("main.syla");
    fs::write(&prog, HELLO).expect("write program");

    for (target, name) in [("rust", "out.rs"), ("c", "out.c")] {
        let out_path = dir.join(name);
        let build = run_in(
            &dir,
            &[
                "build",
                prog.to_str().unwrap(),
                "--target",
                target,
                "-o",
                out_path.to_str().unwrap(),
            ],
            &[],
        );
        assert!(
            build.status.success(),
            "`--target {}` failed:\n{}",
            target,
            stderr(&build)
        );
        let src = fs::read_to_string(&out_path).expect("read generated source");
        assert!(
            src.contains("syla_"),
            "generated {} must use the canonical `syla_` prefix",
            target
        );
        assert!(
            !src.contains("syle"),
            "generated {} still contains the historical symbol prefix",
            target
        );
    }
}

#[test]
fn generated_wasm_imports_use_the_canonical_prefix() {
    let dir = temp_dir("syla_id_wasm");
    let prog = dir.join("main.syla");
    let wat = dir.join("out.wat");
    fs::write(&prog, HELLO).expect("write program");
    let build = run_in(
        &dir,
        &[
            "build",
            prog.to_str().unwrap(),
            "--target",
            "wat",
            "-o",
            wat.to_str().unwrap(),
        ],
        &[],
    );
    assert!(build.status.success(), "`--target wat` failed:\n{}", stderr(&build));
    let text = fs::read_to_string(&wat).expect("read wat");
    assert!(
        text.contains("syla_yield_i64"),
        "WASM host imports must use the canonical `syla_` prefix"
    );
    assert!(
        !text.contains("syle"),
        "WASM module still imports historical host symbols"
    );
}

#[test]
fn diagnostics_and_json_output_carry_no_historical_identity() {
    let dir = temp_dir("syla_id_diag");
    let prog = dir.join("bad.syla");
    // Unknown function: a type/semantic diagnostic rendered by the compiler.
    fs::write(&prog, "Edition 2026.\n\nYield undefined_thing.\n").expect("write program");
    for args in [vec!["check", "bad.syla"], vec!["check", "bad.syla", "--diagnostic-format", "json"]] {
        let out = run_in(&dir, &args, &[]);
        assert!(!out.status.success(), "a broken program must fail the check");
        let combined = format!("{}{}", stdout(&out), stderr(&out));
        assert!(
            combined.contains("E0201") || combined.contains("E02"),
            "expected a semantic diagnostic code, got:\n{}",
            combined
        );
        assert!(
            !combined.to_lowercase().contains("syle"),
            "diagnostic output still references the historical identity:\n{}",
            combined
        );
    }
}
