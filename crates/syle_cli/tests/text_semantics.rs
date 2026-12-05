//! SYLA-006 text-semantics acceptance suite: length-aware `Text`.
//!
//! `Text` may contain U+0000 (for example after `bytes::to_text` of a binary
//! buffer). Every expectation here is derived in Rust from the literal byte
//! sequence `[72, 0, 105]` ("H", NUL, "i"), independently of the runtime, so a
//! backend that truncates text at the first NUL fails. The suite executes the
//! VM, the native backend, the C99 backend (when a host compiler exists) and the
//! WASM backend under Node, and compares all of them.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

fn syle_bin() -> &'static str {
    env!("CARGO_BIN_EXE_syle")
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

fn lines(raw: &[u8]) -> Vec<String> {
    String::from_utf8_lossy(raw)
        .replace("\r\n", "\n")
        .lines()
        .map(|l| l.to_string())
        .collect()
}

const NUL_TEXT_SPEC: &str = r#"Edition 2026.

Let t be bytes::to_text(bytes::from_list([72, 0, 105]).unwrap()).unwrap().
Yield t.len().
Yield bytes::from_text(t).len().
Yield bytes::from_text(t).hex().
Yield t == bytes::to_text(bytes::from_list([72, 0, 105]).unwrap()).unwrap().
Yield t == "H".
Yield t.contains("i").
Yield t.contains("Hi").
Yield t.starts_with("H").
Yield t.ends_with("i").
Yield text::len(t).
Yield t.repeat(2).len().
Yield bytes::from_text(t.repeat(2)).hex().
Yield bytes::from_text(t.upper()).hex().
Yield bytes::from_text(t.trim()).hex().

Let z be bytes::to_text(bytes::from_list([0]).unwrap()).unwrap().
Yield z.len().
Yield bytes::from_text(z).hex().

Let empty be bytes::to_text(bytes::from_list([]).unwrap()).unwrap().
Yield empty.len().
Yield bytes::from_text(empty).hex().
"#;

/// Expectation derived from the literal bytes, not from any backend.
fn expected_spec_output() -> Vec<String> {
    let text: Vec<u8> = vec![72, 0, 105];
    let hex = |bytes: &[u8]| -> String {
        bytes.iter().map(|b| format!("{:02x}", b)).collect()
    };
    let mut doubled = text.clone();
    doubled.extend_from_slice(&text);
    // ASCII uppercase of an already-uppercase byte is unchanged; "H",NUL,"I".
    let upper: Vec<u8> = vec![72, 0, 73];
    vec![
        // `Text::len` counts Unicode scalar values, so NUL counts as one.
        text.len().to_string(),
        text.len().to_string(),
        hex(&text),
        "true".to_string(),
        "false".to_string(),
        "true".to_string(),
        "false".to_string(),
        "true".to_string(),
        "true".to_string(),
        text.len().to_string(),
        doubled.len().to_string(),
        hex(&doubled),
        hex(&upper),
        hex(&text),
        "1".to_string(),
        "00".to_string(),
        "0".to_string(),
        String::new(),
    ]
}

fn run_vm(file: &Path) -> Vec<String> {
    let out = Command::new(syle_bin())
        .args(["run", file.to_str().unwrap()])
        .output()
        .expect("spawn syle run");
    assert!(
        out.status.success(),
        "VM failed:\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
    lines(&out.stdout)
}

fn run_native(file: &Path, dir: &Path, stem: &str) -> Vec<String> {
    let exe = dir.join(if cfg!(windows) {
        format!("{}_nat.exe", stem)
    } else {
        format!("{}_nat", stem)
    });
    let build = Command::new(syle_bin())
        .args([
            "build",
            file.to_str().unwrap(),
            "--target",
            "native",
            "-o",
            exe.to_str().unwrap(),
        ])
        .output()
        .expect("spawn native build");
    assert!(
        build.status.success(),
        "native build failed:\n{}",
        String::from_utf8_lossy(&build.stderr)
    );
    let run = Command::new(&exe).output().expect("run native binary");
    assert!(
        run.status.success(),
        "native execution failed:\n{}",
        String::from_utf8_lossy(&run.stderr)
    );
    lines(&run.stdout)
}

fn c99_available() -> bool {
    let found = syle_codegen::c99::find_c_compiler().is_some();
    if !found {
        if std::env::var("SYLE_REQUIRE_CC").as_deref() == Ok("1") {
            panic!("SYLE_REQUIRE_CC=1 is set but no host C compiler was found");
        }
        eprintln!("SKIPPED C99 execution: no host C compiler found");
    }
    found
}

fn run_c99(file: &Path, dir: &Path, stem: &str) -> Vec<String> {
    let exe = dir.join(if cfg!(windows) {
        format!("{}_c.exe", stem)
    } else {
        format!("{}_c", stem)
    });
    let build = Command::new(syle_bin())
        .args([
            "build",
            file.to_str().unwrap(),
            "--target",
            "native-c",
            "-o",
            exe.to_str().unwrap(),
        ])
        .output()
        .expect("spawn native-c build");
    assert!(
        build.status.success(),
        "C99 build failed:\n{}",
        String::from_utf8_lossy(&build.stderr)
    );
    let run = Command::new(&exe).output().expect("run C99 binary");
    assert!(
        run.status.success(),
        "C99 execution failed:\n{}",
        String::from_utf8_lossy(&run.stderr)
    );
    lines(&run.stdout)
}

fn wasm_host_js() -> &'static str {
    r#"
const fs = require('fs');
const bin = fs.readFileSync(process.argv[2]);
let mem;
const fmtF64 = v => Number.isInteger(v) ? v.toFixed(1) : String(v);
WebAssembly.instantiate(bin, {
  env: {
    syle_yield_i64: v => console.log(v.toString()),
    syle_yield_f64: v => console.log(fmtF64(v)),
    syle_yield_bool: v => console.log(v !== 0 ? 'true' : 'false'),
    syle_yield_str: (p, l) => { process.stdout.write(Buffer.from(mem.buffer, p, l)); process.stdout.write("\n"); },
  }
}).then(res => {
  mem = res.instance.exports.memory;
  res.instance.exports._start();
}).catch(err => { console.error(err); process.exit(1); });
"#
}

