//! SYLA-IDENTITY-002: public distribution identity consistency.
//!
//! These tests guard the installer, packaging, workflow and public
//! instruction surfaces that previously let the canonical SYLA product
//! resolve to the historical Syle release. They also exercise the installers'
//! rejection paths against legacy-named and tampered archives.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .to_path_buf()
}

fn temp_dir(prefix: &str) -> PathBuf {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!(
        "{}_{}_{}_{}",
        prefix,
        std::process::id(),
        nanos.wrapping_mul(65536).wrapping_add(NEXT.fetch_add(1, Ordering::Relaxed) as u128),
        NEXT.load(Ordering::Relaxed)
    ));
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

fn expected_tag() -> String {
    format!("v{}", env!("CARGO_PKG_VERSION"))
}

#[test]
fn version_help_and_manifests_share_one_syla_version() {
    let ver = env!("CARGO_PKG_VERSION");
    assert!(ver.contains("-rc."), "release candidate version expected, got {ver}");

    let out = Command::new(env!("CARGO_BIN_EXE_syla"))
        .arg("--version")
        .output()
        .expect("run syla --version");
    assert!(out.status.success());
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(text.starts_with("SYLA "), "version must start with SYLA: {text}");
    assert!(text.contains(ver), "version must contain workspace version {ver}: {text}");
    assert!(text.contains("Edition 2026"), "version must name the edition: {text}");
    assert!(!text.to_lowercase().contains("syle"), "version names legacy identity: {text}");

    let help = Command::new(env!("CARGO_BIN_EXE_syla"))
        .arg("--help")
        .output()
        .expect("run syla --help");
    assert!(help.status.success());
    let help_text = String::from_utf8_lossy(&help.stdout);
    assert!(help_text.contains("syla <command>"));
    assert!(!help_text.to_lowercase().contains("syle"));

    let root = repo_root();
    let cargo = fs::read_to_string(root.join("Cargo.toml")).unwrap();
    assert!(cargo.contains(&format!("version = \"{ver}\"")));
    let vscode = fs::read_to_string(root.join("editors/vscode/package.json")).unwrap();
    assert!(vscode.contains(&format!("\"version\": \"{ver}\"")));
}

#[test]
fn installers_use_canonical_identity_and_release_candidate_version() {
    let root = repo_root();
    let tag = expected_tag();

    let ps1 = fs::read_to_string(root.join("scripts/install.ps1")).unwrap();
    for required in [
        "$Repo = \"MohandasKosanam/syla\"".to_string(),
        format!("$Version = \"{tag}\""),
        "$InstallDir = \"$env:LOCALAPPDATA\\syla\\bin\"".to_string(),
        "syla-$Version-x86_64-pc-windows-msvc.zip".to_string(),
        "syla.exe".to_string(),
        "Assert-SylaBinary".to_string(),
        "::SetEnvironmentVariable(\"Path\", $newPath, \"User\")".to_string(),
        "--version".to_string(),
        "SYLA".to_string(),
    ] {
        assert!(ps1.contains(&required), "install.ps1 missing `{required}`");
    }
    for forbidden in [
        "MohandasKosanam/syle-a",
        "syle.exe",
        "LOCALAPPDATA\\syle",
        "syle-$Version",
        "syle-$Version-x86_64",
    ] {
        assert!(!ps1.contains(forbidden), "install.ps1 still contains legacy `{forbidden}`");
    }

    let sh = fs::read_to_string(root.join("scripts/install.sh")).unwrap();
    for required in [
        format!("VERSION=\"${{SYLA_VERSION:-{tag}}}\""),
        "REPO=\"${SYLA_REPO:-MohandasKosanam/syla}\"".to_string(),
        "syla-${VERSION}-${TARGET}.tar.gz".to_string(),
        "$INSTALL_DIR/syla".to_string(),
        "verify_syla_binary".to_string(),
        "SYLA_ARCHIVE".to_string(),
    ] {
        assert!(sh.contains(&required), "install.sh missing `{required}`");
    }
    for forbidden in [
        "MohandasKosanam/syle-a",
        "syle.exe",
        "SYLE_VERSION",
        "SYLE_REPO",
        "SYLE_INSTALL_DIR",
        "syle-${VERSION}",
        "SYLE_ARCHIVE",
    ] {
        assert!(!sh.contains(forbidden), "install.sh still contains legacy `{forbidden}`");
    }

    let pkg = fs::read_to_string(root.join("scripts/package-release.py")).unwrap();
    assert!(pkg.contains(&format!("default=\"{tag}\"")), "package-release.py default must be {tag}");
    assert!(pkg.contains("\"syla-%s-%s.%s\""));
    assert!(pkg.contains("historical Syle release tag"));
    assert!(!pkg.contains("syle-v"));
}

