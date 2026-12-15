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

fn run_all_backends(source: &str, name: &str) -> (Vec<String>, Vec<String>, Option<Vec<String>>, Vec<String>) {
    let dir = temp_dir(&format!("syla_reactive_{}", name));
    let prog = dir.join("main.syla");
    fs::write(&prog, source).expect("write program");

    let vm_out = Command::new(syla_bin())
        .args(["run", prog.to_str().unwrap()])
        .output()
        .expect("vm");
    assert!(
        vm_out.status.success(),
        "vm failed: {}",
        String::from_utf8_lossy(&vm_out.stderr)
    );
    let vm_lines = lines(String::from_utf8_lossy(&vm_out.stdout).replace("\r\n", "\n").trim());

    let nat_exe = dir.join(if cfg!(windows) { "app_nat.exe" } else { "app_nat" });
    let nat_b = Command::new(syla_bin())
        .args(["build", prog.to_str().unwrap(), "--target", "native", "-o", nat_exe.to_str().unwrap()])
        .output()
        .expect("build native");
    assert!(nat_b.status.success(), "native build failed: {}", String::from_utf8_lossy(&nat_b.stderr));
    let nat_r = Command::new(&nat_exe).output().expect("run native");
    assert!(nat_r.status.success(), "native run failed: {}", String::from_utf8_lossy(&nat_r.stderr));
    let nat_lines = lines(String::from_utf8_lossy(&nat_r.stdout).replace("\r\n", "\n").trim());

    let c99_exe = dir.join(if cfg!(windows) { "app_c99.exe" } else { "app_c99" });
    let c99_b = Command::new(syla_bin())
        .args(["build", prog.to_str().unwrap(), "--target", "native-c", "-o", c99_exe.to_str().unwrap()])
        .output()
        .expect("build c99");
    let c99_lines = if c99_b.status.success() {
        let c99_r = Command::new(&c99_exe).output().expect("run c99");
        assert!(c99_r.status.success(), "c99 run failed: {}", String::from_utf8_lossy(&c99_r.stderr));
        Some(lines(String::from_utf8_lossy(&c99_r.stdout).replace("\r\n", "\n").trim()))
    } else if std::env::var("SYLA_REQUIRE_CC").as_deref() == Ok("1") {
        panic!("SYLA_REQUIRE_CC=1 but C99 build failed:\n{}", String::from_utf8_lossy(&c99_b.stderr));
    } else {
        let err = String::from_utf8_lossy(&c99_b.stderr);
        assert!(err.contains("No C99 compiler found"), "unexpected C99 build failure:\n{}", err);
        None
    };

    let wasm_path = dir.join("app.wasm");
    let wasm_b = Command::new(syla_bin())
        .args(["build", prog.to_str().unwrap(), "--target", "wasm", "-o", wasm_path.to_str().unwrap()])
        .output()
        .expect("build wasm");
    assert!(wasm_b.status.success(), "wasm build failed: {}", String::from_utf8_lossy(&wasm_b.stderr));
    let runner_js = dir.join("run.cjs");
    fs::write(
        &runner_js,
        r#"
const fs = require('fs');
const bytes = fs.readFileSync(process.argv[2]);
let mem = null;
const dec = new TextDecoder('utf-8');
const env = {
  syla_yield_i64: (v) => console.log(String(v)),
  syla_yield_f64: (v) => console.log(Number.isInteger(v) ? v.toFixed(1) : String(v)),
  syla_yield_bool: (v) => console.log(v !== 0 ? 'true' : 'false'),
  syla_yield_str: (ptr, len) => {
    const view = new Uint8Array(mem.buffer, ptr, len);
    console.log(dec.decode(view));
  },
};
WebAssembly.instantiate(bytes, { env }).then(({ instance }) => {
  mem = instance.exports.memory;
  instance.exports._start();
}).catch((err) => {
  console.error(String(err));
  process.exit(1);
});
"#,
    )
    .expect("write runner");
    let wasm_r = Command::new("node")
        .args([runner_js.to_str().unwrap(), wasm_path.to_str().unwrap()])
        .output()
        .expect("run node");
    assert!(wasm_r.status.success(), "wasm run failed: {}", String::from_utf8_lossy(&wasm_r.stderr));
    let wasm_lines = lines(String::from_utf8_lossy(&wasm_r.stdout).replace("\r\n", "\n").trim());

    let _ = fs::remove_dir_all(&dir);
    (vm_lines, nat_lines, c99_lines, wasm_lines)
}