fn build_wasm(file: &Path, dir: &Path, stem: &str) -> PathBuf {
    let wasm_path = dir.join(format!("{}.wasm", stem));
    let build = Command::new(syle_bin())
        .args([
            "build",
            file.to_str().unwrap(),
            "--target",
            "wasm",
            "-o",
            wasm_path.to_str().unwrap(),
        ])
        .output()
        .expect("spawn wasm build");
    assert!(
        build.status.success(),
        "WASM build failed:\n{}",
        String::from_utf8_lossy(&build.stderr)
    );
    wasm_path
}

fn run_wasm(wasm_path: &Path, dir: &Path) -> Vec<String> {
    let host = dir.join("host.js");
    fs::write(&host, wasm_host_js()).expect("write host.js");
    let out = Command::new("node")
        .arg(&host)
        .arg(wasm_path)
        .output()
        .expect("spawn node");
    assert!(
        out.status.success(),
        "WASM execution failed:\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
    lines(&out.stdout)
}

#[test]
fn nul_text_spec_vm_and_native_match_independent_expectations() {
    let dir = temp_dir("syle_nul_text_nat");
    let prog = dir.join("nul_text.syla");
    fs::write(&prog, NUL_TEXT_SPEC).expect("write spec");
    let expected = expected_spec_output();
    assert_eq!(run_vm(&prog), expected, "VM diverges from expectations");
    assert_eq!(
        run_native(&prog, &dir, "nul_text"),
        expected,
        "native backend diverges from expectations"
    );
}

#[test]
fn nul_text_spec_c99_matches_independent_expectations_when_cc_present() {
    if !c99_available() {
        return;
    }
    let dir = temp_dir("syle_nul_text_c99");
    let prog = dir.join("nul_text.syla");
    fs::write(&prog, NUL_TEXT_SPEC).expect("write spec");
    assert_eq!(
        run_c99(&prog, &dir, "nul_text"),
        expected_spec_output(),
        "C99 backend diverges from expectations"
    );
}

#[test]
fn nul_text_spec_wasm_matches_independent_expectations() {
    let dir = temp_dir("syle_nul_text_wasm");
    let prog = dir.join("nul_text.syla");
    fs::write(&prog, NUL_TEXT_SPEC).expect("write spec");
    let wasm = build_wasm(&prog, &dir, "nul_text");
    assert_eq!(
        run_wasm(&wasm, &dir),
        expected_spec_output(),
        "WASM backend diverges from expectations"
    );
}

/// Yielding a Text value must emit every byte, including embedded U+0000.
#[test]
fn yielded_text_preserves_embedded_nul_on_all_backends() {
    let dir = temp_dir("syle_nul_yield");
    let prog = dir.join("nul_yield.syla");
    fs::write(
        &prog,
        "Edition 2026.\nLet t be bytes::to_text(bytes::from_list([72, 0, 105]).unwrap()).unwrap().\nYield t.\n",
    )
    .expect("write program");
    let expected: Vec<u8> = vec![b'H', 0, b'i', b'\n'];

    let vm = Command::new(syle_bin())
        .args(["run", prog.to_str().unwrap()])
        .output()
        .expect("spawn syle run");
    assert!(vm.status.success());
    assert_eq!(vm.stdout, expected, "VM yield diverges");

    let exe = dir.join(if cfg!(windows) {
        "yield_nat.exe"
    } else {
        "yield_nat"
    });
    let build = Command::new(syle_bin())
        .args([
            "build",
            prog.to_str().unwrap(),
            "--target",
            "native",
            "-o",
            exe.to_str().unwrap(),
        ])
        .output()
        .expect("spawn native build");
    assert!(build.status.success(), "native build failed");
    let nat = Command::new(&exe).output().expect("run native binary");
    assert_eq!(nat.stdout, expected, "native yield diverges");

    if c99_available() {
        let cexe = dir.join(if cfg!(windows) {
            "yield_c.exe"
        } else {
            "yield_c"
        });
        let build = Command::new(syle_bin())
            .args([
                "build",
                prog.to_str().unwrap(),
                "--target",
                "native-c",
                "-o",
                cexe.to_str().unwrap(),
            ])
            .output()
            .expect("spawn native-c build");
        assert!(
            build.status.success(),
            "C99 build failed:\n{}",
            String::from_utf8_lossy(&build.stderr)
        );
        let c = Command::new(&cexe).output().expect("run C99 binary");
        // Windows text-mode stdout translates `\n` to `\r\n`; that is stream
        // translation, not a difference in the yielded Text bytes.
        let mut c_out = c.stdout.clone();
        if c_out.len() >= 2 && c_out.ends_with(b"\r\n") {
            c_out.remove(c_out.len() - 2);
        }
        assert_eq!(c_out, expected, "C99 yield diverges");
    }

    let wasm = build_wasm(&prog, &dir, "yield");
    let host = dir.join("host.js");
    fs::write(&host, wasm_host_js()).expect("write host.js");
    let w = Command::new("node")
        .arg(&host)
        .arg(&wasm)
        .output()
        .expect("spawn node");
    assert!(w.status.success(), "WASM execution failed");
    assert_eq!(w.stdout, expected, "WASM yield diverges");
}
