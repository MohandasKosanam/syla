//! Verifies the compiled `syla_web` WASM bridge end-to-end when Node.js is
//! available: it must be a valid WebAssembly module that compiles SYLA
//! source to genuine WASM whose execution prints the expected value.
//! Skips cleanly when Node or the built artifact is unavailable (the pure
//! Rust tests in `lib.rs` already cover the compiler logic).

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

fn find_bridge_wasm() -> Option<PathBuf> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(|p| p.parent())
        .map(|p| p.to_path_buf())?;
    let candidates = [
        root.join("target/wasm32-unknown-unknown/release/syla_web.wasm"),
        root.join("target/wasm32-unknown-unknown/debug/syla_web.wasm"),
    ];
    candidates.into_iter().find(|p| p.is_file())
}

#[test]
fn wasm_bridge_compiles_and_executes_genuine_wasm() {
    let bin = match find_bridge_wasm() {
        Some(p) => p,
        None => {
            eprintln!("skipping: syla_web.wasm not built");
            return;
        }
    };
    if Command::new("node").arg("--version").output().is_err() {
        eprintln!("skipping: node not available");
        return;
    }
    let bytes = fs::read(&bin).expect("read bridge wasm");
    assert!(bytes.starts_with(b"\x00asm\x01\x00\x00\x00"), "WASM magic");

    let dir = std::env::temp_dir().join(format!("syla_web_test_{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let script = dir.join("check.js");
    fs::write(
        &script,
        r#"
const fs = require('fs');
const bytes = fs.readFileSync(process.argv[2]);
(async () => {
  const { instance } = await WebAssembly.instantiate(bytes, {});
  const ex = instance.exports;
  if (!ex.memory || !ex.syla_compile || !ex.syla_input_ptr) { console.error('missing exports'); process.exit(2); }
  const mem = ex.memory;
  const inp = ex.syla_input_ptr();
  const req = new TextEncoder().encode(JSON.stringify({source: "Edition 2026.\nLet x be 20.\nCalculate y as x + 22.\nYield y.\n", opt: true, op: "compile"}));
  new Uint8Array(mem.buffer, inp, req.length).set(req);
  const outLen = ex.syla_compile(req.length);
  const out = JSON.parse(new TextDecoder().decode(new Uint8Array(mem.buffer, ex.syla_output_ptr(), outLen)));
  if (!out.ok) { console.error('compile failed', out.diagnostics); process.exit(3); }
  const blob = Buffer.from(out.wasm_base64, 'base64');
  let m2;
  const res = await WebAssembly.instantiate(blob, { env: {
    syla_yield_i64: v => console.log('OUT:' + v.toString()),
    syla_yield_str: (p,l) => console.log('OUTSTR:' + Buffer.from(m2.exports.memory.buffer, p, l).toString('utf8')),
    syla_yield_f64: v => console.log('OUTF:' + v),
    syla_yield_bool: v => console.log('OUTB:' + (v!==0)),
  }});
  m2 = res.instance;
  res.instance.exports._start();
})().catch(e => { console.error(e); process.exit(1); });
"#,
    )
    .unwrap();
    let run = Command::new("node")
        .arg(&script)
        .arg(&bin)
        .output()
        .expect("run node check");
    let out = String::from_utf8_lossy(&run.stdout);
    let err = String::from_utf8_lossy(&run.stderr);
    assert!(run.status.success(), "node check failed: {err}");
    assert!(out.contains("OUT:42"), "expected OUT:42, got: {out}");
}