fn assert_all_backends_fail(source: &str, name: &str) {
    let dir = temp_dir(&format!("syla_reactive_fail_{}", name));
    let prog = dir.join("main.syla");
    fs::write(&prog, source).expect("write program");

    let chk = Command::new(syla_bin()).args(["check", prog.to_str().unwrap()]).output().expect("check");
    assert!(chk.status.success(), "{} must typecheck cleanly before runtime failure:\n{}", name, String::from_utf8_lossy(&chk.stderr));

    let vm_out = Command::new(syla_bin()).args(["run", prog.to_str().unwrap()]).output().expect("vm");
    assert!(!vm_out.status.success(), "vm must fail cleanly on {}", name);

    let nat_exe = dir.join(if cfg!(windows) { "fail_nat.exe" } else { "fail_nat" });
    let nat_b = Command::new(syla_bin())
        .args(["build", prog.to_str().unwrap(), "--target", "native", "-o", nat_exe.to_str().unwrap()])
        .output()
        .expect("build native");
    assert!(nat_b.status.success(), "native build failed on {}:\n{}", name, String::from_utf8_lossy(&nat_b.stderr));
    let nat_r = Command::new(&nat_exe).output().expect("run native");
    assert!(!nat_r.status.success(), "native must fail cleanly on {}", name);

    let c99_exe = dir.join(if cfg!(windows) { "fail_c99.exe" } else { "fail_c99" });
    let c99_b = Command::new(syla_bin())
        .args(["build", prog.to_str().unwrap(), "--target", "native-c", "-o", c99_exe.to_str().unwrap()])
        .output()
        .expect("build c99");
    if c99_b.status.success() {
        let c99_r = Command::new(&c99_exe).output().expect("run c99");
        assert!(!c99_r.status.success(), "c99 must fail cleanly on {}", name);
    } else if std::env::var("SYLA_REQUIRE_CC").as_deref() == Ok("1") {
        panic!("SYLA_REQUIRE_CC=1 but C99 build failed:\n{}", String::from_utf8_lossy(&c99_b.stderr));
    }

    let wasm_path = dir.join("fail.wasm");
    let wasm_b = Command::new(syla_bin())
        .args(["build", prog.to_str().unwrap(), "--target", "wasm", "-o", wasm_path.to_str().unwrap()])
        .output()
        .expect("build wasm");
    assert!(wasm_b.status.success());
    let runner_js = dir.join("run.cjs");
    fs::write(
        &runner_js,
        r#"
const fs = require('fs');
const bytes = fs.readFileSync(process.argv[2]);
let mem = null;
const dec = new TextDecoder('utf-8');
const env = {
  syla_yield_i64: () => {},
  syla_yield_f64: () => {},
  syla_yield_bool: () => {},
  syla_yield_str: () => {},
};
WebAssembly.instantiate(bytes, { env }).then(({ instance }) => {
  mem = instance.exports.memory;
  instance.exports._start();
}).catch(() => process.exit(1));
"#,
    )
    .expect("write runner");
    let wasm_r = Command::new("node").args([runner_js.to_str().unwrap(), wasm_path.to_str().unwrap()]).output().expect("run node");
    assert!(!wasm_r.status.success(), "wasm must fail cleanly on {}", name);

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn generic_dynamic_signals_diamond_rewire_and_four_backend_parity() {
    let src = r#"Edition 2026.
Record Pair { a: Integer, b: String }
Choice Tag { One(Integer), Two(String) }

Let mutable flag be reactive::cell(true).
Let mutable left be reactive::cell("L1").
Let mutable right be reactive::cell("R1").
Let mutable branch_evals be [0].

Let branch be reactive::computed(|| {
    branch_evals.push(branch_evals.len()).
    If reactive::get(flag) {
        return reactive::get(left).
    } Else {
        return reactive::get(right).
    }
}).

Yield reactive::get(branch).
Yield branch_evals.len() - 1.

# Updating unused branch right while flag==true must not mark branch dirty!
reactive::set(Mutably borrow right, "R2").
Yield reactive::get(branch).
Yield branch_evals.len() - 1.

# Switch branch to right -> reads "R2", then stops tracking left
reactive::set(Mutably borrow flag, false).
Yield reactive::get(branch).
Yield branch_evals.len() - 1.

reactive::set(Mutably borrow left, "L99").
Yield reactive::get(branch).
Yield branch_evals.len() - 1.

reactive::set(Mutably borrow right, "R3").
Yield reactive::get(branch).
Yield branch_evals.len() - 1.

# Diamond propagation must be glitch-free: joiner evaluates once per invalidation
Let mutable root be reactive::cell(3).
Let d1 be reactive::derive(root, |x| x + 1).
Let d2 be reactive::derive(root, |x| x * 10).
Let mutable diamond_evals be [0].
Let joiner be reactive::computed(|| {
    diamond_evals.push(diamond_evals.len()).
    return reactive::get(d1) + reactive::get(d2).
}).
Yield reactive::get(joiner).
Yield diamond_evals.len() - 1.
reactive::set(Mutably borrow root, 5).
Yield reactive::get(joiner).
Yield diamond_evals.len() - 1.

# Generic Record, Choice, Float, and List signals
Let mutable float_sig be reactive::cell(1.5).
Let float_scaled be reactive::derive(float_sig, |f| f * 2.0).
Yield reactive::get(float_scaled).
reactive::set(Mutably borrow float_sig, 4.0).
Yield reactive::get(float_scaled).

Let mutable rec_sig be reactive::cell(Pair { a: 7, b: "ok" }).
Let rec_tag be reactive::derive(rec_sig, |p| p.b).
Yield reactive::get(rec_tag).

Let mutable ch_sig be reactive::cell(Tag::One(9)).
Yield reactive::get(ch_sig).
"#;
    let (vm, nat, c99, wasm) = run_all_backends(src, "parity");
    let expected = vec![
        "L1", "1",
        "L1", "1",
        "R2", "2",
        "R2", "2",
        "R3", "3",
        "34", "1",
        "56", "2",
        "3.0", "8.0",
        "ok",
        "One(9)",
    ];
    assert_eq!(vm, expected);
    assert_eq!(nat, expected);
    assert_eq!(wasm, expected);
    if let Some(c99_l) = c99 {
        assert_eq!(c99_l, expected);
    }
}

#[test]
fn reactive_cycle_and_dispose_fail_cleanly_across_all_backends() {
    let cycle_src = r#"Edition 2026.
Let mutable trigger be reactive::cell(false).
Let mutable holder be [reactive::cell(0)].
Let cyc be reactive::computed(|| {
    If reactive::get(trigger) {
        Let self_sig be holder[0].
        return reactive::get(self_sig) + 1.
    } Else {
        return 0.
    }
}).
holder[0] = cyc.
reactive::set(Mutably borrow trigger, true).
Yield reactive::get(holder[0]).
"#;
    assert_all_backends_fail(cycle_src, "cycle");

    let dispose_get_src = r#"Edition 2026.
Let mutable s be reactive::cell(10).
reactive::dispose(Mutably borrow s).
Yield reactive::get(s).
"#;
    assert_all_backends_fail(dispose_get_src, "dispose_get");

    let dispose_set_src = r#"Edition 2026.
Let mutable s be reactive::cell(10).
reactive::dispose(Mutably borrow s).
reactive::set(Mutably borrow s, 20).
"#;
    assert_all_backends_fail(dispose_set_src, "dispose_set");
}

/// Parallel tests must never share a temporary directory. On macOS CI a
/// coarse clock made two tests derive the same `pid + nanos` directory, so
/// one test's `main.syla` overwrote the other's and a sibling's output
/// appeared in `dependency_chain_propagates_in_order`.
#[test]
fn parallel_temp_dirs_are_unique() {
    use std::collections::HashSet;
    use std::sync::{Arc, Mutex};
    let seen = Arc::new(Mutex::new(HashSet::new()));
    let mut handles = Vec::new();
    for _ in 0..8 {
        let seen = Arc::clone(&seen);
        handles.push(std::thread::spawn(move || {
            let mut local = Vec::new();
            for _ in 0..50 {
                local.push(temp_dir("syla_reactive_unique"));
            }
            seen.lock().unwrap().extend(local);
        }));
    }
    for h in handles {
        h.join().unwrap();
    }
    let count = seen.lock().unwrap().len();
    assert_eq!(count, 8 * 50, "temp_dir returned duplicate paths under parallel calls");
    for d in seen.lock().unwrap().iter() {
        let _ = fs::remove_dir_all(d);
    }
}

/// Two different programs that share the same entry file name (`main.syla`)
/// must keep their own output when run concurrently through the CLI and the
/// shared incremental cache.
#[test]
fn concurrent_same_named_programs_keep_their_own_output() {
    let dir_a = temp_dir("syla_reactive_iso_a");
    let dir_b = temp_dir("syla_reactive_iso_b");
    let prog_a = dir_a.join("main.syla");
    let prog_b = dir_b.join("main.syla");
    let src_a = "Edition 2026.
Let mutable n be reactive::cell(1).
Let d be reactive::derive(n, |x| x + 1).
Yield reactive::get(d).
reactive::set(Mutably borrow n, 2).
Yield reactive::get(d).
reactive::set(Mutably borrow n, 2).
Yield reactive::get(d).
";
    let src_b = "Edition 2026.
Let mutable base be reactive::cell(1).
Let plus be reactive::derive(base, |x| x + 1).
Let scaled be reactive::derive(plus, |y| y * 10).
Yield reactive::get(scaled).
reactive::set(Mutably borrow base, 4).
Yield reactive::get(scaled).
";
    fs::write(&prog_a, src_a).expect("write a");
    fs::write(&prog_b, src_b).expect("write b");
    for round in 0..6 {
        let child_a = Command::new(syla_bin())
            .args(["run", prog_a.to_str().unwrap()])
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .expect("spawn a");
        let child_b = Command::new(syla_bin())
            .args(["run", prog_b.to_str().unwrap()])
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .expect("spawn b");
        let out_a = child_a.wait_with_output().expect("wait a");
        let out_b = child_b.wait_with_output().expect("wait b");
        assert!(out_a.status.success(), "a failed: {}", String::from_utf8_lossy(&out_a.stderr));
        assert!(out_b.status.success(), "b failed: {}", String::from_utf8_lossy(&out_b.stderr));
        let a_lines = lines(String::from_utf8_lossy(&out_a.stdout).trim());
        let b_lines = lines(String::from_utf8_lossy(&out_b.stdout).trim());
        assert_eq!(a_lines, vec!["2", "3", "3"], "round {} program a", round);
        assert_eq!(b_lines, vec!["20", "50"], "round {} program b", round);
    }
    let _ = fs::remove_dir_all(&dir_a);
    let _ = fs::remove_dir_all(&dir_b);
}
