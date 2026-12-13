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

use syla_lsp::LspServerState;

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

fn run_syla(args: &[&str], cwd: Option<&Path>) -> std::process::Output {
    let mut cmd = Command::new(syla_bin());
    if let Some(d) = cwd {
        cmd.current_dir(d);
    }
    cmd.args(args).output().expect("execute syla binary")
}

#[test]
fn cli_and_lsp_reject_module_path_traversal_with_e0122() {
    let base = unique_temp_dir("syla_mod_escape");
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
        proj.join("syla.toml"),
        "[package]\nname = \"proj\"\nversion = \"0.1.0\"\nedition = \"2026\"\nentry = \"src/main.syla\"\n\n[paths]\nmodule_paths = [\"src\"]\n",
    )
    .unwrap();

    let main_syl = src.join("main.syla");
    let traversal_src = "Edition 2026.\nUse module \"../../secret.syla\".\nYield 1.\n";
    fs::write(&main_syl, traversal_src).unwrap();

    // 1. CLI `syla check` must reject with E0122
    let chk = run_syla(&["check", &main_syl.to_string_lossy()], Some(&proj));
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
        r#"{{"jsonrpc":"2.0","method":"textDocument/didOpen","params":{{"textDocument":{{"uri":"{}","languageId":"syla","version":1,"text":{}}}}}}}"#,
        uri,
        syla_lsp::json::JsonValue::String(traversal_src.into())
    );
    let msgs = syla_lsp::handle_message(&mut state, &did_open);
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
    let dir = unique_temp_dir("syla_cap_denial");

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
    let out_fw = run_syla(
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
    let out_fr = run_syla(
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
    let out_con = run_syla(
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
    let out_net = run_syla(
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
    let out_proc = run_syla(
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
    let bad_host = run_syla(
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
    let mut child = Command::new(syla_bin())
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

    // 6. Request header limit (> 64 KiB -> HTTP 431)
    {
        let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
        let big_hdr = "X-Pad: ".to_string() + &"a".repeat(70 * 1024);
        let req = format!(
            "GET /api/examples HTTP/1.1\r\nHost: 127.0.0.1:{}\r\n{}\r\nConnection: close\r\n\r\n",
            port, big_hdr
        );
        let _ = s.write_all(req.as_bytes());
        let _ = s.flush();
        let mut resp = String::new();
        let _ = s.read_to_string(&mut resp);
        assert!(
            resp.starts_with("HTTP/1.1 431 "),
            "Expected HTTP 431 for oversized headers, got:\n{}",
            resp
        );
    }

    // 7. Malformed JSON POST /api/compile -> HTTP 400
    {
        let payload = "{not-valid-json";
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
            resp.starts_with("HTTP/1.1 400 "),
            "Expected HTTP 400 for malformed JSON body, got:\n{}",
            resp
        );
    }

    // 8. Deceptive Origin trying prefix bypass (`http://localhost.evil.com`) must NOT get CORS header
    {
        let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
        let req = format!(
            "GET /api/examples HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nOrigin: http://localhost.evil.com\r\nConnection: close\r\n\r\n",
            port
        );
        s.write_all(req.as_bytes()).unwrap();
        s.flush().unwrap();
        let mut resp = String::new();
        let _ = s.read_to_string(&mut resp);
        assert!(
            !resp.contains("Access-Control-Allow-Origin:"),
            "Prefix-spoofed Origin unexpectedly received CORS header:\n{}",
            resp
        );
    }
}

fn create_dir_link_or_junction(link: &Path, target: &Path) -> bool {
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(target, link).is_ok()
    }
    #[cfg(windows)]
    {
        if std::os::windows::fs::symlink_dir(target, link).is_ok() {
            return true;
        }
        Command::new("cmd")
            .args([
                "/c",
                "mklink",
                "/J",
                &link.to_string_lossy(),
                &target.to_string_lossy(),
            ])
            .output()
            .is_ok_and(|o| o.status.success())
    }
}

#[test]
fn python_host_explicit_isolation_and_all_capability_denials() {
    let dir = unique_temp_dir("syla_py_iso_caps");

    // 1. PythonHost is isolated from Process for BOTH py::eval_json and py::call
    for (name, call) in [
        ("eval", r#"py::eval_json("1 + 1", "{}")"#),
        ("call", r#"py::call("math", "sqrt", "[9]")"#),
    ] {
        let p = dir.join(format!("proc_only_{}.syla", name));
        fs::write(
            &p,
            format!(
                "Edition 2026.\nRequire capability Process.\nUse module std::py.\nLet r be {}.\nYield r.\n",
                call
            ),
        )
        .unwrap();
        let chk = run_syla(&["check", &p.to_string_lossy()], Some(&dir));
        assert!(
            !chk.status.success(),
            "Process capability must not imply PythonHost for {}",
            name
        );
        let msg = format!(
            "{}{}",
            String::from_utf8_lossy(&chk.stdout),
            String::from_utf8_lossy(&chk.stderr)
        );
        assert!(
            msg.contains("E0401") && msg.contains("PythonHost"),
            "Expected E0401 mentioning PythonHost, got:\n{}",
            msg
        );
    }

    // 2. Runtime --deny-capability PythonHost returns E0403 before invoking Python
    let py_ok = dir.join("py_cap.syla");
    fs::write(
        &py_ok,
        "Edition 2026.\nRequire capability PythonHost.\nUse module std::py.\nLet r be py::eval_json(\"1 + 2\", \"{}\").\nYield r.\n",
    )
    .unwrap();
    let py_denied = run_syla(
        &[
            "run",
            &py_ok.to_string_lossy(),
            "--deny-capability",
            "PythonHost",
        ],
        Some(&dir),
    );
    assert!(!py_denied.status.success());
    assert!(
        String::from_utf8_lossy(&py_denied.stderr).contains("E0403"),
        "{}",
        String::from_utf8_lossy(&py_denied.stderr)
    );

    // 3. Manifest [capabilities] allow-list excluding PythonHost rejects it via E0401,
    //    and [capabilities].deny = ["PythonHost"] rejects it via E0403
    let allow_proj = dir.join("manifest_allow");
    fs::create_dir_all(&allow_proj).unwrap();
    fs::write(
        allow_proj.join("syla.toml"),
        "[package]\nname = \"py_guard\"\nversion = \"0.1.0\"\nedition = \"2026\"\n\n[capabilities]\nallow = [\"Console\", \"Process\"]\n",
    )
    .unwrap();
    fs::write(
        allow_proj.join("main.syla"),
        "Edition 2026.\nRequire capability PythonHost.\nUse module std::py.\nLet r be py::eval_json(\"1\", \"{}\").\nYield r.\n",
    )
    .unwrap();
    let m_out = run_syla(&["check", "main.syla"], Some(&allow_proj));
    assert!(!m_out.status.success());
    let m_msg = format!(
        "{}{}",
        String::from_utf8_lossy(&m_out.stdout),
        String::from_utf8_lossy(&m_out.stderr)
    );
    assert!(
        m_msg.contains("E0401") && m_msg.contains("PythonHost"),
        "Expected E0401 mentioning PythonHost:\n{}",
        m_msg
    );

    fs::write(
        allow_proj.join("syla.toml"),
        "[package]\nname = \"py_guard\"\nversion = \"0.1.0\"\nedition = \"2026\"\n\n[capabilities]\ndeny = [\"PythonHost\"]\n",
    )
    .unwrap();
    let m_deny = run_syla(&["check", "main.syla"], Some(&allow_proj));
    assert!(!m_deny.status.success());
    let m_deny_msg = format!(
        "{}{}",
        String::from_utf8_lossy(&m_deny.stdout),
        String::from_utf8_lossy(&m_deny.stderr)
    );
    assert!(
        m_deny_msg.contains("E0403"),
        "Expected E0403 for manifest deny:\n{}",
        m_deny_msg
    );

    // 4. Time, SystemEnv, Concurrency, and Ffi denials
    let cases = [
        (
            "Time",
            "Edition 2026.\nRequire capability Time.\nUse module std::time.\nYield time::now_millis().\n",
        ),
        (
            "SystemEnv",
            "Edition 2026.\nRequire capability SystemEnv.\nUse module std::sys.\nYield sys::env(\"PATH\").\n",
        ),
        (
            "Concurrency",
            "Edition 2026.\nRequire capability Concurrency.\nlet ch = Channel::bounded(2).\nYield 1.\n",
        ),
        (
            "Ffi",
            "Edition 2026.\nRequire capability Ffi.\nExtern \"C\" from \"./fake_local_lib.so\" fn fake(x: Integer) -> Integer.\nYield fake(1).\n",
        ),
    ];
    for (cap, src) in cases {
        let p = dir.join(format!("{}.syla", cap.to_lowercase()));
        fs::write(&p, src).unwrap();
        let out = run_syla(
            &["run", &p.to_string_lossy(), "--deny-capability", cap],
            Some(&dir),
        );
        assert!(!out.status.success(), "{} denial should fail", cap);
        let msg = format!(
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(msg.contains("E0403"), "Expected E0403 for {}: {}", cap, msg);
    }

    // 5. Bare & parent-traversal foreign library paths are rejected with E0415
    for bad_lib in ["bare_loader_lib", "../outside.so"] {
        let p = dir.join("ffi_bad_path.syla");
        fs::write(
            &p,
            format!(
                "Edition 2026.\nRequire capability Ffi.\nExtern \"C\" from {:?} fn fake(x: Integer) -> Integer.\nYield 1.\n",
                bad_lib
            ),
        )
        .unwrap();
        let chk = run_syla(&["check", &p.to_string_lossy()], Some(&dir));
        assert!(!chk.status.success());
        let msg = format!(
            "{}{}",
            String::from_utf8_lossy(&chk.stdout),
            String::from_utf8_lossy(&chk.stderr)
        );
        assert!(msg.contains("E0415"), "Expected E0415 for {:?}: {}", bad_lib, msg);
    }

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn module_symlink_escape_rejected_in_cli_and_lsp_with_e0122() {
    let base = unique_temp_dir("syla_sym_escape");
    let proj = base.join("proj");
    let src = proj.join("src");
    let outside = base.join("outside_secret");
    fs::create_dir_all(&src).unwrap();
    fs::create_dir_all(&outside).unwrap();
    fs::write(
        outside.join("secret.syla"),
        "Edition 2026.\npublic fn leaked() -> Integer { return 999. }\n",
    )
    .unwrap();
    fs::write(
        proj.join("syla.toml"),
        "[package]\nname = \"symproj\"\nversion = \"0.1.0\"\nedition = \"2026\"\nentry = \"src/main.syla\"\n\n[paths]\nmodule_paths = [\"src\"]\n",
    )
    .unwrap();

    let link_dir = src.join("escape_dir");
    if !create_dir_link_or_junction(&link_dir, &outside) {
        let _ = fs::remove_dir_all(&base);
        return;
    }

    let main_path = src.join("main.syla");
    let main_src = "Edition 2026.\nUse module escape_dir::secret.\nYield 1.\n";
    fs::write(&main_path, main_src).unwrap();

    // CLI check must reject escaping symlinked/junctioned module with E0122
    let chk = run_syla(&["check", &main_path.to_string_lossy()], Some(&proj));
    assert!(!chk.status.success(), "CLI allowed symlink module escape");
    let combined = format!(
        "{}{}",
        String::from_utf8_lossy(&chk.stdout),
        String::from_utf8_lossy(&chk.stderr)
    );
    assert!(
        combined.contains("E0122"),
        "Expected E0122 on symlink escape:\n{}",
        combined
    );

    // LSP must enforce the exact same E0122 confinement
    let mut state = LspServerState::default();
    let uri = syla_lsp::position::path_to_uri(&main_path);
    let did_open = syla_lsp::json::JsonValue::object([
        ("jsonrpc", syla_lsp::json::JsonValue::String("2.0".into())),
        (
            "method",
            syla_lsp::json::JsonValue::String("textDocument/didOpen".into()),
        ),
        (
            "params",
            syla_lsp::json::JsonValue::object([(
                "textDocument",
                syla_lsp::json::JsonValue::object([
                    ("uri", syla_lsp::json::JsonValue::String(uri)),
                    ("languageId", syla_lsp::json::JsonValue::String("syla".into())),
                    ("version", syla_lsp::json::JsonValue::Int(1)),
                    (
                        "text",
                        syla_lsp::json::JsonValue::String(main_src.into()),
                    ),
                ]),
            )]),
        ),
    ])
    .to_json_string();
    let resps = syla_lsp::handle_message(&mut state, &did_open);
    let lsp_out = resps.join("\n");
    assert!(
        lsp_out.contains("E0122"),
        "Expected E0122 from LSP symlink escape:\n{}",
        lsp_out
    );

    let _ = fs::remove_dir_all(&base);
}

#[test]
fn runtime_channel_task_and_c_allocation_limits_enforced() {
    let dir = unique_temp_dir("syla_alloc_limits");

    // 1. Channel::bounded bounds (0 and > MAX_CHANNEL_CAPACITY = 1_000_000) fail cleanly
    for cap in [0i64, 1_000_001i64] {
        let p = dir.join(format!("ch_{}.syla", cap));
        fs::write(
            &p,
            format!(
                "Edition 2026.\nRequire capability Concurrency.\nlet ch = Channel::bounded({}).\nYield 1.\n",
                cap
            ),
        )
        .unwrap();
        let out = run_syla(&["run", &p.to_string_lossy()], Some(&dir));
        assert!(
            !out.status.success(),
            "Channel::bounded({}) unexpectedly succeeded",
            cap
        );
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(
            err.contains("Channel::bounded capacity must be between 1 and"),
            "Unexpected error for cap {}: {}",
            cap,
            err
        );
    }

    // 2. TaskScope::run_limited (< 1 or > MAX_ACTIVE_TASKS = 1024) returns structured Err without spawning
    for limit in [0i64, 1025i64] {
        let ts_path = dir.join(format!("task_limit_{}.syla", limit));
        fs::write(
            &ts_path,
            format!(
                "Edition 2026.\nRequire capability Concurrency.\nlet r = TaskScope::run_limited({}, fn(s) {{ return 0. }}).\nYield r.\n",
                limit
            ),
        )
        .unwrap();
        let ts_out = run_syla(&["run", &ts_path.to_string_lossy()], Some(&dir));
        assert!(
            ts_out.status.success(),
            "TaskScope::run_limited({}) crashed: {}",
            limit,
            String::from_utf8_lossy(&ts_out.stderr)
        );
        let ts_stdout = String::from_utf8_lossy(&ts_out.stdout);
        assert!(
            ts_stdout.contains("Err(")
                && ts_stdout.contains("TaskScope::run_limited max_tasks must be between 1 and"),
            "Expected structured Err for TaskScope::run_limited({}), got stdout: {}",
            limit,
            ts_stdout
        );
    }

    // 3. Native C runtime SYLA_MAX_ALLOC_BYTES enforcement via selfhost/syla0/rt.c
    if syla_codegen::c99::find_c_compiler().is_none() {
        if syla_diagnostics::require_cc_strict() {
            panic!("SYLA_REQUIRE_CC=1 is set, but no host C compiler was found");
        }
        let _ = fs::remove_dir_all(&dir);
        return;
    }

    let rt_dir = repo_root().join("selfhost").join("syla0");
    let rt_c = rt_dir.join("rt.c");
    let c_harness = dir.join("alloc_guard.c");
    fs::write(
        &c_harness,
        "#include \"rt.h\"\n#include <stdio.h>\nint main(void) {\n    void *p = syla_alloc(512);\n    puts(p ? \"allocated\" : \"null\");\n    return 0;\n}\n",
    )
    .unwrap();
    let exe = dir.join(if cfg!(windows) {
        "alloc_guard.exe"
    } else {
        "alloc_guard"
    });
    let obj_dir = dir.join("obj");
    syla_codegen::c99::compile_c_executable(&[&c_harness, &rt_c], &rt_dir, &obj_dir, &exe)
        .expect("compile SYLA_MAX_ALLOC_BYTES guard binary");

    let exceeded = Command::new(&exe)
        .env("SYLA_MAX_ALLOC_BYTES", "128")
        .output()
        .expect("run alloc_guard under limit");
    assert_eq!(exceeded.status.code(), Some(70));
    let ex_err = String::from_utf8_lossy(&exceeded.stderr);
    assert!(
        ex_err.contains("SYLA_MAX_ALLOC_BYTES exceeded"),
        "Expected SYLA_MAX_ALLOC_BYTES trap message, got: {}",
        ex_err
    );

    let within = Command::new(&exe)
        .env("SYLA_MAX_ALLOC_BYTES", "4096")
        .output()
        .expect("run alloc_guard within limit");
    assert!(within.status.success());

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn tampered_cache_and_cache_symlink_escape_handled_safely() {
    let base = unique_temp_dir("syla_cache_sec");
    let proj = base.join("proj");
    let outside_cache = base.join("outside_cache");
    fs::create_dir_all(&proj).unwrap();
    fs::create_dir_all(&outside_cache).unwrap();

    fs::write(
        proj.join("syla.toml"),
        "[package]\nname = \"cachesec\"\nversion = \"0.1.0\"\nedition = \"2026\"\n",
    )
    .unwrap();
    fs::write(
        proj.join("main.syla"),
        "Edition 2026.\nLet x be 21 * 2.\nYield x.\n",
    )
    .unwrap();

    // 1. Warm build, then tamper with same-length bytes in .bin, .parsed, .ir, and .meta
    let build1 = run_syla(
        &["build", "main.syla", "--target", "wasm", "-o", "a.wasm"],
        Some(&proj),
    );
    assert!(
        build1.status.success(),
        "{}",
        String::from_utf8_lossy(&build1.stderr)
    );
    let cache_dir = proj.join(".syla-cache");
    for entry in fs::read_dir(&cache_dir).into_iter().flatten().flatten() {
        let p = entry.path();
        if p.extension().and_then(|e| e.to_str()) == Some("bin") {
            let mut b = fs::read(&p).unwrap();
            if let Some(first) = b.first_mut() {
                *first ^= 0xff;
            }
            fs::write(&p, b).unwrap();
        }
    }
    for entry in fs::read_dir(cache_dir.join("modules"))
        .into_iter()
        .flatten()
        .flatten()
    {
        let p = entry.path();
        if p.is_file() {
            let mut b = fs::read(&p).unwrap();
            if let Some(last) = b.last_mut() {
                *last ^= 0x55;
            }
            fs::write(&p, b).unwrap();
        }
    }

    // Rebuilding after tampering must NOT emit corrupted output and must succeed cleanly
    let expected_wasm = fs::read(proj.join("a.wasm")).unwrap();
    let _ = fs::remove_file(proj.join("a.wasm"));
    let build2 = run_syla(
        &["build", "main.syla", "--target", "wasm", "-o", "b.wasm"],
        Some(&proj),
    );
    assert!(build2.status.success());
    assert_eq!(fs::read(proj.join("b.wasm")).unwrap(), expected_wasm);

    // 2. Replace .syla-cache with a symlink/junction outside project root -> zero files written outside
    let _ = fs::remove_dir_all(&cache_dir);
    if create_dir_link_or_junction(&cache_dir, &outside_cache) {
        let chk = run_syla(
            &["build", "main.syla", "--target", "wasm", "-o", "c.wasm"],
            Some(&proj),
        );
        let stderr = String::from_utf8_lossy(&chk.stderr);
        assert!(!stderr.contains("panicked at"), "panicked: {}", stderr);
        let leaked_entries: Vec<_> = fs::read_dir(&outside_cache)
            .unwrap()
            .filter_map(Result::ok)
            .collect();
        assert!(
            leaked_entries.is_empty(),
            "Cache wrote into symlinked target outside project root: {:?}",
            leaked_entries
        );
    }

    let _ = fs::remove_dir_all(&base);
}
