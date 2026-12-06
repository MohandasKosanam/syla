//! Phase A verification tests for the canonical `.syla` source file extension
//! and the explicit legacy `.syl` migration / ambiguity policy.

use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

fn syla_bin() -> &'static str {
    env!("CARGO_BIN_EXE_syla")
}

fn unique_temp_dir(prefix: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!("{}_{}_{}", prefix, std::process::id(), nanos));
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

#[test]
fn cli_init_run_check_fmt_test_and_build_work_with_syla_extension() {
    let dir = unique_temp_dir("syla_ext_mig_cli");
    let proj = dir.join("hello_syla");

    let init = Command::new(syla_bin())
        .args(["init", proj.to_str().unwrap()])
        .output()
        .expect("syla init");
    assert!(
        init.status.success(),
        "syla init failed: {}",
        String::from_utf8_lossy(&init.stderr)
    );
    assert!(proj.join("src").join("main.syla").is_file());
    assert!(proj.join("tests").join("basic_test.syla").is_file());
    let manifest_toml = fs::read_to_string(proj.join("syla.toml")).unwrap();
    assert!(manifest_toml.contains("entry = \"src/main.syla\""));

    // Run project with zero deprecation warnings
    let run = Command::new(syla_bin())
        .current_dir(&proj)
        .args(["run", "src/main.syla"])
        .output()
        .unwrap();
    assert!(run.status.success());
    assert_eq!(String::from_utf8_lossy(&run.stdout).trim(), "Hello, SYLA!");
    assert!(
        !String::from_utf8_lossy(&run.stderr).contains("W0001"),
        "canonical .syla should not emit deprecation warning"
    );

    // Shorthand `syla <file.syla>`
    let shorthand = Command::new(syla_bin())
        .current_dir(&proj)
        .args(["src/main.syla"])
        .output()
        .unwrap();
    assert!(shorthand.status.success());
    assert_eq!(
        String::from_utf8_lossy(&shorthand.stdout).trim(),
        "Hello, SYLA!"
    );

    // Check JSON clean (empty diagnostics)
    let chk = Command::new(syla_bin())
        .current_dir(&proj)
        .args(["check", "src/main.syla", "--diagnostic-format", "json"])
        .output()
        .unwrap();
    assert!(chk.status.success());
    assert_eq!(String::from_utf8_lossy(&chk.stdout).trim(), "[]");

    // Test discovery picks `.syla`
    let tst = Command::new(syla_bin())
        .current_dir(&proj)
        .args(["test"])
        .output()
        .unwrap();
    assert!(tst.status.success());
    assert!(String::from_utf8_lossy(&tst.stdout).contains("1 passed, 0 failed"));

    // Format `--write` leaves no temp file
    let fmt = Command::new(syla_bin())
        .current_dir(&proj)
        .args(["fmt", "src/main.syla", "--write"])
        .output()
        .unwrap();
    assert!(fmt.status.success());
    assert!(!proj.join("src").join("main.syla.fmt.tmp").exists());

    // Build native
    let out_bin = dir.join(if cfg!(windows) { "out_app.exe" } else { "out_app" });
    let bld = Command::new(syla_bin())
        .current_dir(&proj)
        .args(["build", "src/main.syla", "-o", out_bin.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(bld.status.success());

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn legacy_syl_emits_deprecation_warning_and_dual_module_extensions_fail_e0120() {
    let dir = unique_temp_dir("syla_ext_mig_legacy");

    // 1. Standalone legacy `.syl` runs cleanly with explicit W0001 deprecation warning
    let legacy_file = dir.join("old_script.syl");
    fs::write(&legacy_file, "Edition 2026.\nYield 40 + 2.\n").unwrap();

    let legacy_chk = Command::new(syla_bin())
        .args([
            "check",
            legacy_file.to_str().unwrap(),
            "--diagnostic-format",
            "json",
        ])
        .output()
        .unwrap();
    assert!(legacy_chk.status.success());
    let json_out = String::from_utf8_lossy(&legacy_chk.stdout);
    assert!(
        json_out.contains("\"code\":\"W0001\""),
        "expected W0001 warning for legacy .syl input, got: {}",
        json_out
    );

    let legacy_run = Command::new(syla_bin())
        .args(["run", legacy_file.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(legacy_run.status.success());
    assert_eq!(String::from_utf8_lossy(&legacy_run.stdout).trim(), "42");
    assert!(String::from_utf8_lossy(&legacy_run.stderr).contains("W0001"));

    // 2. Legacy module import fallback succeeds with W0001 when only `.syl` exists
    let mod_legacy_dir = dir.join("mod_legacy_only");
    fs::create_dir_all(&mod_legacy_dir).unwrap();
    fs::write(
        mod_legacy_dir.join("helper.syl"),
        "Edition 2026.\nfn answer() -> Integer { return 99. }\n",
    )
    .unwrap();
    let caller_legacy = mod_legacy_dir.join("main.syla");
    fs::write(
        &caller_legacy,
        "Edition 2026.\nUse module helper.\nYield answer().\n",
    )
    .unwrap();
    let mod_leg_chk = Command::new(syla_bin())
        .args([
            "check",
            caller_legacy.to_str().unwrap(),
            "--diagnostic-format",
            "json",
        ])
        .output()
        .unwrap();
    assert!(mod_leg_chk.status.success());
    assert!(String::from_utf8_lossy(&mod_leg_chk.stdout).contains("\"code\":\"W0001\""));

    // 3. Ambiguous directory containing both `helper.syla` and `helper.syl` MUST fail with E0120
    let ambig_dir = dir.join("ambig");
    fs::create_dir_all(&ambig_dir).unwrap();
    fs::write(
        ambig_dir.join("helper.syla"),
        "Edition 2026.\nfn answer() -> Integer { return 1. }\n",
    )
    .unwrap();
    fs::write(
        ambig_dir.join("helper.syl"),
        "Edition 2026.\nfn answer() -> Integer { return 2. }\n",
    )
    .unwrap();
    let main_ambig = ambig_dir.join("main.syla");
    fs::write(
        &main_ambig,
        "Edition 2026.\nUse module helper.\nYield answer().\n",
    )
    .unwrap();
    let ambig_chk = Command::new(syla_bin())
        .args(["check", main_ambig.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(
        !ambig_chk.status.success(),
        "ambiguous helper.syla + helper.syl must fail closed"
    );
    assert!(
        String::from_utf8_lossy(&ambig_chk.stderr).contains("E0120"),
        "expected E0120 ambiguity error, got: {}",
        String::from_utf8_lossy(&ambig_chk.stderr)
    );

    // 4. LSP analysis matches ambiguity policy on the same ambiguous directory
    let mut lsp_state = syla_lsp::LspServerState::new();
    let uri = syla_lsp::position::path_to_uri(&main_ambig);
    let src_main = fs::read_to_string(&main_ambig).unwrap();
    let open = format!(
        r#"{{"jsonrpc":"2.0","method":"textDocument/didOpen","params":{{"textDocument":{{"uri":{:?},"version":1,"text":{:?}}}}}}}"#,
        uri, src_main
    );
    let msgs = syla_lsp::handle_message(&mut lsp_state, &open);
    assert!(
        msgs.iter().any(|m| m.contains("E0120")),
        "expected LSP E0120 on ambiguous .syla/.syl module, got: {:?}",
        msgs
    );

    let _ = fs::remove_dir_all(&dir);
}
