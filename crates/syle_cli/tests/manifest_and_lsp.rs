//! End-to-end tests for `syle init`, `syle.toml` manifest discovery, edition and
//! capability allow/deny enforcement, and real `syle lsp` stdio JSON-RPC transcripts.

use std::fs;
use std::io::{BufReader, BufWriter};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{SystemTime, UNIX_EPOCH};

use syle_lsp::json::{JsonValue, parse_json};
use syle_lsp::position::path_to_uri;
use syle_lsp::{read_lsp_message, write_lsp_message};

fn unique_temp_dir(prefix: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!("{}_{}_{}", prefix, std::process::id(), nanos));
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

fn syle_bin() -> &'static str {
    env!("CARGO_BIN_EXE_syle")
}

#[test]
fn cli_syle_init_scaffolds_project_and_runs_check_run_test() {
    let base = unique_temp_dir("syle_init_test");
    let proj = base.join("hello_app");

    let init_out = Command::new(syle_bin())
        .current_dir(&base)
        .args(["init", "hello_app"])
        .output()
        .expect("run syle init");
    assert!(
        init_out.status.success(),
        "syle init failed: {}",
        String::from_utf8_lossy(&init_out.stderr)
    );
    assert!(proj.join("syle.toml").is_file());
    assert!(proj.join("src").join("main.syla").is_file());
    assert!(proj.join("tests").join("basic_test.syla").is_file());
    assert!(proj.join(".gitignore").is_file());

    // Re-running `syle init` on an existing project must fail cleanly.
    let reinit_out = Command::new(syle_bin())
        .current_dir(&base)
        .args(["init", "hello_app"])
        .output()
        .expect("re-run syle init");
    assert!(!reinit_out.status.success());

    // Inside the project directory, `check`, `run`, and `test` work with no explicit file arg.
    let chk = Command::new(syle_bin())
        .current_dir(&proj)
        .arg("check")
        .output()
        .expect("run syle check");
    assert!(
        chk.status.success(),
        "syle check failed: {}",
        String::from_utf8_lossy(&chk.stderr)
    );

    let run = Command::new(syle_bin())
        .current_dir(&proj)
        .arg("run")
        .output()
        .expect("run syle run");
    assert!(
        run.status.success(),
        "syle run failed: {}",
        String::from_utf8_lossy(&run.stderr)
    );
    assert!(!String::from_utf8_lossy(&run.stdout).trim().is_empty());

    let tst = Command::new(syle_bin())
        .current_dir(&proj)
        .arg("test")
        .output()
        .expect("run syle test");
    assert!(
        tst.status.success(),
        "syle test failed: {}",
        String::from_utf8_lossy(&tst.stderr)
    );
    assert!(String::from_utf8_lossy(&tst.stdout).contains("1 passed, 0 failed"));

    let _ = fs::remove_dir_all(&base);
}

