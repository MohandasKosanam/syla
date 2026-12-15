//! SYLA-004 Phase 6: explicit WebAssembly execution profiles.
//!
//! Concurrent programs are refused by default instead of silently running
//! sequentially. The deterministic single-threaded profile is selectable and its
//! restrictions are observable (inline task bodies, empty receive traps).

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
    let dir = std::env::temp_dir().join(format!("wasm_prof_{}_{}_{}", tag, std::process::id(), nanos));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("create work dir");
    dir
}

fn write_program(dir: &Path, name: &str, src: &str) -> PathBuf {
    let path = dir.join(name);
    fs::write(&path, src).expect("write program");
    path
}

fn build(path: &Path, out: &Path, extra: &[&str]) -> Output {
    let mut args = vec![
        "build".to_string(),
        path.to_str().unwrap().to_string(),
        "--target".to_string(),
        "wasm".to_string(),
        "-o".to_string(),
        out.to_str().unwrap().to_string(),
    ];
    args.extend(extra.iter().map(|s| s.to_string()));
    Command::new(syla_bin())
        .args(&args)
        .output()
        .expect("spawn wasm build")
}

fn run_wasm(wasm: &Path) -> Output {
    let host_js = r#"
const fs = require('fs');
const bin = fs.readFileSync(process.argv[1]);
let mem;
const fmtF64 = v => Number.isInteger(v) ? v.toFixed(1) : String(v);
WebAssembly.instantiate(bin, {
  env: {
    syla_yield_i64: v => console.log(v.toString()),
    syla_yield_f64: v => console.log(fmtF64(v)),
    syla_yield_bool: v => console.log(v !== 0 ? 'true' : 'false'),
    syla_yield_str: (p, l) => console.log(Buffer.from(mem.buffer, p, l).toString('utf8')),
  }
}).then(res => {
  mem = res.instance.exports.memory;
  res.instance.exports._start();
}).catch(err => {
  console.error(err);
  process.exit(1);
});
"#;
    Command::new("node")
        .arg("-e")
        .arg(host_js)
        .arg(wasm)
        .output()
        .expect("run wasm in node")
}

fn out_lines(out: &Output) -> Vec<String> {
    assert!(
        out.status.success(),
        "wasm execution failed:\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout)
        .replace("\r\n", "\n")
        .lines()
        .map(|l| l.trim().to_string())
        .collect()
}

const TASK_PROGRAM: &str = r#"Edition 2026.

let channel = Channel::new().
let worker = spawn {
    let mut sum = 0.
    For i from 1 to 100 inclusive do:
        sum += i.
    End.
    channel.send(sum).
    return sum.
}.
Yield channel.recv().
Yield await worker.
"#;

#[test]
fn sequential_wasm_execution_needs_no_profile() {
    let dir = work_dir("seq");
    let path = write_program(
        &dir,
        "seq.syla",
        "Edition 2026.\nYield 6 * 7.\nYield \"ok\".\n",
    );
    let wasm = dir.join("seq.wasm");
    let built = build(&path, &wasm, &[]);
    assert!(
        built.status.success(),
        "sequential wasm build failed: {}",
        String::from_utf8_lossy(&built.stderr)
    );
    assert!(wasm.exists());
    assert_eq!(out_lines(&run_wasm(&wasm)), vec!["42", "ok"]);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn concurrent_program_is_refused_by_default() {
    let dir = work_dir("refuse");
    let path = write_program(&dir, "tasks.syla", TASK_PROGRAM);
    let wasm = dir.join("tasks.wasm");
    let built = build(&path, &wasm, &[]);
    assert!(
        !built.status.success(),
        "expected a refusal, got success:\n{}",
        String::from_utf8_lossy(&built.stderr)
    );
    let stderr = String::from_utf8_lossy(&built.stderr).to_string();
    assert!(stderr.contains("E0412"), "got: {}", stderr);
    assert!(
        stderr.contains("single-threaded") && stderr.contains("no"),
        "diagnostic must explain the profile choice, got: {}",
        stderr
    );
    assert!(!wasm.exists(), "a refused build must not leave an artifact");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn explicit_single_threaded_profile_executes_tasks_inline() {
    let dir = work_dir("inline");
    let path = write_program(&dir, "tasks.syla", TASK_PROGRAM);
    let wasm = dir.join("tasks.wasm");
    let built = build(&path, &wasm, &["--execution-profile", "single-threaded"]);
    assert!(
        built.status.success(),
        "profile build failed: {}",
        String::from_utf8_lossy(&built.stderr)
    );
    let note = String::from_utf8_lossy(&built.stderr).to_string();
    assert!(
        note.contains("single-threaded") && note.contains("inline"),
        "expected the profile note, got: {}",
        note
    );
    // The spawned body runs to completion before `spawn` returns, so the message
    // is already queued when `recv` runs. Both values are independently derived.
    assert_eq!(out_lines(&run_wasm(&wasm)), vec!["5050", "5050"]);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn concurrent_profile_is_refused_on_webassembly() {
    let dir = work_dir("concurrent");
    let path = write_program(&dir, "tasks.syla", TASK_PROGRAM);
    let built = build(
        &path,
        &dir.join("tasks.wasm"),
        &["--execution-profile", "concurrent"],
    );
    assert!(!built.status.success(), "concurrent wasm must be refused");
    let stderr = String::from_utf8_lossy(&built.stderr).to_string();
    assert!(stderr.contains("E0412"), "got: {}", stderr);
    assert!(
        stderr.contains("not supported on WebAssembly"),
        "got: {}",
        stderr
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn empty_channel_receive_traps_in_the_single_threaded_profile() {
    let dir = work_dir("empty_recv");
    let path = write_program(
        &dir,
        "empty.syla",
        "Edition 2026.\nlet channel = Channel::new().\nYield channel.recv().\n",
    );
    let wasm = dir.join("empty.wasm");
    let built = build(&path, &wasm, &["--execution-profile", "single-threaded"]);
    assert!(
        built.status.success(),
        "profile build failed: {}",
        String::from_utf8_lossy(&built.stderr)
    );
    let out = run_wasm(&wasm);
    assert!(
        !out.status.success(),
        "an empty receive must trap rather than read stale memory"
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn execution_profile_flag_applies_only_to_wasm_targets() {
    let dir = work_dir("native_flag");
    let path = write_program(
        &dir,
        "plain.syla",
        "Edition 2026.\nYield 1 + 1.\n",
    );
    let exe = dir.join(if cfg!(windows) { "plain.exe" } else { "plain" });
    let out = Command::new(syla_bin())
        .args([
            "build",
            path.to_str().unwrap(),
            "--target",
            "native",
            "--execution-profile",
            "single-threaded",
            "-o",
            exe.to_str().unwrap(),
        ])
        .output()
        .expect("native build");
    assert!(!out.status.success());
    let stderr = String::from_utf8_lossy(&out.stderr).to_string();
    assert!(
        stderr.contains("applies only to the `wasm` and `wat` targets"),
        "got: {}",
        stderr
    );
    let _ = fs::remove_dir_all(&dir);
}
