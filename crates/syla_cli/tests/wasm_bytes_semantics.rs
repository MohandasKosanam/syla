//! SYLA-006 binary-data acceptance suite.
//!
//! Every expectation in this file is derived independently of the runtime under
//! test (plain Rust arithmetic/formatting), so replacing a `Bytes` builtin with a
//! constant, an empty body or a silent `Unit`/default makes these tests fail:
//!
//! * the VM (reference semantics),
//! * the native backend (Rust codegen + rustc),
//! * the WASM backend (validated by Node/WebAssembly and actually executed),
//! * the C99 backend (compiled by the host C compiler and executed).
//!
//! Application 23 (`bytes_checksum`) is compared on all four backends.
//! Application 24 (`binary_file_roundtrip`) is compared on the three backends
//! that provide file I/O; on wasm32 binary file I/O is explicitly unsupported
//! (there is no host import), and that absence is asserted rather than papered
//! over with a placeholder success value.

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

fn lines(raw: &[u8]) -> Vec<String> {
    String::from_utf8_lossy(raw)
        .replace("\r\n", "\n")
        .lines()
        .map(|l| l.to_string())
        .collect()
}

/// The independent specification program: every `Yield` below is checked
/// against a value computed in [`expected_spec_output`].
const BYTES_SPEC: &str = r#"Edition 2026.

// Empty Bytes.
Let empty be bytes::from_text("").
Yield empty.len().
Yield empty.is_empty().
Yield empty.hex().
Yield empty == bytes::from_text("").

// All 256 byte values, constructed from a list.
Let mutable vals be [0].
For i from 1 to 255 inclusive do:
    vals.push(i).
End.
Let all be bytes::from_list(vals).unwrap().
Yield all.len().
Yield all.hex().
Yield all.get(0).unwrap().
Yield all.get(127).unwrap().
Yield all.get(128).unwrap().
Yield all.get(255).unwrap().
Match all.get(256):
    case Some(v) => Yield 999.
    case None => Yield 1.
End.
Match all.get(-1):
    case Some(v) => Yield 999.
    case None => Yield 1.
End.

// Embedded NUL and values above 127.
Let nul be bytes::from_list([65, 0, 66]).unwrap().
Yield nul.len().
Yield nul.hex().
Yield nul.get(1).unwrap().
Let high be bytes::from_list([128, 255]).unwrap().
Yield high.hex().

// Invalid byte values are rejected, not truncated.
Match bytes::from_list([256]):
    case Ok(_) => Yield 0.
    case Err(_) => Yield 1.
End.
Match bytes::from_list([-1]):
    case Ok(_) => Yield 0.
    case Err(_) => Yield 1.
End.

// Valid UTF-8 (4-byte scalar) decodes.
Let utf be bytes::from_list([240, 159, 152, 128]).unwrap().
Match bytes::to_text(utf):
    case Ok(s) => Yield s.
    case Err(_) => Yield "utf8-fail".
End.
// Invalid UTF-8: overlong, surrogate, truncated, bare continuation.
Match bytes::to_text(bytes::from_list([192, 175]).unwrap()):
    case Ok(_) => Yield 0.
    case Err(_) => Yield 1.
End.
Match bytes::to_text(bytes::from_list([237, 160, 128]).unwrap()):
    case Ok(_) => Yield 0.
    case Err(_) => Yield 1.
End.
Match bytes::to_text(bytes::from_list([226, 130]).unwrap()):
    case Ok(_) => Yield 0.
    case Err(_) => Yield 1.
End.
Match bytes::to_text(bytes::from_list([128]).unwrap()):
    case Ok(_) => Yield 0.
    case Err(_) => Yield 1.
End.

// UTF-8 encode/decode round trip.
Let uni be bytes::from_text("é").
Yield uni.len().
Yield uni.hex().
Yield bytes::to_text(uni).unwrap().

// Hexadecimal decoding.
Let round be bytes::from_hex("00ff10AB").unwrap().
Yield round.hex().
Yield bytes::from_hex("  ").unwrap().len().
Match bytes::from_hex("0g"):
    case Ok(_) => Yield 0.
    case Err(_) => Yield 1.
End.
Match bytes::from_hex("abc"):
    case Ok(_) => Yield 0.
    case Err(_) => Yield 1.
End.

// Equality and inequality.
Let a be bytes::from_text("abc").
Let b be bytes::from_text("abc").
Let c be bytes::from_text("abd").
Yield a == b.
Yield a == c.

// Slicing and bounds.
Let base be bytes::from_list([1, 2, 3, 4]).unwrap().
Let s0 be (Borrow base).slice(1, 3).unwrap().
Yield s0.hex().
Yield (Borrow base).slice(0, 0).unwrap().len().
Yield (Borrow base).slice(4, 4).unwrap().len().
Match (Borrow base).slice(3, 1):
    case Ok(_) => Yield 0.
    case Err(_) => Yield 1.
End.
Match (Borrow base).slice(0, 5):
    case Ok(_) => Yield 0.
    case Err(_) => Yield 1.