#[test]
fn manifest_upward_discovery_custom_module_paths_and_standalone_compat() {
    let base = unique_temp_dir("syle_manifest_paths");
    let proj = base.join("proj");
    fs::create_dir_all(proj.join("lib").join("shared")).unwrap();
    fs::create_dir_all(proj.join("src").join("nested").join("deep")).unwrap();

    fs::write(
        proj.join("syle.toml"),
        "[package]\nname = \"proj\"\nversion = \"0.1.0\"\nedition = \"2026\"\nentry = \"src/nested/deep/app.syla\"\n\n[paths]\nmodule_paths = [\"lib/shared\"]\n",
    )
    .unwrap();
    fs::write(
        proj.join("lib").join("shared").join("math_lib.syla"),
        "Edition 2026.\nModule MathLib.\nDefine function triple(x: Integer) returning Integer:\n    Return x * 3.\nEnd.\n",
    )
    .unwrap();
    let deep_app = proj.join("src").join("nested").join("deep").join("app.syla");
    fs::write(
        &deep_app,
        "Edition 2026.\nUse module math_lib.\nYield triple(14).\n",
    )
    .unwrap();

    let out = Command::new(syle_bin())
        .args(["run", deep_app.to_str().unwrap()])
        .output()
        .expect("run nested module app");
    assert!(
        out.status.success(),
        "Nested manifest run failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "42");

    // Standalone file outside any syle.toml keeps default compiler behavior.
    let standalone_dir = base.join("standalone");
    fs::create_dir_all(&standalone_dir).unwrap();
    let standalone = standalone_dir.join("free.syla");
    fs::write(
        &standalone,
        "Require capability FileRead.\nYield fs::exists(\"definitely_absent_syle_probe.txt\").\n",
    )
    .unwrap();
    let st_out = Command::new(syle_bin())
        .args(["run", standalone.to_str().unwrap()])
        .output()
        .expect("run standalone");
    assert!(
        st_out.status.success(),
        "Standalone run failed: {}",
        String::from_utf8_lossy(&st_out.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&st_out.stdout).trim(), "false");

    let _ = fs::remove_dir_all(&base);
}

#[test]
fn manifest_edition_mismatch_reports_e0160() {
    let base = unique_temp_dir("syle_edition_mismatch");
    fs::create_dir_all(base.join("src")).unwrap();
    fs::write(
        base.join("syle.toml"),
        "[package]\nname = \"ed_test\"\nversion = \"0.1.0\"\nedition = \"2026\"\nentry = \"src/main.syla\"\n",
    )
    .unwrap();
    fs::write(base.join("src").join("main.syla"), "Edition 2024.\nYield 1.\n").unwrap();

    let chk = Command::new(syle_bin())
        .current_dir(&base)
        .args(["check", "--diagnostic-format", "json"])
        .output()
        .expect("run check");
    assert!(!chk.status.success());
    let stdout = String::from_utf8_lossy(&chk.stdout);
    assert!(stdout.contains("\"E0160\""), "Expected E0160 JSON diagnostic, got: {}", stdout);

    let _ = fs::remove_dir_all(&base);
}

#[test]
fn manifest_capability_allow_and_deny_and_cli_runtime_deny_enforcement() {
    let base = unique_temp_dir("syle_cap_policy");

    // 1. Allowlist allows FileRead, rejects FileWrite with E0401
    let allow_proj = base.join("allow_proj");
    fs::create_dir_all(allow_proj.join("src")).unwrap();
    fs::write(
        allow_proj.join("syle.toml"),
        "[package]\nname = \"allow_proj\"\nversion = \"0.1.0\"\nedition = \"2026\"\nentry = \"src/main.syla\"\n\n[capabilities]\nallow = [\"Console\", \"FileRead\"]\ndeny = []\n",
    )
    .unwrap();
    let ok_file = allow_proj.join("src").join("ok.syla");
    fs::write(
        &ok_file,
        "Require capability FileRead.\nYield fs::exists(\"syle.toml\").\n",
    )
    .unwrap();
    let ok_run = Command::new(syle_bin())
        .current_dir(&allow_proj)
        .args(["run", ok_file.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(ok_run.status.success(), "{}", String::from_utf8_lossy(&ok_run.stderr));
    assert_eq!(String::from_utf8_lossy(&ok_run.stdout).trim(), "true");

    // Runtime CLI `--deny-capability=FileRead` overrides static declaration (E0403)
    let cli_deny = Command::new(syle_bin())
        .current_dir(&allow_proj)
        .args(["run", ok_file.to_str().unwrap(), "--deny-capability=FileRead"])
        .output()
        .unwrap();
    assert!(!cli_deny.status.success());
    assert!(
        String::from_utf8_lossy(&cli_deny.stderr).contains("E0403"),
        "Expected E0403 on CLI deny, got: {}",
        String::from_utf8_lossy(&cli_deny.stderr)
    );

    let disallowed_file = allow_proj.join("src").join("main.syla");
    fs::write(
        &disallowed_file,
        "Require capability FileWrite.\nYield 1.\n",
    )
    .unwrap();
    let chk_allow = Command::new(syle_bin())
        .current_dir(&allow_proj)
        .args(["check", "--diagnostic-format", "json"])
        .output()
        .unwrap();
    assert!(!chk_allow.status.success());
    let allow_json = String::from_utf8_lossy(&chk_allow.stdout);
    assert!(allow_json.contains("\"E0401\""), "Expected E0401, got: {}", allow_json);

    // 2. Denylist overrides allowlist with E0403
    let deny_proj = base.join("deny_proj");
    fs::create_dir_all(deny_proj.join("src")).unwrap();
    fs::write(
        deny_proj.join("syle.toml"),
        "[package]\nname = \"deny_proj\"\nversion = \"0.1.0\"\nedition = \"2026\"\nentry = \"src/main.syla\"\n\n[capabilities]\nallow = [\"Console\", \"FileWrite\"]\ndeny = [\"FileWrite\"]\n",
    )
    .unwrap();
    fs::write(
        deny_proj.join("src").join("main.syla"),
        "Require capability FileWrite.\nYield 1.\n",
    )
    .unwrap();
    let chk_deny = Command::new(syle_bin())
        .current_dir(&deny_proj)
        .args(["check", "--diagnostic-format", "json"])
        .output()
        .unwrap();
    assert!(!chk_deny.status.success());
    let deny_json = String::from_utf8_lossy(&chk_deny.stdout);
    assert!(deny_json.contains("\"E0403\""), "Expected E0403, got: {}", deny_json);

    // 3. Denying Console blocks `Yield` statically with E0403
    let deny_console = base.join("deny_console");
    fs::create_dir_all(deny_console.join("src")).unwrap();
    fs::write(
        deny_console.join("syle.toml"),
        "[package]\nname = \"deny_console\"\nversion = \"0.1.0\"\nedition = \"2026\"\nentry = \"src/main.syla\"\n\n[capabilities]\ndeny = [\"Console\"]\n",
    )
    .unwrap();
    fs::write(deny_console.join("src").join("main.syla"), "Yield 42.\n").unwrap();
    let chk_con = Command::new(syle_bin())
        .current_dir(&deny_console)
        .args(["check", "--diagnostic-format", "json"])
        .output()
        .unwrap();
    assert!(!chk_con.status.success());
    assert!(String::from_utf8_lossy(&chk_con.stdout).contains("\"E0403\""));

    let _ = fs::remove_dir_all(&base);
}

#[test]
fn real_syle_lsp_stdio_full_json_rpc_transcript() {
    let base = unique_temp_dir("syle_lsp_stdio");
    fs::create_dir_all(base.join("src")).unwrap();
    fs::write(
        base.join("syle.toml"),
        "[package]\nname = \"lsp_demo\"\nversion = \"0.1.0\"\nedition = \"2026\"\nentry = \"src/main.syla\"\n\n[paths]\nmodule_paths = [\"src\"]\n\n[capabilities]\nallow = [\"Console\", \"FileRead\"]\ndeny = [\"FileWrite\"]\n",
    )
    .unwrap();
    let helpers_path = base.join("src").join("helpers.syla");
    fs::write(
        &helpers_path,
        "Edition 2026.\nDefine function add_one(n: Integer) returning Integer:\n    Return n + 1.\nEnd.\n",
    )
    .unwrap();
    let main_path = base.join("src").join("main.syla");
    let main_src = "\
Edition 2026.
Use module helpers.
Require capability FileRead.
fn probe_file(p: String) -> Boolean {
return fs::exists(p).
}
Let mutable total be add_one(41).
Yield total.
Yield probe_file(\"syle.toml\").
";
    fs::write(&main_path, main_src).unwrap();

    let root_uri = path_to_uri(&base);
    let main_uri = path_to_uri(&main_path);
    let helpers_uri = path_to_uri(&helpers_path);

    let mut child = Command::new(syle_bin())
        .arg("lsp")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn `syle lsp`");

    let mut stdin = BufWriter::new(child.stdin.take().unwrap());
    let mut stdout = BufReader::new(child.stdout.take().unwrap());

    let send = |w: &mut BufWriter<_>, val: JsonValue| {
        let s = val.to_json_string();
        write_lsp_message(w, &s).expect("write LSP frame");
    };
    let recv = |r: &mut BufReader<_>| -> JsonValue {
        let raw = read_lsp_message(r)
            .expect("read LSP frame")
            .expect("unexpected EOF from syle lsp");
        parse_json(&raw).expect("parse LSP JSON")
    };

    // 1. initialize
    send(
        &mut stdin,
        JsonValue::object([
            ("jsonrpc", JsonValue::String("2.0".into())),
            ("id", JsonValue::Int(1)),
            ("method", JsonValue::String("initialize".into())),
            (
                "params",
                JsonValue::object([("rootUri", JsonValue::String(root_uri))]),
            ),
        ]),
    );
    let init_resp = recv(&mut stdout);
    assert_eq!(init_resp.get("id").unwrap().as_i64(), Some(1));
    let caps = init_resp.get("result").unwrap().get("capabilities").unwrap();
    assert_eq!(caps.get("hoverProvider").unwrap().as_bool(), Some(true));
    assert_eq!(caps.get("definitionProvider").unwrap().as_bool(), Some(true));
    assert_eq!(caps.get("documentFormattingProvider").unwrap().as_bool(), Some(true));

    // 2. initialized
    send(
        &mut stdin,
        JsonValue::object([
            ("jsonrpc", JsonValue::String("2.0".into())),
            ("method", JsonValue::String("initialized".into())),
            ("params", JsonValue::object(Vec::<(String, JsonValue)>::new())),
        ]),
    );

    // 3. textDocument/didOpen -> publishDiagnostics (clean)
    send(
        &mut stdin,
        JsonValue::object([
            ("jsonrpc", JsonValue::String("2.0".into())),
            ("method", JsonValue::String("textDocument/didOpen".into())),
            (
                "params",
                JsonValue::object([(
                    "textDocument",
                    JsonValue::object([
                        ("uri", JsonValue::String(main_uri.clone())),
                        ("languageId", JsonValue::String("syle".into())),
                        ("version", JsonValue::Int(1)),
                        ("text", JsonValue::String(main_src.into())),
                    ]),
                )]),
            ),
        ]),
    );
    let open_diag = recv(&mut stdout);
    assert_eq!(
        open_diag.get("method").unwrap().as_str(),
        Some("textDocument/publishDiagnostics")
    );
    assert!(
        open_diag
            .get("params")
            .unwrap()
            .get("diagnostics")
            .unwrap()
            .as_array()
            .unwrap()
            .is_empty(),
        "Expected clean initial diagnostics, got: {:?}",
        open_diag
    );

    // 4. textDocument/hover on `probe_file` (line 8, col 8) -> shows Boolean return & FileRead capability
    send(
        &mut stdin,
        JsonValue::object([
            ("jsonrpc", JsonValue::String("2.0".into())),
            ("id", JsonValue::Int(2)),
            ("method", JsonValue::String("textDocument/hover".into())),
            (
                "params",
                JsonValue::object([
                    ("textDocument", JsonValue::object([("uri", JsonValue::String(main_uri.clone()))])),
                    (
                        "position",
                        JsonValue::object([("line", JsonValue::Int(8)), ("character", JsonValue::Int(8))]),
                    ),
                ]),
            ),
        ]),
    );
    let hover_resp = recv(&mut stdout);
    assert_eq!(hover_resp.get("id").unwrap().as_i64(), Some(2));
    let hover_md = hover_resp
        .get("result")
        .unwrap()
        .get("contents")
        .unwrap()
        .get("value")
        .unwrap()
        .as_str()
        .unwrap();
    assert!(hover_md.contains("Boolean"), "Hover missing type: {}", hover_md);
    assert!(hover_md.contains("FileRead"), "Hover missing capability: {}", hover_md);

    // 5. textDocument/definition on `add_one` (line 6, col 22) -> jumps to helpers.syla
    send(
        &mut stdin,
        JsonValue::object([
            ("jsonrpc", JsonValue::String("2.0".into())),
            ("id", JsonValue::Int(3)),
            ("method", JsonValue::String("textDocument/definition".into())),
            (
                "params",
                JsonValue::object([
                    ("textDocument", JsonValue::object([("uri", JsonValue::String(main_uri.clone()))])),
                    (
                        "position",
                        JsonValue::object([("line", JsonValue::Int(6)), ("character", JsonValue::Int(22))]),
                    ),
                ]),
            ),
        ]),
    );
    let def_resp = recv(&mut stdout);
    assert_eq!(def_resp.get("id").unwrap().as_i64(), Some(3));
    let def_res = def_resp.get("result").unwrap();
    assert_eq!(def_res.get("uri").unwrap().as_str(), Some(helpers_uri.as_str()));
    assert_eq!(
        def_res
            .get("range")
            .unwrap()
            .get("start")
            .unwrap()
            .get("line")
            .unwrap()
            .as_i64(),
        Some(1)
    );

    // 6. textDocument/formatting -> formats unindented `return fs::exists(p).` inside `probe_file`
    send(
        &mut stdin,
        JsonValue::object([
            ("jsonrpc", JsonValue::String("2.0".into())),
            ("id", JsonValue::Int(4)),
            ("method", JsonValue::String("textDocument/formatting".into())),
            (
                "params",
                JsonValue::object([
                    ("textDocument", JsonValue::object([("uri", JsonValue::String(main_uri.clone()))])),
                    (
                        "options",
                        JsonValue::object([
                            ("tabSize", JsonValue::Int(4)),
                            ("insertSpaces", JsonValue::Bool(true)),
                        ]),
                    ),
                ]),
            ),
        ]),
    );
    let fmt_resp = recv(&mut stdout);
    assert_eq!(fmt_resp.get("id").unwrap().as_i64(), Some(4));
    let edits = fmt_resp.get("result").unwrap().as_array().unwrap();
    assert!(!edits.is_empty());
    let new_text = edits[0].get("newText").unwrap().as_str().unwrap();
    assert!(new_text.contains("    Return fs::exists(p).") || new_text.contains("    return fs::exists(p)."), "Unexpected formatted text:\n{}", new_text);

    // 7. textDocument/didChange introducing denied capability (E0403) + undefined var (E0201)
    let broken_src = "Edition 2026.\nRequire capability FileWrite.\nYield missing_var.\n";
    send(
        &mut stdin,
        JsonValue::object([
            ("jsonrpc", JsonValue::String("2.0".into())),
            ("method", JsonValue::String("textDocument/didChange".into())),
            (
                "params",
                JsonValue::object([
                    (
                        "textDocument",
                        JsonValue::object([
                            ("uri", JsonValue::String(main_uri.clone())),
                            ("version", JsonValue::Int(2)),
                        ]),
                    ),
                    (
                        "contentChanges",
                        JsonValue::Array(vec![JsonValue::object([(
                            "text",
                            JsonValue::String(broken_src.into()),
                        )])]),
                    ),
                ]),
            ),
        ]),
    );
    let change_diag = recv(&mut stdout);
    let diags = change_diag
        .get("params")
        .unwrap()
        .get("diagnostics")
        .unwrap()
        .as_array()
        .unwrap();
    let diag_codes: Vec<&str> = diags
        .iter()
        .filter_map(|d| d.get("code").and_then(JsonValue::as_str))
        .collect();
    assert!(
        diag_codes.contains(&"E0403") && diag_codes.contains(&"E0201"),
        "Expected E0403 & E0201 in LSP diagnostics, got: {:?}",
        diag_codes
    );

    // 8. shutdown -> result: null
    send(
        &mut stdin,
        JsonValue::object([
            ("jsonrpc", JsonValue::String("2.0".into())),
            ("id", JsonValue::Int(5)),
            ("method", JsonValue::String("shutdown".into())),
            ("params", JsonValue::Null),
        ]),
    );
    let shut_resp = recv(&mut stdout);
    assert_eq!(shut_resp.get("id").unwrap().as_i64(), Some(5));
    assert_eq!(shut_resp.get("result"), Some(&JsonValue::Null));

    // 9. exit -> process exits with code 0
    send(
        &mut stdin,
        JsonValue::object([
            ("jsonrpc", JsonValue::String("2.0".into())),
            ("method", JsonValue::String("exit".into())),
        ]),
    );
    drop(stdin);

    let status = child.wait().expect("wait for syle lsp");
    assert!(status.success(), "Expected exit 0 after shutdown+exit, got {:?}", status);

    let _ = fs::remove_dir_all(&base);
}

#[test]
fn real_syle_lsp_exit_without_shutdown_returns_nonzero() {
    let mut child = Command::new(syle_bin())
        .arg("lsp")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn `syle lsp`");

    let mut stdin = BufWriter::new(child.stdin.take().unwrap());
    let mut stdout = BufReader::new(child.stdout.take().unwrap());

    write_lsp_message(
        &mut stdin,
        &JsonValue::object([
            ("jsonrpc", JsonValue::String("2.0".into())),
            ("id", JsonValue::Int(1)),
            ("method", JsonValue::String("initialize".into())),
            ("params", JsonValue::object(Vec::<(String, JsonValue)>::new())),
        ])
        .to_json_string(),
    )
    .unwrap();
    let _ = read_lsp_message(&mut stdout).unwrap();

    write_lsp_message(
        &mut stdin,
        &JsonValue::object([
            ("jsonrpc", JsonValue::String("2.0".into())),
            ("method", JsonValue::String("exit".into())),
        ])
        .to_json_string(),
    )
    .unwrap();
    drop(stdin);

    let status = child.wait().expect("wait for syle lsp");
    assert!(!status.success(), "Expected non-zero exit when `exit` precedes `shutdown`");
}

#[test]
fn real_syle_lsp_stdio_completion_code_action_and_rename() {
    let base = std::env::temp_dir().join(format!("syle_lsp_v03_stdio_{}", std::process::id()));
    let _ = fs::remove_dir_all(&base);
    fs::create_dir_all(&base).unwrap();

    let file_path = base.join("v03.syla");
    let src = "Edition 2026.\nLet value be 10.\nSet value to 20.\nYield value.\n";
    fs::write(&file_path, src).unwrap();
    let uri = path_to_uri(&file_path);

    let mut child = Command::new(syle_bin())
        .arg("lsp")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn `syle lsp`");

    let mut stdin = BufWriter::new(child.stdin.take().unwrap());
    let mut stdout = BufReader::new(child.stdout.take().unwrap());

    let send = |w: &mut BufWriter<_>, v: JsonValue| {
        write_lsp_message(w, &v.to_json_string()).unwrap();
    };
    let recv = |r: &mut BufReader<_>| -> JsonValue {
        let s = read_lsp_message(r).unwrap().unwrap();
        parse_json(&s).unwrap()
    };

    // 1. initialize -> check v0.3 capabilities
    send(
        &mut stdin,
        JsonValue::object([
            ("jsonrpc", JsonValue::String("2.0".into())),
            ("id", JsonValue::Int(1)),
            ("method", JsonValue::String("initialize".into())),
            ("params", JsonValue::object(Vec::<(String, JsonValue)>::new())),
        ]),
    );
    let init_resp = recv(&mut stdout);
    let caps = init_resp.get("result").unwrap().get("capabilities").unwrap();
    assert!(caps.get("completionProvider").is_some());
    assert_eq!(caps.get("codeActionProvider").unwrap().as_bool(), Some(true));
    assert_eq!(caps.get("renameProvider").unwrap().as_bool(), Some(true));

    // 2. didOpen -> receives publishDiagnostics with E0205
    send(
        &mut stdin,
        JsonValue::object([
            ("jsonrpc", JsonValue::String("2.0".into())),
            ("method", JsonValue::String("textDocument/didOpen".into())),
            (
                "params",
                JsonValue::object([(
                    "textDocument",
                    JsonValue::object([
                        ("uri", JsonValue::String(uri.clone())),
                        ("version", JsonValue::Int(1)),
                        ("text", JsonValue::String(src.into())),
                    ]),
                )]),
            ),
        ]),
    );
    let _diag = recv(&mut stdout);

    // 3. completion -> includes Controlled English + `value`
    send(
        &mut stdin,
        JsonValue::object([
            ("jsonrpc", JsonValue::String("2.0".into())),
            ("id", JsonValue::Int(2)),
            ("method", JsonValue::String("textDocument/completion".into())),
            (
                "params",
                JsonValue::object([
                    ("textDocument", JsonValue::object([("uri", JsonValue::String(uri.clone()))])),
                    ("position", JsonValue::object([("line", JsonValue::Int(3)), ("character", JsonValue::Int(6))])),
                ]),
            ),
        ]),
    );
    let comp_resp = recv(&mut stdout);
    let comp_items = comp_resp.get("result").unwrap().as_array().unwrap();
    assert!(
        comp_items.iter().any(|i| i.get("label").and_then(JsonValue::as_str) == Some("value")),
        "Expected `value` in completions"
    );

    // 4. codeAction on line 2 (`Set value to 20.`) -> suggests `mutable value`
    send(
        &mut stdin,
        JsonValue::object([
            ("jsonrpc", JsonValue::String("2.0".into())),
            ("id", JsonValue::Int(3)),
            ("method", JsonValue::String("textDocument/codeAction".into())),
            (
                "params",
                JsonValue::object([
                    ("textDocument", JsonValue::object([("uri", JsonValue::String(uri.clone()))])),
                    (
                        "range",
                        JsonValue::object([
                            ("start", JsonValue::object([("line", JsonValue::Int(2)), ("character", JsonValue::Int(0))])),
                            ("end", JsonValue::object([("line", JsonValue::Int(2)), ("character", JsonValue::Int(16))])),
                        ]),
                    ),
                ]),
            ),
        ]),
    );
    let ca_resp = recv(&mut stdout);
    let ca_items = ca_resp.get("result").unwrap().as_array().unwrap();
    assert!(!ca_items.is_empty(), "Expected quickfix from codeAction");

    // 5. rename `value` -> `score`
    send(
        &mut stdin,
        JsonValue::object([
            ("jsonrpc", JsonValue::String("2.0".into())),
            ("id", JsonValue::Int(4)),
            ("method", JsonValue::String("textDocument/rename".into())),
            (
                "params",
                JsonValue::object([
                    ("textDocument", JsonValue::object([("uri", JsonValue::String(uri.clone()))])),
                    ("position", JsonValue::object([("line", JsonValue::Int(1)), ("character", JsonValue::Int(5))])),
                    ("newName", JsonValue::String("score".into())),
                ]),
            ),
        ]),
    );
    let ren_resp = recv(&mut stdout);
    let edits = ren_resp
        .get("result")
        .unwrap()
        .get("changes")
        .unwrap()
        .get(&uri)
        .unwrap()
        .as_array()
        .unwrap();
    assert_eq!(edits.len(), 3);

    // 6. shutdown + exit
    send(
        &mut stdin,
        JsonValue::object([
            ("jsonrpc", JsonValue::String("2.0".into())),
            ("id", JsonValue::Int(5)),
            ("method", JsonValue::String("shutdown".into())),
            ("params", JsonValue::Null),
        ]),
    );
    let _shut = recv(&mut stdout);
    send(
        &mut stdin,
        JsonValue::object([
            ("jsonrpc", JsonValue::String("2.0".into())),
            ("method", JsonValue::String("exit".into())),
        ]),
    );
    drop(stdin);
    let status = child.wait().expect("wait for syle lsp");
    assert!(status.success());

    let _ = fs::remove_dir_all(&base);
}

#[allow(dead_code)]
fn _keep_path_unused(_: &Path) {}