#[test]
fn workflows_gate_identity_and_package_only_syla_archives() {
    let root = repo_root();
    let ci = fs::read_to_string(root.join(".github/workflows/ci.yml")).unwrap();
    assert!(
        ci.contains("--test identity_distribution"),
        "CI must run the identity distribution gate"
    );
    let release = fs::read_to_string(root.join(".github/workflows/release.yml")).unwrap();
    assert!(release.contains("package-release.py"));
    assert!(release.contains("github.ref_name"));
    assert!(release.contains("does not identify as SYLA"));
    assert!(!release.contains("syle.exe") && !release.contains("syle-"));
    assert!(release.contains("dist/release/syla-*"));
    assert!(release.contains("scripts/qualify-install.py"));
    assert!(release.contains("prerelease:"));
}

#[test]
fn public_instructions_do_not_advertise_legacy_or_unavailable_installs() {
    let root = repo_root();
    let readme = fs::read_to_string(root.join("README.md")).unwrap();
    assert!(
        readme.contains(&format!("v{}", env!("CARGO_PKG_VERSION"))),
        "README must state the current release candidate version"
    );
    let pages = [
        "playground/index.html",
        "playground/learn/index.html",
        "playground/docs/index.html",
        "playground/downloads/index.html",
        "playground/status/index.html",
        "playground/community/index.html",
        "playground/playground/index.html",
    ];
    let legacy_patterns = [
        "MohandasKosanam/syle-a",
        "raw.githubusercontent.com/MohandasKosanam/syle",
        "syle-v1.0.0",
        "syle.exe",
        "syle.toml",
    ];
    let canonical_ps1 = "raw.githubusercontent.com/MohandasKosanam/syla/main/scripts/install.ps1";
    let canonical_sh = "raw.githubusercontent.com/MohandasKosanam/syla/main/scripts/install.sh";
    let release_url = format!("releases/tag/v{}", env!("CARGO_PKG_VERSION"));
    for p in pages.iter().map(|p| root.join(p)) {
        let html = fs::read_to_string(&p).unwrap();
        for bad in legacy_patterns {
            assert!(!html.contains(bad), "{} advertises legacy `{bad}`", p.display());
        }
    }
    for bad in legacy_patterns {
        assert!(!readme.contains(bad), "README advertises legacy `{bad}`");
    }
    let downloads = fs::read_to_string(root.join("playground/downloads/index.html")).unwrap();
    assert!(downloads.contains(&release_url), "downloads page must link to the published prerelease");
    assert!(downloads.contains(canonical_ps1), "downloads page must show the canonical Windows installer command");
    assert!(downloads.contains(canonical_sh), "downloads page must show the canonical POSIX installer command");
    assert!(readme.contains(&release_url), "README must link to the published prerelease");
    assert!(readme.contains(canonical_ps1), "README must show the canonical Windows installer command");
    assert!(readme.contains(canonical_sh), "README must show the canonical POSIX installer command");
}

#[test]
fn package_release_builds_canonical_archive_and_rejects_legacy_tag() {
    let root = repo_root();
    let python = ["python3", "python"]
        .into_iter()
        .find(|bin| {
            Command::new(bin)
                .arg("--version")
                .output()
                .is_ok_and(|o| o.status.success())
        });
    let Some(python) = python else {
        eprintln!("skipping: python not available");
        return;
    };
    let tmp = temp_dir("syla_pkg_ident");
    let tag = expected_tag();

    let out = Command::new(python)
        .current_dir(&root)
        .args([
            "scripts/package-release.py",
            "--binary",
            env!("CARGO_BIN_EXE_syla"),
            "--version",
            &tag,
            "--out",
            tmp.to_str().unwrap(),
        ])
        .output()
        .expect("run package-release.py");
    assert!(
        out.status.success(),
        "package-release.py failed: {}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    let archives: Vec<PathBuf> = fs::read_dir(&tmp)
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            let n = p.file_name().unwrap().to_string_lossy();
            n.starts_with(&format!("syla-{tag}-"))
                && (n.ends_with(".zip") || n.ends_with(".tar.gz"))
        })
        .collect();
    assert_eq!(archives.len(), 1, "expected one canonical SYLA archive in {}", tmp.display());
    let archive = &archives[0];
    let sidecar = PathBuf::from(format!("{}.sha256", archive.to_string_lossy()));
    let sidecar_text = fs::read_to_string(&sidecar).expect("sha256 sidecar");
    let digest = sidecar_text.split_whitespace().next().unwrap_or("");
    assert_eq!(digest.len(), 64, "sha256 sidecar must start with 64 hex chars");
    assert!(digest.chars().all(|c| c.is_ascii_hexdigit()));
    assert!(sidecar_text.contains(archive.file_name().unwrap().to_str().unwrap()));

    let legacy = Command::new(python)
        .current_dir(&root)
        .args([
            "scripts/package-release.py",
            "--binary",
            env!("CARGO_BIN_EXE_syla"),
            "--version",
            "v1.0.0",
            "--out",
            tmp.to_str().unwrap(),
        ])
        .output()
        .expect("run package-release.py legacy");
    assert!(!legacy.status.success(), "historical v1.0.0 tag must be rejected");
    let stderr = String::from_utf8_lossy(&legacy.stderr);
    assert!(stderr.contains("historical Syle"), "unexpected error: {stderr}");
    let _ = fs::remove_dir_all(&tmp);
}

