//! SYLA-006 reactive signal vertical slice (VM backend).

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

fn run_vm(source: &str) -> (bool, String, String) {
    let dir = temp_dir("syla_reactive");
    let prog = dir.join("main.syla");
    fs::write(&prog, source).expect("write program");
    let out = Command::new(syla_bin())
        .args(["run", prog.to_str().unwrap()])
        .output()
        .expect("run");
    (
        out.status.success(),
        String::from_utf8_lossy(&out.stdout)
            .replace("\r\n", "\n")
            .trim()
            .to_string(),
        String::from_utf8_lossy(&out.stderr).to_string(),
    )
}

fn lines(text: &str) -> Vec<String> {
    text.lines().map(|l| l.to_string()).collect()
}

#[test]
fn derived_value_recomputes_without_explicit_refresh() {
    let (ok, stdout, stderr) = run_vm(
        "Edition 2026.\n\
         Let mutable counter be reactive::cell(10).\n\
         Let doubled be reactive::derive(counter, |x| x * 2).\n\
         Yield reactive::get(doubled).\n\
         reactive::set(Mutably borrow counter, 7).\n\
         Yield reactive::get(doubled).\n\
         Yield reactive::get(counter).\n",
    );
    assert!(ok, "vm run failed: {}", stderr);
    assert_eq!(lines(&stdout), vec!["20", "14", "7"]);
}

#[test]
fn dependency_chain_propagates_in_order() {
    let (ok, stdout, stderr) = run_vm(
        "Edition 2026.\n\
         Let mutable base be reactive::cell(1).\n\
         Let plus be reactive::derive(base, |x| x + 1).\n\
         Let scaled be reactive::derive(plus, |y| y * 10).\n\
         Yield reactive::get(scaled).\n\
         reactive::set(Mutably borrow base, 4).\n\
         Yield reactive::get(scaled).\n",
    );
    assert!(ok, "vm run failed: {}", stderr);
    assert_eq!(lines(&stdout), vec!["20", "50"]);
}

#[test]
fn two_derivations_from_one_source_both_update() {
    let (ok, stdout, stderr) = run_vm(
        "Edition 2026.\n\
         Let mutable n be reactive::cell(3).\n\
         Let a be reactive::derive(n, |x| x + 100).\n\
         Let b be reactive::derive(n, |x| x * x).\n\
         Yield reactive::get(a).\n\
         Yield reactive::get(b).\n\
         reactive::set(Mutably borrow n, 5).\n\
         Yield reactive::get(a).\n\
         Yield reactive::get(b).\n",
    );
    assert!(ok, "vm run failed: {}", stderr);
    assert_eq!(lines(&stdout), vec!["103", "9", "105", "25"]);
}

#[test]
fn duplicate_set_recomputes_consistently() {
    let (ok, stdout, stderr) = run_vm(
        "Edition 2026.\n\
         Let mutable n be reactive::cell(1).\n\
         Let d be reactive::derive(n, |x| x + 1).\n\
         Yield reactive::get(d).\n\
         reactive::set(Mutably borrow n, 2).\n\
         Yield reactive::get(d).\n\
         reactive::set(Mutably borrow n, 2).\n\
         Yield reactive::get(d).\n",
    );
    assert!(ok, "vm run failed: {}", stderr);
    assert_eq!(lines(&stdout), vec!["2", "3", "3"]);
}

#[test]
fn signal_capture_in_spawn_is_rejected() {
    let dir = temp_dir("syla_reactive_spawn");
    let prog = dir.join("main.syla");
    fs::write(
        &prog,
        "Edition 2026.\n\
         Let s be reactive::cell(1).\n\
         Let t be spawn { Yield reactive::get(s). return 0. }.\n\
         Yield await t.\n",
    )
    .expect("write");
    let out = Command::new(syla_bin())
        .args(["check", prog.to_str().unwrap()])
        .output()
        .expect("check");
    assert!(!out.status.success(), "capturing a signal in spawn must be rejected");
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("E0308") || err.contains("Reactive signal"), "got:\n{}", err);
}

#[test]
fn non_vm_backends_fail_explicitly() {
    let dir = temp_dir("syla_reactive_native");
    let prog = dir.join("main.syla");
    fs::write(
        &prog,
        "Edition 2026.\n\
         Let s be reactive::cell(1).\n\
         Yield reactive::get(s).\n",
    )
    .expect("write");
    let exe = dir.join(if cfg!(windows) { "reactive.exe" } else { "reactive" });
    let build = Command::new(syla_bin())
        .args(["build", prog.to_str().unwrap(), "--target", "native", "-o", exe.to_str().unwrap()])
        .output()
        .expect("build");
    assert!(
        build.status.success(),
        "native build should compile but the runtime must reject reactive calls: {}",
        String::from_utf8_lossy(&build.stderr)
    );
    let run = Command::new(&exe).output().expect("run");
    assert!(!run.status.success(), "native must not fabricate reactive values");
}
