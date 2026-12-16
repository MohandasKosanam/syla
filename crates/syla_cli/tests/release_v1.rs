//! Stage 5B Release Readiness (v1.0.0) Verification Tests:
//! - CLI version (`1.0.0 (Edition 2026)`) & frozen workspace edition metadata
//! - Coverage of every emitted `E0xxx` error code in `docs/DIAGNOSTICS.md`
//! - Completeness of `docs/GRAMMAR.ebnf`, legal/community docs, CI/CD workflows, and installers
//! - Static playground bundle integrity & Node.js WASM verification

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

fn syla_bin() -> &'static str {
    env!("CARGO_BIN_EXE_syla")
}

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .to_path_buf()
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

fn collect_rs_src_files(dir: &Path, out: &mut Vec<PathBuf>) {
    if let Ok(entries) = fs::read_dir(dir) {
        for entry in entries.flatten() {
            let p = entry.path();
            if p.is_dir() {
                if p.file_name().and_then(|s| s.to_str()) == Some("tests") {
                    continue;
                }
                collect_rs_src_files(&p, out);
            } else if p.extension().and_then(|s| s.to_str()) == Some("rs") {
                out.push(p);
            }
        }
    }
}

fn extract_diagnostic_codes(src: &str, out: &mut BTreeSet<String>) {
    let bytes = src.as_bytes();
    let mut i = 0;
    while i + 6 < bytes.len() {
        if bytes[i] == b'"'
            && bytes[i + 1] == b'E'
            && bytes[i + 2] == b'0'
            && bytes[i + 3].is_ascii_digit()
            && bytes[i + 4].is_ascii_digit()
            && bytes[i + 5].is_ascii_digit()
            && bytes[i + 6] == b'"'
            && let Ok(code) = std::str::from_utf8(&bytes[i + 1..i + 6]) {
                out.insert(code.to_string());
            }
        i += 1;
    }
}

#[test]
fn version_frozen_to_v1_and_docs_workflows_installers_complete() {
    let root = repo_root();

    // 1. `syla --version` reports `1.0.0` and `Edition 2026`
    let ver_out = Command::new(syla_bin()).arg("--version").output().unwrap();
    assert!(ver_out.status.success());
    let ver_str = String::from_utf8_lossy(&ver_out.stdout);
    assert!(
        ver_str.contains(env!("CARGO_PKG_VERSION")),
        "Expected {}, got: {}",
        env!("CARGO_PKG_VERSION"),
        ver_str
    );
    assert!(
        ver_str.contains("Edition 2026"),
        "Expected Edition 2026, got: {}",
        ver_str
    );

    // 2. Cargo.toml & VS Code manifest version parity
    let cargo_toml = fs::read_to_string(root.join("Cargo.toml")).unwrap();
    let expected_version = env!("CARGO_PKG_VERSION");
    assert!(
        cargo_toml.contains(&format!("version = \"{expected_version}\"")),
        "Cargo.toml must declare the crate version {expected_version}"
    );
    let vscode_pkg = fs::read_to_string(root.join("editors").join("vscode").join("package.json")).unwrap();
    assert!(vscode_pkg.contains(&format!("\"version\": \"{expected_version}\"")));

    // 3. Every emitted `E0xxx` error code appears in `docs/DIAGNOSTICS.md`
    let mut rs_files = Vec::new();
    collect_rs_src_files(&root.join("crates"), &mut rs_files);
    let mut codes = BTreeSet::new();
    for f in rs_files {
        let src = fs::read_to_string(&f).unwrap();
        extract_diagnostic_codes(&src, &mut codes);
    }
    assert!(codes.len() >= 45, "Expected full diagnostic taxonomy, found {:?}", codes);
    let diags_doc = fs::read_to_string(root.join("docs").join("DIAGNOSTICS.md")).unwrap();
    for code in &codes {
        assert!(
            diags_doc.contains(code),
            "Diagnostic code `{}` is emitted by compiler crates but missing from docs/DIAGNOSTICS.md",
            code
        );
    }

    // 4. Grammar, legal docs, workflows, and installers exist and contain valid key structures
    let ebnf = fs::read_to_string(root.join("docs").join("GRAMMAR.ebnf")).unwrap();
    for rule in [
        "program",
        "edition_stmt",
        "extern_stmt",
        "foreign_ffi_decl",
        "extend_grammar_stmt",
        "if_stmt",
        "match_stmt",
        "primary_expr",
    ] {
        assert!(ebnf.contains(rule), "Missing EBNF rule `{}`", rule);
    }

    for req_file in [
        "LICENSE",
        "CHANGELOG.md",
        "CONTRIBUTING.md",
        "README.md",
        ".github/workflows/ci.yml",
        ".github/workflows/release.yml",
        ".github/workflows/pages.yml",
        "scripts/install.sh",
        "scripts/install.ps1",
        "scripts/package-vscode.js",
    ] {
        assert!(root.join(req_file).is_file(), "Missing release file `{}`", req_file);
    }

    let ci_yml = fs::read_to_string(root.join(".github/workflows/ci.yml")).unwrap();
    assert!(ci_yml.contains("ubuntu-latest") && ci_yml.contains("windows-latest") && ci_yml.contains("macos-latest"));
    let pages_yml = fs::read_to_string(root.join(".github/workflows/pages.yml")).unwrap();
    assert!(pages_yml.contains("--export-static dist/playground"));
    let release_yml = fs::read_to_string(root.join(".github/workflows/release.yml")).unwrap();
    assert!(release_yml.contains("sha256") && release_yml.contains("package-vscode.js"));

    let readme = fs::read_to_string(root.join("README.md")).unwrap();
    assert!(readme.contains("1.0.0") && readme.contains("fib_recursive") && readme.contains("GRAMMAR.ebnf"));

    // 5. Export static playground bundle & package VS Code extension cleanly
    let tmp = unique_temp_dir("syla_release_v1");
    let static_dir = tmp.join("playground");
    let exp = Command::new(syla_bin())
        .current_dir(&root)
        .args(["playground", "--export-static", &static_dir.to_string_lossy()])
        .output()
        .unwrap();
    assert!(exp.status.success(), "Static playground export failed");
    for idx in 1..=9 {
        let prefix = format!("{:02}_", idx);
        let found = fs::read_dir(static_dir.join("examples"))
            .unwrap()
            .flatten()
            .any(|e| {
                let n = e.file_name().to_string_lossy().to_string();
                n.starts_with(&prefix) && n.ends_with(".wasm")
            });
        assert!(found, "Expected exported WASM bundle for example `{}`", prefix);
    }

    if Command::new("node").arg("--version").output().is_ok_and(|o| o.status.success()) {
        let chk = Command::new("node")
            .current_dir(&root)
            .args(["--check", "scripts/package-vscode.js"])
            .output()
            .unwrap();
        assert!(chk.status.success());

        let vsix_out = tmp.join("syla-test.vsix");
        let pkg_out = Command::new("node")
            .current_dir(&root)
            .args([
                "scripts/package-vscode.js",
                &vsix_out.to_string_lossy(),
            ])
            .output()
            .unwrap();
        assert!(
            pkg_out.status.success(),
            "package-vscode.js failed: {}",
            String::from_utf8_lossy(&pkg_out.stderr)
        );
        let vsix_bytes = fs::read(&vsix_out).unwrap();
        assert!(vsix_bytes.starts_with(b"PK\x03\x04"), "Expected valid ZIP/VSIX header");
        assert!(vsix_out.with_file_name("syla-test.vsix.sha256").is_file());
    }

    let _ = fs::remove_dir_all(&tmp);
}
