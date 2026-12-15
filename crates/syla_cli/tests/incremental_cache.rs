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

fn build_with_trace(
    dir: &std::path::Path,
    entry: &str,
    out_file: &str,
    extra: &[&str],
) -> (bool, String, String) {
    let mut args = vec!["build", entry, "-o", out_file];
    args.extend_from_slice(extra);
    let out = Command::new(syla_bin())
        .current_dir(dir)
        .env("SYLA_CACHE_TRACE", "1")
        .args(&args)
        .output()
        .expect("syla build");
    (
        out.status.success(),
        String::from_utf8_lossy(&out.stdout).to_string(),
        String::from_utf8_lossy(&out.stderr).to_string(),
    )
}

fn check_with_trace(dir: &std::path::Path, entry: &str) -> (bool, String, String) {
    let out = Command::new(syla_bin())
        .current_dir(dir)
        .env("SYLA_CACHE_TRACE", "1")
        .args(["check", entry])
        .output()
        .expect("syla check");
    (
        out.status.success(),
        String::from_utf8_lossy(&out.stdout).to_string(),
        String::from_utf8_lossy(&out.stderr).to_string(),
    )
}

fn parse_summary_counts(stderr: &str) -> Option<(usize, usize, usize, usize)> {
    for line in stderr.lines() {
        if let Some(rest) = line.strip_prefix("[cache] summary ") {
            let mut ph = None;
            let mut pm = None;
            let mut ih = None;
            let mut im = None;
            for part in rest.split_whitespace() {
                if let Some(v) = part.strip_prefix("parsed_hits=") {
                    ph = v.parse().ok();
                } else if let Some(v) = part.strip_prefix("parsed_misses=") {
                    pm = v.parse().ok();
                } else if let Some(v) = part.strip_prefix("ir_hits=") {
                    ih = v.parse().ok();
                } else if let Some(v) = part.strip_prefix("ir_misses=") {
                    im = v.parse().ok();
                }
            }
            return Some((ph?, pm?, ih?, im?));
        }
    }
    None
}

