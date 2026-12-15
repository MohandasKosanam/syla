//! SYLA-002 Phase 4: explicit console input model.
//!
//! `sys::read_line_opt(prompt)` distinguishes end of input (`None`) from an
//! empty line (`Some("")`), so a program can consume a stream until EOF without
//! guessing. This suite executes the same program on the VM, a native binary,
//! a C99 binary and a WASM module, and checks capability denial separately.

use std::fs;
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Output, Stdio};
use std::time::{SystemTime, UNIX_EPOCH};

use syla_codegen::c99;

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
    let dir = std::env::temp_dir().join(format!("{}_{}_{}", tag, std::process::id(), nanos));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("create work dir");
    dir
}

fn lines(raw: &[u8]) -> Vec<String> {
    String::from_utf8_lossy(raw)
        .lines()
        .map(|l| l.trim_end_matches('\r').to_string())
        .collect()
}

const PROGRAM: &str = r#"Edition 2026.
Require capability Console.
Use module std::sys.
Use module std::text.

Let mutable total be 0.
Let mutable count be 0.
Let mutable done be false.
While not done do:
    let maybe = sys::read_line_opt("").
    match maybe {
        Some(line) => {
            let n = text::parse_int(line).unwrap_or(-1).
            if n < 0 {
                Yield "skip:" + line.
            } else {
                total = total + n.
            }
            count = count + 1.
        }
        None => { done = true. }
    }
End.
Yield "count:" + to_string(count).
Yield "total:" + to_string(total).
"#;

const INPUT: &str = "4\n6\nnope\n";

fn expected() -> Vec<String> {
    // Three lines are consumed (4, 6, nope); "nope" fails validation and is
    // reported, 4 + 6 = 10, and EOF ends the loop.
    vec![
        "skip:nope".to_string(),
        "count:3".to_string(),
        "total:10".to_string(),
    ]
}

fn run_with_stdin(cmd: &mut Command, input: &str) -> Output {
    let mut child = cmd
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn process");
    child
        .stdin
        .as_mut()
        .expect("stdin")
        .write_all(input.as_bytes())
        .expect("write stdin");
    child.wait_with_output().expect("wait for process")
}

