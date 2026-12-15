//! SYLA-005 Phase J: local package resolution, reproducibility and integrity.
//!
//! Covers the practical foundations that make a local ecosystem trustworthy:
//! transitive path dependencies, a deterministic lockfile with SHA-256
//! integrity, offline execution, and precise diagnostics for missing
//! dependencies, circular graphs, unsatisfied version constraints, and a
//! lockfile that no longer matches the package on disk.
//!
//! No package is published and no dependency build script is executed: these
//! tests only read local directories that the test itself created.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::{SystemTime, UNIX_EPOCH};

fn syla_bin() -> &'static str {
    env!("CARGO_BIN_EXE_syla")
}

fn work_dir(tag: &str) -> PathBuf {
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
    let dir = std::env::temp_dir().join(format!(
        "syla_pkg_{}_{}_{}",
        tag,
        std::process::id(),
        nanos
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("create work dir");
    dir
}

fn run_syla(args: &[&str], cwd: &Path) -> Output {
    Command::new(syla_bin())
        .args(args)
        .current_dir(cwd)
        .output()
        .expect("execute syla binary")
}

fn combined(out: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    )
}

/// `core_math` v0.3.0: pure arithmetic helpers.
fn write_core_math(root: &Path) {
    let dir = root.join("core_math");
    fs::create_dir_all(dir.join("src")).unwrap();
    fs::write(
        dir.join("syla.toml"),
        r#"[package]
name = "core_math"
version = "0.3.0"
edition = "2026"
entry = "src/lib.syla"
"#,
    )
    .unwrap();
    fs::write(
        dir.join("src").join("lib.syla"),
        r#"public fn add(a: Integer, b: Integer) -> Integer {
    return a + b.
}

public fn mul(a: Integer, b: Integer) -> Integer {
    return a * b.
}

public fn is_positive(v: Integer) -> Boolean {
    return v > 0.
}
"#,
    )
    .unwrap();
}

/// `text_fmt` v0.1.0: depends on `core_math`.
fn write_text_fmt(root: &Path) {
    let dir = root.join("text_fmt");
    fs::create_dir_all(dir.join("src")).unwrap();
    fs::write(
        dir.join("syla.toml"),
        r#"[package]
name = "text_fmt"
version = "0.1.0"
edition = "2026"
entry = "src/lib.syla"

[dependencies]
core_math = { path = "../core_math", version = "^0.3.0" }
"#,
    )
    .unwrap();
    fs::write(
        dir.join("src").join("lib.syla"),
        r#"Use module core_math.

public fn describe(v: Integer) -> String {
    if core_math::is_positive(v) {
        return "positive:" + to_string(core_math::add(v, 1)).
    }
    return "nonpositive:" + to_string(core_math::mul(v, 2)).
}
"#,
    )
    .unwrap();
}

fn write_app(root: &Path, dependencies: &str) {
    let dir = root.join("app");
    fs::create_dir_all(dir.join("src")).unwrap();
    fs::write(
        dir.join("syla.toml"),
        format!(
            r#"[package]
name = "app"
version = "0.1.0"
edition = "2026"
entry = "src/main.syla"

[dependencies]
{}
"#,
            dependencies
        ),
    )
    .unwrap();
    fs::write(
        dir.join("src").join("main.syla"),
        r#"Edition 2026.
Use module text_fmt.

Yield text_fmt::describe(20).
Yield text_fmt::describe(-3).
"#,
    )
    .unwrap();
}

