//! End-to-end tests for Stage 4B:
//! - Interactive Browser WASM Playground HTTP server (`syla playground --port 0`)
//! - `GET /`, `GET /api/examples`, `POST /api/compile` (WASM magic bytes & Node parity)
//! - `--export-static` bundle generation and `node --check playground/app.js`
//! - Benchmark harness (`syla bench`)

use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::{SystemTime, UNIX_EPOCH};

use syla_lsp::json::{JsonValue, parse_json};

fn syla_bin() -> &'static str {
    env!("CARGO_BIN_EXE_syla")
}

fn repo_root() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .to_path_buf()
}

fn unique_temp_dir(prefix: &str) -> std::path::PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!("{}_{}_{}", prefix, std::process::id(), nanos));
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

struct ChildGuard(Child);
impl Drop for ChildGuard {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn http_request(port: u16, method: &str, path: &str, body: Option<&str>) -> (u16, String) {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).expect("connect playground server");
    let body_bytes = body.unwrap_or("").as_bytes();
    let req = if body.is_some() {
        format!(
            "{} {} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            method, path, port, body_bytes.len()
        )
    } else {
        format!(
            "{} {} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nConnection: close\r\n\r\n",
            method, path, port
        )
    };
    stream.write_all(req.as_bytes()).unwrap();
    if !body_bytes.is_empty() {
        stream.write_all(body_bytes).unwrap();
    }
    stream.flush().unwrap();

    let mut raw = Vec::new();
    stream.read_to_end(&mut raw).unwrap();
    let text = String::from_utf8_lossy(&raw).to_string();
    let (head, resp_body) = text.split_once("\r\n\r\n").expect("valid HTTP response");
    let status = head
        .lines()
        .next()
        .and_then(|l| l.split_whitespace().nth(1))
        .and_then(|s| s.parse::<u16>().ok())
        .unwrap_or(0);
    (status, resp_body.to_string())
}

fn decode_base64(input: &str) -> Vec<u8> {
    let val = |b: u8| -> Option<u32> {
        match b {
            b'A'..=b'Z' => Some((b - b'A') as u32),
            b'a'..=b'z' => Some((b - b'a' + 26) as u32),
            b'0'..=b'9' => Some((b - b'0' + 52) as u32),
            b'+' => Some(62),
            b'/' => Some(63),
            _ => None,
        }
    };
    let bytes = input.as_bytes();
    let mut out = Vec::new();
    for chunk in bytes.chunks(4) {
        if chunk.len() < 4 {
            break;
        }
        let a = val(chunk[0]).unwrap_or(0);
        let b = val(chunk[1]).unwrap_or(0);
        let c = val(chunk[2]);
        let d = val(chunk[3]);
        let triple = (a << 18) | (b << 12) | (c.unwrap_or(0) << 6) | d.unwrap_or(0);
        out.push(((triple >> 16) & 0xff) as u8);
        if chunk[2] != b'=' {
            out.push(((triple >> 8) & 0xff) as u8);
        }
        if chunk[3] != b'=' {
            out.push((triple & 0xff) as u8);
        }
    }
    out
}