End.

// Concatenation leaves operands intact.
Let combined be base.concat(bytes::from_list([9, 8]).unwrap()).
Yield combined.len().
Yield combined.hex().
Yield base.hex().

// Ownership: an owned clone is independent of its source.
Let owned be Clone base.
Yield owned == base.
Yield owned.hex().
Yield owned.

// Generic containers hold Bytes values.
Let parts be [bytes::from_text("ab"), bytes::from_text("cd")].
Yield parts.len().
Yield parts[0].hex().
Yield parts[1].hex().
"#;

fn expected_spec_output() -> Vec<String> {
    const HEX: &[u8] = b"0123456789abcdef";
    let all_hex: String = (0u32..=255)
        .flat_map(|b| {
            let hi = HEX[(b >> 4) as usize] as char;
            let lo = HEX[(b & 0x0f) as usize] as char;
            [hi, lo]
        })
        .collect();
    let mut out: Vec<&str> = vec![
        // Empty Bytes.
        "0",
        "true",
        "",
        "true",
        // All 256 byte values (hex row is filled in below).
        "256",
        "",
        "0",
        "127",
        "128",
        "255",
        "1", // get(256) -> None
        "1", // get(-1) -> None
        // Embedded NUL / high bytes.
        "3",
        "410042",
        "0",
        "80ff",
        // Invalid byte values -> Err.
        "1",
        "1",
        // UTF-8 decoding (U+1F600).
        "\u{1F600}",
        "1",
        "1",
        "1",
        "1",
        // UTF-8 round trip.
        "2",
        "c3a9",
        "\u{e9}",
        // Hex decoding.
        "00ff10ab",
        "0",
        "1",
        "1",
        // Equality.
        "true",
        "false",
        // Slicing.
        "0203",
        "0",
        "0",
        "1",
        "1",
        // Concatenation.
        "6",
        "010203040908",
        "01020304",
        // Ownership.
        "true",
        "01020304",
        "<Bytes 4>",
        // Generic container.
        "2",
        "6162",
        "6364",
    ];
    out[5] = all_hex.as_str();
    out.into_iter().map(|s| s.to_string()).collect()
}

fn run_vm(file: &Path) -> Vec<String> {
    let out = Command::new(syla_bin())
        .args(["run", file.to_str().unwrap()])
        .output()
        .expect("spawn syla run");
    assert!(
        out.status.success(),
        "VM failed for `{}`:\n{}",
        file.display(),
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
    let build = Command::new(syla_bin())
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
        "native build failed for `{}`:\n{}",
        file.display(),
        String::from_utf8_lossy(&build.stderr)
    );
    let run = Command::new(&exe).output().expect("run native binary");
    assert!(
        run.status.success(),
        "native execution failed for `{}`:\n{}",
        file.display(),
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
    syla_yield_i64: v => console.log(v.toString()),
    syla_yield_f64: v => console.log(fmtF64(v)),
    syla_yield_bool: v => console.log(v !== 0 ? 'true' : 'false'),
    syla_yield_str: (p, l) => console.log(Buffer.from(mem.buffer, p, l).toString('utf8')),
  }
}).then(res => {
  mem = res.instance.exports.memory;
  res.instance.exports._start();
}).catch(err => { console.error(err); process.exit(1); });
"#
}

fn build_wasm(file: &Path, dir: &Path, stem: &str) -> PathBuf {
    let wasm_path = dir.join(format!("{}.wasm", stem));
    let build = Command::new(syla_bin())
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
        "WASM build failed for `{}`:\n{}",
        file.display(),
        String::from_utf8_lossy(&build.stderr)
    );
    wasm_path
}

fn run_wasm(wasm_path: &Path, dir: &Path) -> (bool, Vec<String>, String) {
    let host = dir.join("host.js");
    fs::write(&host, wasm_host_js()).expect("write host.js");
    let out = Command::new("node")
        .arg(&host)
        .arg(wasm_path)
        .output()
        .expect("spawn node");
    (
        out.status.success(),
        lines(&out.stdout),
        String::from_utf8_lossy(&out.stderr).to_string(),
    )
}