#[test]
fn transitive_local_packages_lock_reproducibly_and_run_offline() {
    let root = work_dir("transitive");
    write_core_math(&root);
    write_text_fmt(&root);
    write_app(
        &root,
        "text_fmt = { path = \"../text_fmt\", version = \"^0.1.0\" }\ncore_math = { path = \"../core_math\", version = \"^0.3.0\" }",
    );
    let app = root.join("app");

    let lock1 = run_syla(&["pkg", "lock"], &app);
    assert!(
        lock1.status.success(),
        "`syla pkg lock` failed: {}",
        combined(&lock1)
    );
    let lock_path = app.join("syla.lock");
    assert!(lock_path.is_file(), "syla.lock was not written");
    let text1 = fs::read_to_string(&lock_path).unwrap();
    assert!(text1.contains("name = \"core_math\""), "lock: {}", text1);
    assert!(text1.contains("name = \"text_fmt\""), "lock: {}", text1);
    assert_eq!(text1.matches("sha256 = \"").count(), 2, "lock: {}", text1);

    // Determinism: resolving again yields byte-identical output.
    let lock2 = run_syla(&["pkg", "lock"], &app);
    assert!(lock2.status.success());
    assert_eq!(
        fs::read_to_string(&lock_path).unwrap(),
        text1,
        "syla.lock must be byte-identical across resolutions"
    );

    // Integrity + capability audit passes against the written lockfile.
    let audit = run_syla(&["pkg", "audit"], &app);
    assert!(
        audit.status.success(),
        "`pkg audit` failed: {}",
        combined(&audit)
    );
    assert!(
        combined(&audit).contains("SHA-256 verified"),
        "audit should report verified integrity: {}",
        combined(&audit)
    );

    // The multi-package program runs entirely from local files.
    let run = run_syla(&["run"], &app);
    assert!(run.status.success(), "run failed: {}", combined(&run));
    let lines: Vec<String> = String::from_utf8_lossy(&run.stdout)
        .replace("\r\n", "\n")
        .lines()
        .map(|l| l.trim_end().to_string())
        .collect();
    assert_eq!(lines, vec!["positive:21", "nonpositive:-6"]);

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn missing_dependency_directory_is_named_in_the_diagnostic() {
    let root = work_dir("missing");
    write_app(&root, "gone_pkg = { path = \"../gone_pkg\" }");
    let app = root.join("app");
    let out = run_syla(&["pkg", "lock"], &app);
    assert!(!out.status.success(), "missing dependency must fail resolution");
    let text = combined(&out);
    assert!(
        text.contains("gone_pkg") && text.contains("does not exist"),
        "diagnostic must name the missing dependency, got:\n{}",
        text
    );
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn circular_dependency_graph_is_rejected() {
    let root = work_dir("cycle");
    for (name, dep) in [("pkg_a", "pkg_b"), ("pkg_b", "pkg_a")] {
        let dir = root.join(name);
        fs::create_dir_all(dir.join("src")).unwrap();
        fs::write(
            dir.join("syla.toml"),
            format!(
                r#"[package]
name = "{}"
version = "0.1.0"
edition = "2026"
entry = "src/lib.syla"

[dependencies]
{} = {{ path = "../{}" }}
"#,
                name, dep, dep
            ),
        )
        .unwrap();
        fs::write(
            dir.join("src").join("lib.syla"),
            "public fn ping() -> Integer {\n    return 1.\n}\n",
        )
        .unwrap();
    }
    let app = root.join("app");
    fs::create_dir_all(app.join("src")).unwrap();
    fs::write(
        app.join("syla.toml"),
        r#"[package]
name = "app"
version = "0.1.0"
edition = "2026"
entry = "src/main.syla"

[dependencies]
pkg_a = { path = "../pkg_a" }
"#,
    )
    .unwrap();
    fs::write(app.join("src").join("main.syla"), "Yield 1.\n").unwrap();

    let out = run_syla(&["pkg", "lock"], &app);
    assert!(!out.status.success(), "a circular graph must be rejected");
    let text = combined(&out);
    assert!(
        text.contains("Circular dependency"),
        "expected a circular-dependency diagnostic, got:\n{}",
        text
    );
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn unsatisfied_version_constraint_is_rejected() {
    let root = work_dir("versions");
    write_core_math(&root);
    write_app(
        &root,
        "core_math = { path = \"../core_math\", version = \"^0.4.0\" }",
    );
    let app = root.join("app");
    let out = run_syla(&["pkg", "lock"], &app);
    assert!(!out.status.success(), "unsatisfied constraint must fail");
    let text = combined(&out);
    assert!(
        text.contains("core_math") && text.contains("^0.4.0") && text.contains("0.3.0"),
        "diagnostic must name the package, constraint and found version, got:\n{}",
        text
    );
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn lockfile_integrity_mismatch_is_detected_after_a_dependency_changes() {
    let root = work_dir("tamper");
    write_core_math(&root);
    write_text_fmt(&root);
    write_app(
        &root,
        "text_fmt = { path = \"../text_fmt\", version = \"^0.1.0\" }\ncore_math = { path = \"../core_math\", version = \"^0.3.0\" }",
    );
    let app = root.join("app");
    assert!(run_syla(&["pkg", "lock"], &app).status.success());
    assert!(run_syla(&["pkg", "audit"], &app).status.success());

    // Change the dependency without re-locking: the recorded digest no longer
    // describes what would be compiled, which must be reported, not ignored.
    let dep_lib = root.join("core_math").join("src").join("lib.syla");
    let mut src = fs::read_to_string(&dep_lib).unwrap();
    src.push_str("\npublic fn extra() -> Integer {\n    return 99.\n}\n");
    fs::write(&dep_lib, src).unwrap();

    let audit = run_syla(&["pkg", "audit"], &app);
    assert!(
        !audit.status.success(),
        "audit must report integrity mismatch, but it succeeded:\n{}",
        combined(&audit)
    );
    let text = combined(&audit);
    assert!(
        text.contains("integrity mismatch") && text.contains("core_math"),
        "expected an integrity-mismatch diagnostic naming the package, got:\n{}",
        text
    );

    let _ = fs::remove_dir_all(&root);
}