fn fake_archive(path: &Path) {
    fs::write(path, b"not a real archive, used to test rejection before extraction")
        .expect("write fake archive");
}

#[cfg(windows)]
#[test]
fn windows_installer_rejects_legacy_and_tampered_archives() {
    let root = repo_root();
    let tmp = temp_dir("syla_ps_reject");

    for (name, make_sidecar, expected) in [
        (
            "syle-v1.0.0-x86_64-pc-windows-msvc.zip",
            false,
            "Refusing archive",
        ),
        (
            "syla-v1.0.0-rc.2-x86_64-pc-windows-msvc.zip",
            true,
            "SHA-256 checksum mismatch",
        ),
    ] {
        let archive = tmp.join(name);
        fake_archive(&archive);
        if make_sidecar {
            fs::write(
                format!("{}.sha256", archive.to_string_lossy()),
                format!("{}  {}\n", "0".repeat(64), name),
            )
            .unwrap();
        }
        let install_dir = tmp.join(format!("install_{}", name.len()));
        let out = Command::new("powershell.exe")
            .current_dir(&tmp)
            .args([
                "-NoProfile",
                "-ExecutionPolicy",
                "Bypass",
                "-File",
                root.join("scripts/install.ps1").to_str().unwrap(),
                "-ArchivePath",
                archive.to_str().unwrap(),
                "-InstallDir",
                install_dir.to_str().unwrap(),
            ])
            .output()
            .expect("run install.ps1");
        assert!(!out.status.success(), "install.ps1 must reject {name}");
        let combined = format!(
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(combined.contains(expected), "expected `{expected}` for {name}, got:\n{combined}");
        assert!(
            !install_dir.join("syla.exe").exists(),
            "no syla.exe may be installed from rejected archive {name}"
        );
    }
    let _ = fs::remove_dir_all(&tmp);
}

#[cfg(unix)]
#[test]
fn unix_installer_rejects_legacy_and_tampered_archives() {
    let root = repo_root();
    let tmp = temp_dir("syla_sh_reject");
    for (name, make_sidecar, expected) in [
        (
            "syle-v1.0.0-x86_64-unknown-linux-gnu.tar.gz",
            false,
            "Refusing archive",
        ),
        (
            "syla-v1.0.0-rc.2-x86_64-unknown-linux-gnu.tar.gz",
            true,
            "SHA-256 checksum verification failed",
        ),
    ] {
        let archive = tmp.join(name);
        fake_archive(&archive);
        if make_sidecar {
            fs::write(
                format!("{}.sha256", archive.to_string_lossy()),
                format!("{}  {}\n", "0".repeat(64), name),
            )
            .unwrap();
        }
        let install_dir = tmp.join(format!("install_{}", name.len()));
        let out = Command::new("sh")
            .current_dir(&tmp)
            .arg(root.join("scripts/install.sh"))
            .env("SYLA_ARCHIVE", &archive)
            .env("SYLA_INSTALL_DIR", &install_dir)
            .env("SYLA_NO_PROFILE_UPDATE", "1")
            .output()
            .expect("run install.sh");
        assert!(!out.status.success(), "install.sh must reject {name}");
        let combined = format!(
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(combined.contains(expected), "expected `{expected}` for {name}, got:\n{combined}");
        assert!(
            !install_dir.join("syla").exists(),
            "no syla may be installed from rejected archive {name}"
        );
    }
    let _ = fs::remove_dir_all(&tmp);
}
