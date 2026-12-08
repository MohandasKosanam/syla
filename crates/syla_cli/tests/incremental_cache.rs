//! SYLA-006 incremental build cache acceptance suite.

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
    let dir = std::env::temp_dir().join(format!("{}_{}_{}", prefix, std::process::id(), nanos));
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

fn exe_path(dir: &std::path::Path) -> PathBuf {
    dir.join(if cfg!(windows) { "prog.exe" } else { "prog" })
}

fn build(dir: &std::path::Path, extra: &[&str]) -> (bool, String) {
    let out = exe_path(dir).to_string_lossy().to_string();
    let mut args = vec!["build", "main.syla", "-o", out.as_str()];
    args.extend_from_slice(extra);
    let out = Command::new(syla_bin())
        .current_dir(dir)
        .args(&args)
        .output()
        .expect("build");
    (
        out.status.success(),
        format!(
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        ),
    )
}

fn run(dir: &std::path::Path) -> String {
    let out = Command::new(exe_path(dir)).current_dir(dir).output().expect("run");
    String::from_utf8_lossy(&out.stdout)
        .replace("\r\n", "\n")
        .trim()
        .to_string()
}

fn cache_files(dir: &std::path::Path) -> Vec<PathBuf> {
    let cache = dir.join(".syla-cache");
    let Ok(read) = fs::read_dir(cache) else {
        return Vec::new();
    };
    read.filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "bin"))
        .collect()
}

#[test]
fn clean_and_incremental_builds_agree() {
    let dir = temp_dir("syla_incremental_agree");
    fs::write(dir.join("main.syla"), "Edition 2026.\nYield 41 + 1.\n").unwrap();

    let (ok, log) = build(&dir, &[]);
    assert!(ok, "cold build failed: {}", log);
    assert!(!log.contains("cached"), "first build must not be cached: {}", log);
    assert_eq!(run(&dir), "42");
    assert!(!cache_files(&dir).is_empty(), "cold build should populate the cache");

    let (ok, log) = build(&dir, &[]);
    assert!(ok, "warm build failed: {}", log);
    assert!(log.contains("cached"), "second build should hit the cache: {}", log);
    assert_eq!(run(&dir), "42");
}

#[test]
fn source_change_invalidates_the_cache() {
    let dir = temp_dir("syla_incremental_change");
    fs::write(dir.join("main.syla"), "Edition 2026.\nYield 1.\n").unwrap();
    let (ok, _) = build(&dir, &[]);
    assert!(ok);
    assert_eq!(run(&dir), "1");

    fs::write(dir.join("main.syla"), "Edition 2026.\nYield 2.\n").unwrap();
    let (ok, log) = build(&dir, &[]);
    assert!(ok, "{}", log);
    assert!(!log.contains("cached"), "changed source must rebuild: {}", log);
    assert_eq!(run(&dir), "2");
}

#[test]
fn target_and_opt_are_part_of_the_key() {
    let dir = temp_dir("syla_incremental_target");
    fs::write(dir.join("main.syla"), "Edition 2026.\nYield 7.\n").unwrap();
    let (ok, _) = build(&dir, &[]);
    assert!(ok);
    let (ok, log) = build(&dir, &["--no-opt"]);
    assert!(ok, "{}", log);
    assert!(!log.contains("cached"), "different opt level must not reuse: {}", log);
    let (ok, log) = build(&dir, &["--target", "c"]);
    assert!(ok, "{}", log);
    assert!(!log.contains("cached"), "different target must not reuse: {}", log);
}

#[test]
fn corrupt_cache_is_a_miss_and_recovers() {
    let dir = temp_dir("syla_incremental_corrupt");
    fs::write(dir.join("main.syla"), "Edition 2026.\nYield 5.\n").unwrap();
    let (ok, _) = build(&dir, &[]);
    assert!(ok);
    let bins = cache_files(&dir);
    assert!(!bins.is_empty());
    fs::write(&bins[0], b"not a real artifact").unwrap();

    let (ok, log) = build(&dir, &[]);
    assert!(ok, "corrupt cache must fall back to a rebuild: {}", log);
    assert!(!log.contains("cached"), "{}", log);
    assert!(log.contains("Built"), "{}", log);
    assert_eq!(run(&dir), "5");
}

#[test]
fn deleted_module_is_not_served_from_cache() {
    let dir = temp_dir("syla_incremental_module");
    fs::write(
        dir.join("main.syla"),
        "Edition 2026.\nUse module helper.\nYield helper_value().\n",
    )
    .unwrap();
    fs::write(
        dir.join("syla.toml"),
        "[package]\nname = \"cache_module_test\"\nversion = \"0.1.0\"\nedition = \"2026\"\nentry = \"main.syla\"\n\n[paths]\nmodule_paths = [\".\"]\n",
    )
    .unwrap();
    fs::write(
        dir.join("helper.syla"),
        "Edition 2026.\nModule Helper.\n\nDefine function helper_value() returning Integer:\n    Return 11.\nEnd.\n",
    )
    .unwrap();
    let (ok, log) = build(&dir, &[]);
    assert!(ok, "{}", log);
    assert_eq!(run(&dir), "11");

    fs::remove_file(dir.join("helper.syla")).unwrap();
    let (ok, log) = build(&dir, &[]);
    assert!(!ok, "deleted module must fail the build, not reuse a cached artifact: {}", log);
}