#[test]
fn transitive_invalidation_exact_hit_miss_counts_and_sibling_reuse() {
    let dir = temp_dir("syla_transitive_inc");
    fs::write(
        dir.join("syla.toml"),
        "[package]\nname = \"trans_inc\"\nversion = \"0.1.0\"\nedition = \"2026\"\nentry = \"a.syla\"\n\n[paths]\nmodule_paths = [\".\"]\n\n[capabilities]\nallow = [\"Console\"]\ndeny = []\n",
    )
    .unwrap();
    fs::write(
        dir.join("d.syla"),
        "Edition 2026.\npublic fn base_d() -> Integer { return 10. }\n",
    )
    .unwrap();
    fs::write(
        dir.join("b.syla"),
        "Edition 2026.\nUse module d.\npublic fn from_b() -> Integer { return base_d() + 2. }\n",
    )
    .unwrap();
    fs::write(
        dir.join("c_imp.syla"),
        "Edition 2026.\npublic fn from_c() -> Integer { return 30. }\n",
    )
    .unwrap();
    fs::write(
        dir.join("a.syla"),
        "Edition 2026.\nUse module b.\nUse module c_imp.\nYield from_b() + from_c().\n",
    )
    .unwrap();
    fs::write(dir.join("sibling.syla"), "Edition 2026.\nYield 777.\n").unwrap();

    // 1. Cold build of A -> B -> D and A -> C_imp (4 modules) + independent sibling
    let (ok, out_a1, err_a1) = build_with_trace(&dir, "a.syla", "a.wasm", &["--target", "wasm"]);
    assert!(ok, "{}{}", out_a1, err_a1);
    assert!(!out_a1.contains("cached"), "cold build must miss: {}", out_a1);
    assert_eq!(parse_summary_counts(&err_a1), Some((0, 4, 0, 1)), "{}", err_a1);

    let (ok, out_s1, err_s1) =
        build_with_trace(&dir, "sibling.syla", "sib.wasm", &["--target", "wasm"]);
    assert!(ok, "{}{}", out_s1, err_s1);
    assert!(!out_s1.contains("cached"));
    assert_eq!(parse_summary_counts(&err_s1), Some((0, 1, 0, 1)), "{}", err_s1);

    // 2. Warm `syla check` and warm `syla build` hit every module & artifact
    let (ok, _, err_chk) = check_with_trace(&dir, "a.syla");
    assert!(ok, "{}", err_chk);
    assert_eq!(parse_summary_counts(&err_chk), Some((4, 0, 1, 0)), "{}", err_chk);

    let (ok, out_a2, err_a2) = build_with_trace(&dir, "a.syla", "a.wasm", &["--target", "wasm"]);
    assert!(ok, "{}{}", out_a2, err_a2);
    assert!(out_a2.contains("cached"), "warm build should hit: {}", out_a2);
    assert!(err_a2.contains("[cache] build_hit"), "{}", err_a2);

    // 3. Edit independent sibling -> A -> B -> D must STILL hit BuildCache!
    fs::write(dir.join("sibling.syla"), "Edition 2026.\nYield 888.\n").unwrap();
    let (ok, out_a3, err_a3) = build_with_trace(&dir, "a.syla", "a.wasm", &["--target", "wasm"]);
    assert!(ok, "{}{}", out_a3, err_a3);
    assert!(
        out_a3.contains("cached"),
        "independent sibling edit must NOT invalidate A: {}\n{}",
        out_a3,
        err_a3
    );

    // Rebuild sibling so sibling is warm again
    let (ok, out_s2, err_s2) =
        build_with_trace(&dir, "sibling.syla", "sib.wasm", &["--target", "wasm"]);
    assert!(ok, "{}{}", out_s2, err_s2);
    assert!(!out_s2.contains("cached"));

    // 4. Edit transitive leaf D -> invalidates D and transitive dependents B, A,
    // while imported sibling C_imp is reused (parsed hit) and independent sibling stays 100% cached!
    fs::write(
        dir.join("d.syla"),
        "Edition 2026.\npublic fn base_d() -> Integer { return 50. }\n",
    )
    .unwrap();
    let (ok, out_s3, err_s3) =
        build_with_trace(&dir, "sibling.syla", "sib.wasm", &["--target", "wasm"]);
    assert!(ok, "{}{}", out_s3, err_s3);
    assert!(
        out_s3.contains("cached"),
        "editing D must NOT invalidate independent sibling: {}\n{}",
        out_s3,
        err_s3
    );

    let (ok, out_a4, err_a4) = build_with_trace(&dir, "a.syla", "a.wasm", &["--target", "wasm"]);
    assert!(ok, "{}{}", out_a4, err_a4);
    assert!(
        !out_a4.contains("cached"),
        "editing transitive leaf D must invalidate A: {}\n{}",
        out_a4,
        err_a4
    );
    assert_eq!(
        parse_summary_counts(&err_a4),
        Some((3, 1, 0, 1)),
        "Expected 3 parsed hits (a, b, c_imp), 1 parsed miss (d), 1 IR miss (a):\n{}",
        err_a4
    );
    assert!(err_a4.contains("[cache] parsed hit=c_imp.syla"), "{}", err_a4);
    assert!(err_a4.contains("[cache] parsed miss=d.syla"), "{}", err_a4);

    // Verify updated output via C target / VM run
    let run_a = Command::new(syla_bin())
        .current_dir(&dir)
        .args(["run", "a.syla"])
        .output()
        .unwrap();
    assert!(run_a.status.success());
    assert_eq!(String::from_utf8_lossy(&run_a.stdout).trim(), "82");

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn manifest_policy_edition_and_search_path_shadowing_invalidate_cache() {
    let dir = temp_dir("syla_policy_shadow_inc");
    let src_dir = dir.join("src");
    let lib_dir = dir.join("lib");
    fs::create_dir_all(&src_dir).unwrap();
    fs::create_dir_all(&lib_dir).unwrap();

    fs::write(
        dir.join("syla.toml"),
        "[package]\nname = \"pol\"\nversion = \"0.1.0\"\nedition = \"2026\"\nentry = \"src/main.syla\"\n\n[paths]\nmodule_paths = [\"src\", \"lib\"]\n\n[capabilities]\nallow = [\"Console\", \"FileRead\"]\ndeny = []\n",
    )
    .unwrap();
    fs::write(
        lib_dir.join("helper.syla"),
        "Edition 2026.\npublic fn tag() -> Integer { return 11. }\n",
    )
    .unwrap();
    fs::write(
        src_dir.join("main.syla"),
        "Edition 2026.\nRequire capability FileRead.\nUse module helper.\nYield tag().\n",
    )
    .unwrap();

    let (ok, out1, err1) =
        build_with_trace(&dir, "src/main.syla", "out.wasm", &["--target", "wasm"]);
    assert!(ok, "{}{}", out1, err1);

    // 1. Higher-priority search path shadowing: adding `src/helper.syla` shadows `lib/helper.syla`
    fs::write(
        src_dir.join("helper.syla"),
        "Edition 2026.\npublic fn tag() -> Integer { return 99. }\n",
    )
    .unwrap();
    let (ok, out2, err2) =
        build_with_trace(&dir, "src/main.syla", "out.wasm", &["--target", "wasm"]);
    assert!(ok, "{}{}", out2, err2);
    assert!(!out2.contains("cached"), "search-path shadow must invalidate cache");
    let run2 = Command::new(syla_bin())
        .current_dir(&dir)
        .args(["run", "src/main.syla"])
        .output()
        .unwrap();
    assert_eq!(String::from_utf8_lossy(&run2.stdout).trim(), "99");

    // 2. Policy change in syla.toml (denying FileRead) must invalidate cached check/build
    fs::write(
        dir.join("syla.toml"),
        "[package]\nname = \"pol\"\nversion = \"0.1.0\"\nedition = \"2026\"\nentry = \"src/main.syla\"\n\n[paths]\nmodule_paths = [\"src\", \"lib\"]\n\n[capabilities]\nallow = [\"Console\"]\ndeny = [\"FileRead\"]\n",
    )
    .unwrap();
    let (ok_chk, out_chk, err_chk) = check_with_trace(&dir, "src/main.syla");
    assert!(!ok_chk, "policy denial must fail check, not serve stale IR cache");
    assert!(
        format!("{}{}", out_chk, err_chk).contains("E0403"),
        "{}{}",
        out_chk,
        err_chk
    );
    let (ok_b, _, err_b) =
        build_with_trace(&dir, "src/main.syla", "out.wasm", &["--target", "wasm"]);
    assert!(!ok_b, "policy denial must fail build, not serve cached wasm");
    assert!(err_b.contains("E0403"), "{}", err_b);

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn corrupted_module_parsed_and_ir_caches_and_bad_meta_recover_cleanly() {
    let dir = temp_dir("syla_corrupt_mod_cache");
    fs::write(
        dir.join("helper.syla"),
        "Edition 2026.\npublic fn h() -> Integer { return 21. }\n",
    )
    .unwrap();
    fs::write(
        dir.join("main.syla"),
        "Edition 2026.\nUse module helper.\nYield h() * 2.\n",
    )
    .unwrap();

    // Warm up parsed, IR, and wasm build cache
    let (ok, out1, err1) = build_with_trace(&dir, "main.syla", "main.wasm", &["--target", "wasm"]);
    assert!(ok, "{}{}", out1, err1);
    let (ok, _, _) = check_with_trace(&dir, "main.syla");
    assert!(ok);

    let mdir = dir.join(".syla-cache").join("modules");
    let mod_files: Vec<PathBuf> = fs::read_dir(&mdir)
        .unwrap()
        .filter_map(Result::ok)
        .map(|e| e.path())
        .collect();
    assert!(mod_files.iter().any(|p| p.extension().is_some_and(|e| e == "parsed")));
    assert!(mod_files.iter().any(|p| p.extension().is_some_and(|e| e == "ir")));

    // Corrupt every .parsed and .ir blob on disk with truncated + invalid magic/checksum bytes
    for path in &mod_files {
        if path.extension().is_some_and(|e| e == "parsed") {
            fs::write(path, b"SYLMP999\x00corrupt").unwrap();
        } else if path.extension().is_some_and(|e| e == "ir") {
            let mut bytes = fs::read(path).unwrap();
            let mid = bytes.len() / 2;
            bytes[mid] ^= 0xff;
            fs::write(path, &bytes).unwrap();
        }
    }
    // Also tamper .meta with path-traversal key
    for entry in fs::read_dir(dir.join(".syla-cache")).unwrap().flatten() {
        let p = entry.path();
        if p.extension().is_some_and(|e| e == "meta") {
            fs::write(&p, "syla-build-cache-v3\n../../etc/passwd\nwasm\n4\n0000\n").unwrap();
        }
    }

    // Check and build MUST cleanly fall back to recompile and succeed with 42!
    let (ok_chk, _, err_chk) = check_with_trace(&dir, "main.syla");
    assert!(ok_chk, "check failed after cache corruption: {}", err_chk);
    assert_eq!(parse_summary_counts(&err_chk), Some((0, 2, 0, 1)), "{}", err_chk);

    let (ok_b, out_b, err_b) =
        build_with_trace(&dir, "main.syla", "main.wasm", &["--target", "wasm"]);
    assert!(ok_b, "build failed after cache corruption: {}{}", out_b, err_b);
    assert!(!out_b.contains("cached"));

    let run_out = Command::new(syla_bin())
        .current_dir(&dir)
        .args(["run", "main.syla"])
        .output()
        .unwrap();
    assert!(run_out.status.success());
    assert_eq!(String::from_utf8_lossy(&run_out.stdout).trim(), "42");

    let _ = fs::remove_dir_all(&dir);
}
