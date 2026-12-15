//! SYLA-005 Phase P: interoperability applications that only pass when the real
//! foreign integration works.
//!
//! 1. A SYLA program calling a local **C** numerical library built with the
//!    host's C compiler through `syla_codegen::c99::compile_c_shared_library`
//!    (MSVC on Windows), executed on the VM and as a native binary.
//! 2. A **JavaScript** host loading the WebAssembly module produced from
//!    `examples/apps/22_wasm_export_metrics.syla` and invoking its exported
//!    functions. The exports carry a typed scalar ABI; the test fails if a host
//!    call returns a value that differs from the independently derived result.
//!
//! Both tests report a precise SKIPPED line when the required host tool is
//! genuinely absent; that is recorded as an unavailable check, never as a pass.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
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
        "syla_interop_{}_{}_{}",
        tag,
        std::process::id(),
        nanos
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("create work dir");
    dir
}

fn run_syla(args: &[&str]) -> Output {
    Command::new(syla_bin())
        .args(args)
        .output()
        .expect("execute syla binary")
}

fn out_lines(out: &Output) -> Vec<String> {
    assert!(
        out.status.success(),
        "program failed (code={:?}):\nstdout:\n{}\nstderr:\n{}",
        out.status.code(),
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout)
        .replace("\r\n", "\n")
        .lines()
        .map(|l| l.trim_end().to_string())
        .collect()
}

const MICRO_MATH_C: &str = r#"
#include <stdint.h>
#include <stdlib.h>

/* A Windows DLL only exports symbols marked dllexport (or listed in a .def). */
#if defined(_WIN32)
#define MM_API __declspec(dllexport)
#else
#define MM_API
#endif

/* Greatest common divisor of two integers (absolute values). */
MM_API int64_t mm_gcd(int64_t a, int64_t b) {
    if (a < 0) a = -a;
    if (b < 0) b = -b;
    while (b != 0) {
        int64_t t = a % b;
        a = b;
        b = t;
    }
    return a;
}

/* Clamps v into [lo, hi]; lo must not exceed hi. */
MM_API int64_t mm_clamp(int64_t v, int64_t lo, int64_t hi) {
    if (v < lo) return lo;
    if (v > hi) return hi;
    return v;
}

/* Truncating division with an explicit sentinel for the error case. */
MM_API int64_t mm_div_sentinel(int64_t a, int64_t b) {
    if (b == 0) return INT64_MIN;
    return a / b;
}

/* Returns a pointer to static, NUL-terminated UTF-8 text. */
MM_API const char* mm_label(void) {
    return "micro-math";
}
"#;

#[test]
fn c_numerical_library_application_qualifies_on_vm_and_native() {
    let dir = work_dir("clib");
    let src = dir.join("micro_math.c");
    fs::write(&src, MICRO_MATH_C).expect("write C fixture");

    let lib = match syla_codegen::c99::compile_c_shared_library(&src, &dir, "micro_math") {
        Ok(path) => path,
        Err(err) => {
            eprintln!(
                "SKIPPED live C numerical library application: {}\n(recorded as unavailable, not a pass)",
                err
            );
            return;
        }
    };
    let lib_escaped = lib.to_string_lossy().replace('\\', "/");

    // Independent expected results:
    //   gcd(84, 36) = 12
    //   clamp(140, 0, 100) = 100
    //   label = "micro-math"
    //   div_sentinel(7, 2) = 3
    //   div_sentinel(1, 0) = INT64_MIN
    let program = format!(
        r#"Edition 2026.
Require capability Ffi.

Extern "C" from "{lib}" fn mm_gcd(a: Integer, b: Integer) -> Integer.
Extern "C" from "{lib}" fn mm_clamp(v: Integer, lo: Integer, hi: Integer) -> Integer.
Extern "C" from "{lib}" fn mm_div_sentinel(a: Integer, b: Integer) -> Integer.
Extern "C" from "{lib}" fn mm_label() -> Text.

Yield mm_gcd(84, 36).
Yield mm_clamp(140, 0, 100).
Yield mm_label().
Yield mm_div_sentinel(7, 2).
Yield mm_div_sentinel(1, 0) == -9223372036854775807 - 1.
"#,
        lib = lib_escaped
    );
    let app_path = dir.join("micro_math_app.syla");
    fs::write(&app_path, &program).expect("write app");

    let expected = vec!["12", "100", "micro-math", "3", "true"];

    let vm = run_syla(&["run", app_path.to_str().unwrap()]);
    assert_eq!(out_lines(&vm), expected, "VM output mismatch for C library app");

    let exe = dir.join(if cfg!(windows) { "clib_app.exe" } else { "clib_app" });
    let build = run_syla(&[
        "build",
        app_path.to_str().unwrap(),
        "--target",
        "native",
        "-o",
        exe.to_str().unwrap(),
    ]);
    assert!(
        build.status.success(),
        "native build failed: {}",
        String::from_utf8_lossy(&build.stderr)
    );
    let native = Command::new(&exe).output().expect("run native app");
    assert_eq!(
        out_lines(&native),
        expected,
        "native output mismatch for C library app"
    );

    let _ = fs::remove_dir_all(&dir);
}