fn c99_available() -> bool {
    let found = syla_codegen::c99::find_c_compiler().is_some();
    if !found {
        if syla_diagnostics::require_cc_strict() {
            panic!("SYLA_REQUIRE_CC=1 is set but no host C compiler was found");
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
    let build = Command::new(syla_bin())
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
        "C99 build failed for `{}`:\n{}",
        file.display(),
        String::from_utf8_lossy(&build.stderr)
    );
    let run = Command::new(&exe).output().expect("run C99 binary");
    assert!(
        run.status.success(),
        "C99 execution failed for `{}`:\n{}",
        file.display(),
        String::from_utf8_lossy(&run.stderr)
    );
    lines(&run.stdout)
}

#[test]
fn bytes_spec_vm_matches_independent_expectations() {
    let dir = temp_dir("syla_bytes_spec_vm");
    let prog = dir.join("bytes_spec.syla");
    fs::write(&prog, BYTES_SPEC).unwrap();
    assert_eq!(
        run_vm(&prog),
        expected_spec_output(),
        "VM Bytes semantics diverge from the independent specification"
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn bytes_spec_wasm_executes_in_node_with_matching_semantics() {
    let dir = temp_dir("syla_bytes_spec_wasm");
    let prog = dir.join("bytes_spec.syla");
    fs::write(&prog, BYTES_SPEC).unwrap();
    let wasm = build_wasm(&prog, &dir, "bytes_spec");
    let (ok, out, err) = run_wasm(&wasm, &dir);
    assert!(ok, "WASM execution failed: {}", err);
    assert_eq!(
        out,
        expected_spec_output(),
        "WASM Bytes semantics diverge from the independent specification"
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn bytes_spec_native_matches_independent_expectations() {
    let dir = temp_dir("syla_bytes_spec_native");
    let prog = dir.join("bytes_spec.syla");
    fs::write(&prog, BYTES_SPEC).unwrap();
    assert_eq!(run_native(&prog, &dir, "bytes_spec"), expected_spec_output());
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn bytes_spec_c99_matches_independent_expectations_when_cc_present() {
    if !c99_available() {
        return;
    }
    let dir = temp_dir("syla_bytes_spec_c99");
    let prog = dir.join("bytes_spec.syla");
    fs::write(&prog, BYTES_SPEC).unwrap();
    assert_eq!(run_c99(&prog, &dir, "bytes_spec"), expected_spec_output());
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn app23_bytes_checksum_matches_on_all_four_backends() {
    let root = repo_root();
    let app = root.join("examples/apps/23_bytes_checksum.syla");
    let dir = temp_dir("syla_app23_bytes");
    let vm = run_vm(&app);
    let nat = run_native(&app, &dir, "app23");
    let wasm = build_wasm(&app, &dir, "app23");
    let (ok, wasm_out, err) = run_wasm(&wasm, &dir);
    assert!(ok, "WASM app 23 failed: {}", err);
    assert_eq!(nat, vm, "native app 23 diverges from the VM");
    assert_eq!(wasm_out, vm, "WASM app 23 diverges from the VM");
    if c99_available() {
        assert_eq!(run_c99(&app, &dir, "app23"), vm, "C99 app 23 diverges");
    }
    assert_eq!(vm.len(), 7, "app 23 must produce 7 observations");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn app24_binary_file_roundtrip_matches_on_backends_with_file_io() {
    let root = repo_root();
    let app = root.join("examples/apps/24_binary_file_roundtrip.syla");
    let dir = temp_dir("syla_app24_bytes");
    let vm = run_vm(&app);
    let nat = run_native(&app, &dir, "app24");
    assert_eq!(nat, vm, "native app 24 diverges from the VM");
    if c99_available() {
        assert_eq!(run_c99(&app, &dir, "app24"), vm, "C99 app 24 diverges");
    }
    // Binary file I/O requires real file semantics: 8 bytes, hex, equality,
    // empty file length, emptiness, and explicit UTF-8 failure.
    assert_eq!(vm.len(), 6);
    assert_eq!(vm[0], "8");
    assert_eq!(vm[1], "0001027f80ff002a");
    assert_eq!(vm[2], "true");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn app24_wasm_reports_binary_file_io_as_unsupported_instead_of_faking_success() {
    let root = repo_root();
    let app = root.join("examples/apps/24_binary_file_roundtrip.syla");
    let dir = temp_dir("syla_app24_wasm");
    let wasm = build_wasm(&app, &dir, "app24");
    let (ok, out, err) = run_wasm(&wasm, &dir);
    // `fs::read_bytes` has no wasm32 host import. The program must fail loudly
    // (the Err is unwrapped) and must not emit any fabricated observation.
    assert!(
        !ok,
        "WASM app 24 unexpectedly succeeded although fs::read_bytes has no host import"
    );
    assert!(
        out.is_empty(),
        "WASM app 24 produced fabricated output before failing: {:?}",
        out
    );
    assert!(
        err.contains("unreachable") || err.contains("RuntimeError"),
        "expected an explicit trap for unsupported binary file I/O, got: {}",
        err
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn binary_file_io_requires_the_declared_capability() {
    let dir = temp_dir("syla_bytes_capability");
    let prog = dir.join("no_capability.syla");
    fs::write(
        &prog,
        r#"Edition 2026.

Let data be bytes::from_list([1, 2, 3]).unwrap().
fs::write_bytes("/tmp/syla_capability_should_fail.bin", data).
"#,
    )
    .unwrap();
    let out = Command::new(syla_bin())
        .args(["check", prog.to_str().unwrap()])
        .output()
        .expect("spawn syla check");
    assert!(
        !out.status.success(),
        "a program using fs::write_bytes without `Require capability FileWrite` was accepted"
    );
    let combined = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    )
    .to_lowercase();
    assert!(
        combined.contains("capab"),
        "expected a capability diagnostic, got: {}",
        combined
    );
    let _ = fs::remove_dir_all(&dir);
}
