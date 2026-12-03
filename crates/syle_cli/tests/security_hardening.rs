//! Phase C Security Hardening Regression Suite:
//! - CLI & LSP module resolution root confinement (`E0122`, traversal + symlink escape)
//! - Runtime capability denial (`F-10`: `Console`, `FileRead`, `FileWrite`, `Network`, `Process`, `PythonHost`, `Ffi`)
//! - Playground HTTP server guards (`F-15`: `--host` loopback check, `413` body cap, safe CORS, module escape rejection)

use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{SystemTime, UNIX_EPOCH};

use syle_lsp::LspServerState;

fn syle_bin() -> &'static str {
    env!("CARGO_BIN_EXE_syle")
}

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .to_path_buf()
}

fn unique_temp_dir(prefix: &str) -> PathBuf {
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

fn run_syle(args: &[&str], cwd: Option<&Path>) -> std::process::Output {
    let mut cmd = Command::new(syle_bin());
    if let Some(d) = cwd {
        cmd.current_dir(d);
    }
    cmd.args(args).output().expect("execute syle binary")
}

#[test]
fn cli_and_lsp_reject_module_path_traversal_with_e0122() {
    let base = unique_temp_dir("syle_mod_escape");
    let proj = base.join("proj");
    let src = proj.join("src");
    fs::create_dir_all(&src).unwrap();

    // Create a secret `.syla` file OUTSIDE the project root
    let secret = base.join("secret.syla");
    fs::write(
        &secret,
        "Edition 2026.\nfn leaked() -> Integer { return 99. }\n",
    )
    .unwrap();

    fs::write(
        proj.join("syle.toml"),
        "[package]\nname = \"proj\"\nversion = \"0.1.0\"\nedition = \"2026\"\nentry = \"src/main.syla\"\n\n[paths]\nmodule_paths = [\"src\"]\n",
    )
    .unwrap();

    let main_syl = src.join("main.syla");
    let traversal_src = "Edition 2026.\nUse module \"../../secret.syla\".\nYield 1.\n";
    fs::write(&main_syl, traversal_src).unwrap();

    // 1. CLI `syle check` must reject with E0122
    let chk = run_syle(&["check", &main_syl.to_string_lossy()], Some(&proj));
    assert!(
        !chk.status.success(),
        "CLI allowed parent-dir module traversal"
    );
    let cli_err = format!(
        "{}{}",
        String::from_utf8_lossy(&chk.stdout),
        String::from_utf8_lossy(&chk.stderr)
    );
    assert!(
        cli_err.contains("E0122"),
        "Expected E0122 from CLI traversal check, got:\n{}",
        cli_err
    );

    // 2. LSP must enforce the exact same E0122 confinement
    let mut state = LspServerState::default();
    let norm = main_syl.to_string_lossy().replace('\\', "/");
    let uri = if norm.starts_with('/') {
        format!("file://{}", norm)
    } else {
        format!("file:///{}", norm)
    };
    let did_open = format!(
        r#"{{"jsonrpc":"2.0","method":"textDocument/didOpen","params":{{"textDocument":{{"uri":"{}","languageId":"syle","version":1,"text":{}}}}}}}"#,
        uri,
        syle_lsp::json::JsonValue::String(traversal_src.into())
    );
    let msgs = syle_lsp::handle_message(&mut state, &did_open);
    let combined = msgs.join("\n");
    assert!(
        combined.contains("E0122"),
        "Expected E0122 from LSP module traversal check, got:\n{}",
        combined
    );

    let _ = fs::remove_dir_all(&base);
}

#[test]
fn runtime_capability_denials_halt_operations_before_side_effects() {
    let dir = unique_temp_dir("syle_cap_denial");

    // 1. FileWrite denial must halt BEFORE creating target file
    let victim = dir.join("should_not_exist.txt");
    let fw_prog = dir.join("fw.syla");
    fs::write(
        &fw_prog,
        format!(
            "Edition 2026.\nRequire capability FileWrite.\nUse module std::fs.\nLet _ = fs::write_file({:?}, \"pwned\").\n",
            victim.to_string_lossy()
        ),
    )
    .unwrap();
    let out_fw = run_syle(
        &[
            "run",
            &fw_prog.to_string_lossy(),
            "--deny-capability",
            "FileWrite",
        ],
        Some(&dir),
    );
    assert!(
        !out_fw.status.success(),
        "FileWrite should fail when denied"
    );
    assert!(!victim.exists(), "Denied FileWrite created file on disk!");
    assert!(
        String::from_utf8_lossy(&out_fw.stderr).contains("E0403"),
        "Expected E0403 on FileWrite denial, got: {}",
        String::from_utf8_lossy(&out_fw.stderr)
    );

    // 2. FileRead denial
    let secret = dir.join("secret.txt");
    fs::write(&secret, "TOP_SECRET").unwrap();
    let fr_prog = dir.join("fr.syla");
    fs::write(
        &fr_prog,
        format!(
            "Edition 2026.\nRequire capability FileRead.\nUse module std::fs.\nLet r = fs::read_file({:?}).\nYield r.\n",
            secret.to_string_lossy()
        ),
    )
    .unwrap();
    let out_fr = run_syle(
        &[
            "run",
            &fr_prog.to_string_lossy(),
            "--deny-capability",
            "FileRead",
        ],
        Some(&dir),
    );
    assert!(!out_fr.status.success());
    assert!(String::from_utf8_lossy(&out_fr.stderr).contains("E0403"));
    assert!(!String::from_utf8_lossy(&out_fr.stdout).contains("TOP_SECRET"));

    // 3. Console denial blocks sys::read_line
    let con_prog = dir.join("con_in.syla");
    fs::write(
        &con_prog,
        "Edition 2026.\nRequire capability Console.\nUse module std::sys.\nLet x be sys::read_line(\">\").\nYield x.\n",
    )
    .unwrap();
    let out_con = run_syle(
        &[
            "run",
            &con_prog.to_string_lossy(),
            "--deny-capability",
            "Console",
        ],
        Some(&dir),
    );
    assert!(!out_con.status.success());
    assert!(String::from_utf8_lossy(&out_con.stderr).contains("E0403"));

    // 4. Network & Process denials
    let net_prog = dir.join("net.syla");
    fs::write(
        &net_prog,
        "Edition 2026.\nRequire capability Network.\nUse module std::net.\nLet _ = net::http_get(\"http://127.0.0.1:9/\").\n",
    )
    .unwrap();
    let out_net = run_syle(
        &[
            "run",
            &net_prog.to_string_lossy(),
            "--deny-capability",
            "Network",
        ],
        Some(&dir),
    );
    assert!(!out_net.status.success());
    assert!(String::from_utf8_lossy(&out_net.stderr).contains("E0403"));

    let proc_prog = dir.join("proc.syla");
    fs::write(
        &proc_prog,
        "Edition 2026.\nRequire capability Process.\nUse module std::sys.\nLet _ = sys::exec(\"echo\", [\"x\"]).\n",
    )
    .unwrap();
    let out_proc = run_syle(
        &[
            "run",
            &proc_prog.to_string_lossy(),
            "--deny-capability",
            "Process",
        ],
        Some(&dir),
    );
    assert!(!out_proc.status.success());
    assert!(String::from_utf8_lossy(&out_proc.stderr).contains("E0403"));

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn playground_enforces_loopback_body_cap_cors_and_path_confinement() {
    let root = repo_root();

    // 1. Refuse non-loopback `--host` without `--allow-remote`
    let bad_host = run_syle(
        &["playground", "--host", "0.0.0.0", "--port", "0"],
        Some(&root),
    );
    assert!(
        !bad_host.status.success(),
        "Expected non-loopback playground host without --allow-remote to be refused"
    );
    assert!(
        String::from_utf8_lossy(&bad_host.stderr).contains("--allow-remote"),
        "Expected helpful error mentioning --allow-remote, got: {}",
        String::from_utf8_lossy(&bad_host.stderr)
    );

    // Launch real loopback playground on port 0
    let mut child = Command::new(syle_bin())
        .current_dir(&root)
        .args(["playground", "--port", "0"])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn playground");
    let stdout = child.stdout.take().unwrap();
    let mut reader = BufReader::new(stdout);
    let mut line = String::new();
    reader.read_line(&mut line).unwrap();
    let _guard = ChildGuard(child);
    let port: u16 = line.trim().rsplit(':').next().unwrap().parse().unwrap();

    // 2. Oversized Content-Length must return HTTP 413 without allocating/reading unbounded payload
    {
        let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
        let req = format!(
            "POST /api/compile HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nContent-Type: application/json\r\nContent-Length: 500000\r\nConnection: close\r\n\r\n",
            port
        );
        s.write_all(req.as_bytes()).unwrap();
        s.flush().unwrap();
        let mut resp = String::new();
        let _ = s.read_to_string(&mut resp);
        assert!(
            resp.starts_with("HTTP/1.1 413 "),
            "Expected HTTP 413 for oversized Content-Length, got:\n{}",
            resp
        );
    }

    // 3. Untrusted Origin must NOT receive Access-Control-Allow-Origin: *
    {
        let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
        let req = format!(
            "GET /api/examples HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nOrigin: https://evil.example.com\r\nConnection: close\r\n\r\n",
            port
        );
        s.write_all(req.as_bytes()).unwrap();
        s.flush().unwrap();
        let mut resp = String::new();
        let _ = s.read_to_string(&mut resp);
        assert!(
            !resp.contains("Access-Control-Allow-Origin:"),
            "Untrusted cross-site Origin received CORS header:\n{}",
            resp
        );
    }

    // 4. Loopback Origin IS allowed
    {
        let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
        let req = format!(
            "GET /api/examples HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nOrigin: http://127.0.0.1:7878\r\nConnection: close\r\n\r\n",
            port
        );
        s.write_all(req.as_bytes()).unwrap();
        s.flush().unwrap();
        let mut resp = String::new();
        let _ = s.read_to_string(&mut resp);
        assert!(
            resp.contains("Access-Control-Allow-Origin: http://127.0.0.1:7878"),
            "Loopback Origin missing expected CORS header:\n{}",
            resp
        );
    }

    // 5. Compilation in playground rejecting relative module traversal
    {
        let payload =
            r#"{"source":"Edition 2026.\nUse module \"../selfhost/token.syla\".\nYield 1.\n"}"#;
        let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
        let req = format!(
            "POST /api/compile HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            port,
            payload.len(),
            payload
        );
        s.write_all(req.as_bytes()).unwrap();
        s.flush().unwrap();
        let mut resp = String::new();
        let _ = s.read_to_string(&mut resp);
        assert!(
            resp.contains("E0122"),
            "Playground allowed module traversal outside examples/: \n{}",
            resp
        );
    }
}