#[test]
fn playground_server_compiles_and_executes_returned_wasm() {
    let root = repo_root();
    let mut child = Command::new(syla_bin())
        .current_dir(&root)
        .args(["playground", "--port", "0"])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn syla playground");

    let stdout = child.stdout.take().expect("piped stdout");
    let mut reader = BufReader::new(stdout);
    let mut first_line = String::new();
    reader.read_line(&mut first_line).expect("read bound URL");
    let _guard = ChildGuard(child);

    let port: u16 = first_line
        .trim()
        .rsplit(':')
        .next()
        .expect("port in listening line")
        .parse()
        .expect("parse bound port");

    // 1. GET /
    let (st, html) = http_request(port, "GET", "/", None);
    assert_eq!(st, 200);
    assert!(html.contains("SYLA") && html.contains("Playground"));

    // 2. GET /api/examples
    let (st, ex_json) = http_request(port, "GET", "/api/examples", None);
    assert_eq!(st, 200);
    let examples = parse_json(&ex_json).expect("valid examples JSON");
    let JsonValue::Array(items) = examples else {
        panic!("Expected JSON array from /api/examples");
    };
    assert!(items.len() >= 9, "Expected examples 01..09+");

    // 3. POST /api/compile (valid program -> WASM binary + parity in Node)
    let payload = JsonValue::object([
        (
            "source",
            JsonValue::String("Edition 2026.\nLet x be 20.\nCalculate y as x + 22.\nYield y.\n".into()),
        ),
        ("style", JsonValue::String("preserve".into())),
        ("opt", JsonValue::Bool(true)),
    ])
    .to_string();
    let (st, compile_body) = http_request(port, "POST", "/api/compile", Some(&payload));
    assert_eq!(st, 200);
    let compiled = parse_json(&compile_body).expect("valid compile JSON");
    assert_eq!(compiled.get("ok").and_then(|v| v.as_bool()), Some(true));
    assert!(
        compiled
            .get("ir")
            .and_then(|v| v.as_str())
            .is_some_and(|s| s.contains("fn __main"))
    );
    assert!(
        compiled
            .get("graph")
            .and_then(|v| v.as_str())
            .is_some_and(|s| s.contains("flowchart LR"))
    );
    assert!(
        compiled
            .get("rust_source")
            .and_then(|v| v.as_str())
            .is_some_and(|s| s.contains("fn main()"))
    );

    let wasm_b64 = compiled
        .get("wasm_base64")
        .and_then(|v| v.as_str())
        .expect("wasm_base64 field");
    let wasm_bytes = decode_base64(wasm_b64);
    assert!(wasm_bytes.starts_with(b"\x00asm\x01\x00\x00\x00"), "Expected WASM 1.0 magic bytes");

    if Command::new("node").arg("--version").output().is_ok_and(|o| o.status.success()) {
        let dir = unique_temp_dir("syla_pg_wasm");
        let wasm_file = dir.join("pg.wasm");
        fs::write(&wasm_file, &wasm_bytes).unwrap();
        let js = r#"
const fs = require('fs');
const bin = fs.readFileSync(process.argv[1]);
let mem;
WebAssembly.instantiate(bin, {
  env: {
    syla_yield_i64: v => console.log(v.toString()),
    syla_yield_f64: v => console.log(Number.isInteger(v) ? v.toFixed(1) : String(v)),
    syla_yield_bool: v => console.log(v !== 0 ? 'true' : 'false'),
    syla_yield_str: (p, l) => console.log(Buffer.from(mem.buffer, p, l).toString('utf8')),
  }
}).then(r => { mem = r.instance.exports.memory; r.instance.exports._start(); });
"#;
        let run = Command::new("node")
            .arg("-e")
            .arg(js)
            .arg(&wasm_file)
            .output()
            .expect("node run wasm");
        assert!(run.status.success());
        assert_eq!(String::from_utf8_lossy(&run.stdout).trim(), "42");
    }

    // 4. POST /api/compile with invalid English prose -> ok=false, E0105 diagnostic
    let bad_payload = JsonValue::object([(
        "source",
        JsonValue::String("Please compute something random.\n".into()),
    )])
    .to_string();
    let (st, bad_body) = http_request(port, "POST", "/api/compile", Some(&bad_payload));
    assert_eq!(st, 200);
    let bad_json = parse_json(&bad_body).expect("valid error JSON");
    assert_eq!(bad_json.get("ok").and_then(|v| v.as_bool()), Some(false));
    let diags = bad_json
        .get("diagnostics")
        .and_then(|v| match v {
            JsonValue::Array(a) => Some(a),
            _ => None,
        })
        .expect("diagnostics array");
    assert!(!diags.is_empty());
    assert_eq!(diags[0].get("code").and_then(|v| v.as_str()), Some("E0105"));
}

#[test]
fn playground_export_static_and_benchmark_smoke() {
    let root = repo_root();
    let export_dir = unique_temp_dir("syla_pg_static");
    let out = Command::new(syla_bin())
        .current_dir(&root)
        .args([
            "playground",
            "--export-static",
            &export_dir.to_string_lossy(),
        ])
        .output()
        .expect("run --export-static");
    assert!(
        out.status.success(),
        "--export-static failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(export_dir.join("index.html").is_file());
    assert!(export_dir.join("style.css").is_file());
    assert!(export_dir.join("app.js").is_file());
    assert!(export_dir.join("static_bundle.json").is_file());
    let sample_wasm = export_dir.join("examples").join("01_four_styles.wasm");
    assert!(sample_wasm.is_file());
    let bytes = fs::read(&sample_wasm).unwrap();
    assert!(bytes.starts_with(b"\x00asm\x01\x00\x00\x00"));

    if Command::new("node").arg("--version").output().is_ok_and(|o| o.status.success()) {
        let js_chk = Command::new("node")
            .current_dir(&root)
            .args(["--check", "playground/app.js"])
            .output()
            .expect("node --check playground/app.js");
        assert!(
            js_chk.status.success(),
            "JS syntax error: {}",
            String::from_utf8_lossy(&js_chk.stderr)
        );
    }

    let bench_out = Command::new(syla_bin())
        .current_dir(&root)
        .args(["bench", "benchmarks/fib_recursive.syla", "--iterations", "1"])
        .output()
        .expect("run syla bench");
    assert!(
        bench_out.status.success(),
        "`syla bench` failed: {}",
        String::from_utf8_lossy(&bench_out.stderr)
    );
    let stdout = String::from_utf8_lossy(&bench_out.stdout);
    assert!(stdout.contains("fib_recursive"));
    assert!(stdout.contains("46368"));
}