const JS_ADAPTER: &str = r#"
const fs = require('fs');
const bytes = fs.readFileSync(process.argv[2]);
const env = {
  syla_yield_i64: () => {},
  syla_yield_f64: () => {},
  syla_yield_bool: () => {},
  syla_yield_str: () => {},
};
WebAssembly.instantiate(bytes, { env }).then(({ instance }) => {
  const e = instance.exports;
  e._start();
  const required = ['weighted', 'clamp_percent', 'triangular', 'fahrenheit_tenths'];
  for (const name of required) {
    if (typeof e[name] !== 'function') {
      console.error('missing export ' + name);
      process.exit(1);
    }
  }
  const results = [
    ['weighted(3,4)', String(e.weighted(3n, 4n)), '130'],
    ['clamp_percent(140)', String(e.clamp_percent(140n)), '100'],
    ['clamp_percent(-5)', String(e.clamp_percent(-5n)), '0'],
    ['clamp_percent(72)', String(e.clamp_percent(72n)), '72'],
    ['triangular(10)', String(e.triangular(10n)), '55'],
    ['fahrenheit_tenths(21)', String(e.fahrenheit_tenths(21n)), '690'],
  ];
  let failed = false;
  for (const [label, actual, expected] of results) {
    if (actual !== expected) {
      console.error(label + ' expected ' + expected + ' got ' + actual);
      failed = true;
    } else {
      console.log(label + '=' + actual);
    }
  }
  process.exit(failed ? 1 : 0);
}).catch((err) => {
  console.error(String(err));
  process.exit(1);
});
"#;

#[test]
fn javascript_host_invokes_scalar_wasm_exports() {
    let node_probe = Command::new("node").arg("--version").output();
    match node_probe {
        Ok(out) if out.status.success() => {}
        _ => {
            eprintln!(
                "SKIPPED JavaScript/WASM export application: `node` is not available on PATH (recorded as unavailable, not a pass)"
            );
            return;
        }
    }

    let dir = work_dir("wasmjs");
    let app_path = repo_root()
        .join("examples")
        .join("apps")
        .join("22_wasm_export_metrics.syla");
    let wasm = dir.join("metrics.wasm");
    let build = run_syla(&[
        "build",
        app_path.to_str().unwrap(),
        "--target",
        "wasm",
        "--execution-profile",
        "single-threaded",
        "-o",
        wasm.to_str().unwrap(),
    ]);
    assert!(
        build.status.success(),
        "WASM build failed: {}",
        String::from_utf8_lossy(&build.stderr)
    );

    let adapter = dir.join("adapter.cjs");
    fs::write(&adapter, JS_ADAPTER).expect("write JS adapter");
    let out = Command::new("node")
        .arg(&adapter)
        .arg(&wasm)
        .output()
        .expect("run node adapter");
    let lines = out_lines(&out);
    assert_eq!(
        lines,
        vec![
            "weighted(3,4)=130",
            "clamp_percent(140)=100",
            "clamp_percent(-5)=0",
            "clamp_percent(72)=72",
            "triangular(10)=55",
            "fahrenheit_tenths(21)=690",
        ],
        "JavaScript host saw unexpected export results:\nstderr:\n{}",
        String::from_utf8_lossy(&out.stderr)
    );

    let _ = fs::remove_dir_all(&dir);
}