#[test]
fn eof_loop_parity_across_backends() {
    let dir = work_dir("console_io");
    let prog = dir.join("console_io.syla");
    fs::write(&prog, PROGRAM).expect("write program");

    // VM
    let vm = run_with_stdin(
        Command::new(syla_bin()).args(["run", prog.to_str().unwrap()]),
        INPUT,
    );
    assert!(
        vm.status.success(),
        "VM failed: {}",
        String::from_utf8_lossy(&vm.stderr)
    );
    assert_eq!(lines(&vm.stdout), expected(), "VM console output mismatch");

    // Native (Rust-mediated)
    let nat_exe = dir.join(if cfg!(windows) {
        "console_io_nat.exe"
    } else {
        "console_io_nat"
    });
    let nb = Command::new(syla_bin())
        .args([
            "build",
            prog.to_str().unwrap(),
            "--target",
            "native",
            "-o",
            nat_exe.to_str().unwrap(),
        ])
        .output()
        .expect("native build");
    assert!(
        nb.status.success(),
        "{}",
        String::from_utf8_lossy(&nb.stderr)
    );
    let nat = run_with_stdin(&mut Command::new(&nat_exe), INPUT);
    assert!(
        nat.status.success(),
        "native failed: {}",
        String::from_utf8_lossy(&nat.stderr)
    );
    assert_eq!(
        lines(&nat.stdout),
        expected(),
        "native console output mismatch"
    );

    // WASM: the host returns -1 at end of input (documented EOF signal).
    let wasm_path = dir.join("console_io.wasm");
    let wb = Command::new(syla_bin())
        .args([
            "build",
            prog.to_str().unwrap(),
            "--target",
            "wasm",
            "-o",
            wasm_path.to_str().unwrap(),
        ])
        .output()
        .expect("wasm build");
    assert!(
        wb.status.success(),
        "{}",
        String::from_utf8_lossy(&wb.stderr)
    );
    let host_js = r#"
const fs = require('fs');
const bin = fs.readFileSync(process.argv[1]);
const input = process.argv[2].split('\n');
let idx = 0;
let mem;
WebAssembly.instantiate(bin, {
  env: {
    syla_yield_i64: v => console.log(v.toString()),
    syla_yield_f64: v => console.log(Number.isInteger(v) ? v.toFixed(1) : String(v)),
    syla_yield_bool: v => console.log(v !== 0 ? 'true' : 'false'),
    syla_yield_str: (p, l) => console.log(Buffer.from(mem.buffer, p, l).toString('utf8')),
    syla_read_line: (pp, pl, op, oc) => {
      if (idx >= input.length) return -1;
      const b = Buffer.from(input[idx++], 'utf8');
      new Uint8Array(mem.buffer, op, oc).set(b.subarray(0, oc));
      return Math.min(b.length, oc);
    },
  }
}).then(res => {
  mem = res.instance.exports.memory;
  res.instance.exports._start();
}).catch(err => {
  console.error(err);
  process.exit(1);
});
"#;
    let wasm = Command::new("node")
        .arg("-e")
        .arg(host_js)
        .arg(&wasm_path)
        // Same three input lines as the other backends; the host signals EOF
        // with -1 once they are consumed.
        .arg("4\n6\nnope")
        .output()
        .expect("run wasm");
    assert!(
        wasm.status.success(),
        "wasm failed: {}",
        String::from_utf8_lossy(&wasm.stderr)
    );
    assert_eq!(
        lines(&wasm.stdout),
        expected(),
        "WASM console output mismatch"
    );

    // C99
    if c99::find_c_compiler().is_some() {
        let c_exe = dir.join(if cfg!(windows) {
            "console_io_c99.exe"
        } else {
            "console_io_c99"
        });
        let cb = Command::new(syla_bin())
            .args([
                "build",
                prog.to_str().unwrap(),
                "--target",
                "native-c",
                "-o",
                c_exe.to_str().unwrap(),
            ])
            .output()
            .expect("c99 build");
        assert!(
            cb.status.success(),
            "{}",
            String::from_utf8_lossy(&cb.stderr)
        );
        let c_run = run_with_stdin(&mut Command::new(&c_exe), INPUT);
        assert!(
            c_run.status.success(),
            "c99 failed: {}",
            String::from_utf8_lossy(&c_run.stderr)
        );
        assert_eq!(
            lines(&c_run.stdout),
            expected(),
            "c99 console output mismatch"
        );
    } else if syla_diagnostics::require_cc_strict() {
        panic!("SYLA_REQUIRE_CC=1 is set but no C compiler was discovered");
    }

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn denied_console_capability_fails_explicitly() {
    let dir = work_dir("console_denied");
    let prog = dir.join("denied.syla");
    fs::write(&prog, PROGRAM).expect("write program");

    let out = run_with_stdin(
        Command::new(syla_bin()).args([
            "run",
            prog.to_str().unwrap(),
            "--deny-capability",
            "Console",
        ]),
        INPUT,
    );
    assert!(
        !out.status.success(),
        "denied Console capability must fail the run"
    );
    let rendered = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(
        rendered.contains("E0403") && rendered.contains("Console"),
        "expected an explicit E0403 denial, got: {}",
        rendered
    );

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn console_is_default_allowed_but_privileged_capabilities_are_not() {
    // `Console` is the one capability granted by default (and runtime-deniable);
    // privileged host capabilities still require an explicit declaration, so a
    // program cannot gain filesystem access merely by calling a function.
    let dir = work_dir("console_static");

    let console_prog = dir.join("console_default.syla");
    fs::write(
        &console_prog,
        "Edition 2026.\nUse module std::sys.\nlet line = sys::read_line_opt(\"\").\nYield line.is_some().\n",
    )
    .expect("write console program");
    let ok = Command::new(syla_bin())
        .args(["check", console_prog.to_str().unwrap()])
        .output()
        .expect("spawn check");
    assert!(
        ok.status.success(),
        "Console is default-allowed; got: {}",
        String::from_utf8_lossy(&ok.stderr)
    );

    let fs_prog = dir.join("missing_fs_cap.syla");
    fs::write(
        &fs_prog,
        "Edition 2026.\nUse module std::fs.\nlet body = fs::read_file(\"x.txt\").\nYield 1.\n",
    )
    .expect("write fs program");
    let denied = Command::new(syla_bin())
        .args(["check", fs_prog.to_str().unwrap()])
        .output()
        .expect("spawn check");
    assert!(
        !denied.status.success(),
        "FileRead must require an explicit capability declaration"
    );
    let rendered = format!(
        "{}{}",
        String::from_utf8_lossy(&denied.stdout),
        String::from_utf8_lossy(&denied.stderr)
    );
    assert!(
        rendered.contains("E0401"),
        "expected E0401, got: {}",
        rendered
    );

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn read_line_keeps_empty_string_at_eof() {
    // Documented compatibility behavior: `sys::read_line` maps EOF to "".
    let dir = work_dir("console_read_line_eof");
    let prog = dir.join("rl.syla");
    fs::write(
        &prog,
        "Edition 2026.\nRequire capability Console.\nUse module std::sys.\nlet line = sys::read_line(\"\").\nYield len(line).\n",
    )
    .expect("write program");

    let out = run_with_stdin(
        Command::new(syla_bin()).args(["run", prog.to_str().unwrap()]),
        "",
    );
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(lines(&out.stdout), vec!["0".to_string()]);

    let _ = fs::remove_dir_all(&dir);
}