#[test]
fn cache_can_be_disabled() {
    let dir = temp_dir("syla_incremental_disable");
    fs::write(dir.join("main.syla"), "Edition 2026.\nYield 3.\n").unwrap();
    let out_path = exe_path(&dir).to_string_lossy().to_string();
    let out = Command::new(syla_bin())
        .current_dir(&dir)
        .env("SYLA_NO_INCREMENTAL", "1")
        .args(["build", "main.syla", "-o", out_path.as_str()])
        .output()
        .expect("build");
    assert!(out.status.success());
    assert!(cache_files(&dir).is_empty(), "disabled cache must not write entries");
    assert_eq!(run(&dir), "3");
}

#[test]
fn different_entries_in_one_root_do_not_collide() {
    let dir = temp_dir("syla_incremental_entries");
    fs::write(dir.join("a.syla"), "Edition 2026.\nYield 1.\n").unwrap();
    fs::write(dir.join("b.syla"), "Edition 2026.\nYield 2.\n").unwrap();

    let out_a = dir.join(if cfg!(windows) { "a.exe" } else { "a" });
    let out_b = dir.join(if cfg!(windows) { "b.exe" } else { "b" });
    for (entry, out) in [("a.syla", &out_a), ("b.syla", &out_b)] {
        let out_str = out.to_string_lossy().to_string();
        let res = Command::new(syla_bin())
            .current_dir(&dir)
            .args(["build", entry, "-o", out_str.as_str()])
            .output()
            .expect("build");
        assert!(res.status.success(), "{}", String::from_utf8_lossy(&res.stderr));
    }
    let run_a = Command::new(&out_a).output().unwrap();
    let run_b = Command::new(&out_b).output().unwrap();
    assert_eq!(String::from_utf8_lossy(&run_a.stdout).trim(), "1");
    assert_eq!(String::from_utf8_lossy(&run_b.stdout).trim(), "2");

    // Rebuilding `a` must hit its own entry, never `b`'s artifact.
    let out_str = out_a.to_string_lossy().to_string();
    let res = Command::new(syla_bin())
        .current_dir(&dir)
        .args(["build", "a.syla", "-o", out_str.as_str()])
        .output()
        .expect("build");
    assert!(res.status.success());
    let log = format!(
        "{}{}",
        String::from_utf8_lossy(&res.stdout),
        String::from_utf8_lossy(&res.stderr)
    );
    assert!(log.contains("cached"), "same entry should hit: {}", log);
    let rerun = Command::new(&out_a).output().unwrap();
    assert_eq!(String::from_utf8_lossy(&rerun.stdout).trim(), "1");
}

#[test]
fn same_length_artifact_corruption_is_detected() {
    let dir = temp_dir("syla_incremental_same_len");
    fs::write(dir.join("main.syla"), "Edition 2026.\nYield 6.\n").unwrap();
    let (ok, _) = build(&dir, &[]);
    assert!(ok);
    let bins = cache_files(&dir);
    assert!(!bins.is_empty());
    let mut bytes = fs::read(&bins[0]).unwrap();
    assert!(bytes.len() > 4, "artifact should be non-trivial");
    // Flip one byte without changing the length: only a content digest can catch this.
    let mid = bytes.len() / 2;
    bytes[mid] ^= 0xff;
    fs::write(&bins[0], &bytes).unwrap();

    let (ok, log) = build(&dir, &[]);
    assert!(ok, "tampered cache must fall back to a rebuild: {}", log);
    assert!(!log.contains("cached"), "same-length corruption must not be served: {}", log);
    assert_eq!(run(&dir), "6");
}

#[test]
fn cache_cli_reports_and_clears_entries() {
    let dir = temp_dir("syla_incremental_cli");
    fs::write(dir.join("main.syla"), "Edition 2026.\nYield 9.\n").unwrap();
    let (ok, _) = build(&dir, &[]);
    assert!(ok);
    assert!(!cache_files(&dir).is_empty());

    let info = Command::new(syla_bin())
        .args(["cache", "info", dir.to_str().unwrap()])
        .output()
        .expect("cache info");
    assert!(info.status.success());
    let text = String::from_utf8_lossy(&info.stdout);
    assert!(text.contains("entries: 1"), "{}", text);

    let clear = Command::new(syla_bin())
        .args(["cache", "clear", dir.to_str().unwrap()])
        .output()
        .expect("cache clear");
    assert!(clear.status.success());
    assert!(cache_files(&dir).is_empty());

    // Clearing the cache must not break the next build.
    let (ok, log) = build(&dir, &[]);
    assert!(ok, "{}", log);
    assert_eq!(run(&dir), "9");
}
