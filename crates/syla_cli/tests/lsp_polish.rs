//! End-to-end stdio JSON-RPC 2.0 tests for M6 LSP polish:
//! scope-aware locals, imported module symbols, record fields & trait methods,
//! choice variants, cross-file live diagnostics propagation, and framing/UTF-8 resilience.

use std::fs;
use std::io::{BufReader, BufWriter, Write};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};

use syla_lsp::json::{JsonValue, parse_json};
use syla_lsp::position::path_to_uri;
use syla_lsp::{read_lsp_message, write_lsp_message};

fn temp_dir(prefix: &str) -> PathBuf {
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let p = std::env::temp_dir().join(format!(
        "{}_{}_{}",
        prefix,
        std::process::id(),
        SEQ.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = fs::remove_dir_all(&p);
    fs::create_dir_all(&p).expect("create temp workspace");
    p
}

fn syla_bin() -> &'static str {
    env!("CARGO_BIN_EXE_syla")
}

#[test]
fn lsp_stdio_completion_cross_file_diagnostics_and_navigation() {
    let root = temp_dir("syla_lsp_polish_stdio");
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(
        root.join("syla.toml"),
        "[package]\nname = \"polish_app\"\nversion = \"0.1.0\"\nedition = \"2026\"\nentry = \"src/main.syla\"\n",
    )
    .unwrap();

    let helper_path = root.join("src").join("helper.syla");
    let main_path = root.join("src").join("main.syla");

    let helper_src = "\
Edition 2026.
Module helper.
public record Box {
    weight: Integer,
    tag: String,
}
public choice Mode {
    Fast(Integer),
    Slow,
}
public trait Tag {
    fn label(self) -> String.
}
impl Tag for Box {
    public fn label(self) -> String {
        return self.tag.
    }
}
public fn build_box() -> Box {
    return Box { weight: 9, tag: \"crate\" }.
}
private fn internal_secret() -> Integer {
    return 42.
}
";
    let main_src = "\
Edition 2026.
Use module helper as h.
Define function alpha(arg_one: Integer) returning Integer:
    Let local_num be arg_one + 1.
    Let b be h::build_box().
    Return b.weight.
End.
Define function beta(beta_only: Integer) returning Integer:
    Return beta_only.
End.
";
    fs::write(&helper_path, helper_src).unwrap();
    fs::write(&main_path, main_src).unwrap();

    let root_uri = path_to_uri(&root);
    let helper_uri = path_to_uri(&helper_path);
    let main_uri = path_to_uri(&main_path);

    let mut child = Command::new(syla_bin())
        .arg("lsp")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn syla lsp");

    let mut stdin = BufWriter::new(child.stdin.take().unwrap());
    let mut stdout = BufReader::new(child.stdout.take().unwrap());

    let send = |w: &mut BufWriter<_>, val: JsonValue| {
        write_lsp_message(w, &val.to_json_string()).expect("write LSP frame");
    };
    let recv = |r: &mut BufReader<_>| -> JsonValue {
        let raw = read_lsp_message(r)
            .expect("read LSP frame")
            .expect("unexpected EOF from syla lsp");
        parse_json(&raw).expect("parse JSON-RPC message")
    };

    // 1. initialize -> check trigger characters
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
    let triggers: Vec<&str> = init_resp
        .get("result")
        .unwrap()
        .get("capabilities")
        .unwrap()
        .get("completionProvider")
        .unwrap()
        .get("triggerCharacters")
        .unwrap()
        .as_array()
        .unwrap()
        .iter()
        .filter_map(JsonValue::as_str)
        .collect();
    assert!(triggers.contains(&".") && triggers.contains(&":"), "{:?}", triggers);

    send(
        &mut stdin,
        JsonValue::object([
            ("jsonrpc", JsonValue::String("2.0".into())),
            ("method", JsonValue::String("initialized".into())),
            ("params", JsonValue::object(Vec::<(String, JsonValue)>::new())),
        ]),
    );

    // 2. Open clean main.syla -> 0 diagnostics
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
                        ("languageId", JsonValue::String("syla".into())),
                        ("version", JsonValue::Int(1)),
                        ("text", JsonValue::String(main_src.into())),
                    ]),
                )]),
            ),
        ]),
    );
    let open_diag = recv(&mut stdout);
    assert!(
        open_diag
            .get("params")
            .unwrap()
            .get("diagnostics")
            .unwrap()
            .as_array()
            .unwrap()
            .is_empty(),
        "expected clean open diagnostics: {:?}",
        open_diag
    );

    // Helper closure for didChange
    let mut version = 2i64;
    let mut change_doc = |w: &mut BufWriter<_>, uri: &str, text: &str| {
        let v = version;
        version += 1;
        send(
            w,
            JsonValue::object([
                ("jsonrpc", JsonValue::String("2.0".into())),
                ("method", JsonValue::String("textDocument/didChange".into())),
                (
                    "params",
                    JsonValue::object([
                        (
                            "textDocument",
                            JsonValue::object([
                                ("uri", JsonValue::String(uri.into())),
                                ("version", JsonValue::Int(v)),
                            ]),
                        ),
                        (
                            "contentChanges",
                            JsonValue::Array(vec![JsonValue::object([(
                                "text",
                                JsonValue::String(text.into()),
                            )])]),
                        ),
                    ]),
                ),
            ]),
        );
    };

    // 3. Scope-aware local completion inside `alpha`
    change_doc(
        &mut stdin,
        &main_uri,
        &main_src.replace("Return b.weight.", "Return "),
    );
    let _ = recv(&mut stdout);
    send(
        &mut stdin,
        JsonValue::object([
            ("jsonrpc", JsonValue::String("2.0".into())),
            ("id", JsonValue::Int(2)),
            ("method", JsonValue::String("textDocument/completion".into())),
            (
                "params",
                JsonValue::object([
                    (
                        "textDocument",
                        JsonValue::object([("uri", JsonValue::String(main_uri.clone()))]),
                    ),
                    (
                        "position",
                        JsonValue::object([
                            ("line", JsonValue::Int(5)),
                            ("character", JsonValue::Int(11)),
                        ]),
                    ),
                ]),
            ),
        ]),
    );
    let local_labels: Vec<String> = recv(&mut stdout)
        .get("result")
        .unwrap()
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|x| x.get("label").and_then(JsonValue::as_str).map(String::from))
        .collect();
    assert!(local_labels.iter().any(|l| l == "arg_one"), "{:?}", local_labels);
    assert!(local_labels.iter().any(|l| l == "local_num"), "{:?}", local_labels);
    assert!(
        !local_labels.iter().any(|l| l == "beta_only"),
        "other function's param should not appear inside alpha: {:?}",
        local_labels
    );

    // 4. Imported module symbol completion `h::`
    change_doc(
        &mut stdin,
        &main_uri,
        &main_src.replace("Return b.weight.", "Return h::"),
    );
    let _ = recv(&mut stdout);
    send(
        &mut stdin,
        JsonValue::object([
            ("jsonrpc", JsonValue::String("2.0".into())),
            ("id", JsonValue::Int(3)),
            ("method", JsonValue::String("textDocument/completion".into())),
            (
                "params",
                JsonValue::object([
                    (
                        "textDocument",
                        JsonValue::object([("uri", JsonValue::String(main_uri.clone()))]),
                    ),
                    (
                        "position",
                        JsonValue::object([
                            ("line", JsonValue::Int(5)),
                            ("character", JsonValue::Int(14)),
                        ]),
                    ),
                ]),
            ),
        ]),
    );
    let mod_labels: Vec<String> = recv(&mut stdout)
        .get("result")
        .unwrap()
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|x| x.get("label").and_then(JsonValue::as_str).map(String::from))
        .collect();
    assert!(mod_labels.iter().any(|l| l == "build_box"), "{:?}", mod_labels);
    assert!(mod_labels.iter().any(|l| l == "Box"), "{:?}", mod_labels);
    assert!(mod_labels.iter().any(|l| l == "Mode"), "{:?}", mod_labels);
    assert!(
        !mod_labels.iter().any(|l| l == "internal_secret"),
        "{:?}",
        mod_labels
    );

    // 5. Record field + trait method completion on `b.`
    change_doc(
        &mut stdin,
        &main_uri,
        &main_src.replace("Return b.weight.", "Let m be b.\n    Return 0."),
    );
    let _ = recv(&mut stdout);
    send(
        &mut stdin,
        JsonValue::object([
            ("jsonrpc", JsonValue::String("2.0".into())),
            ("id", JsonValue::Int(4)),
            ("method", JsonValue::String("textDocument/completion".into())),
            (
                "params",
                JsonValue::object([
                    (
                        "textDocument",
                        JsonValue::object([("uri", JsonValue::String(main_uri.clone()))]),
                    ),
                    (
                        "position",
                        JsonValue::object([
                            ("line", JsonValue::Int(5)),
                            ("character", JsonValue::Int(15)),
                        ]),
                    ),
                ]),
            ),
        ]),
    );
    let dot_labels: Vec<String> = recv(&mut stdout)
        .get("result")
        .unwrap()
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|x| x.get("label").and_then(JsonValue::as_str).map(String::from))
        .collect();
    assert!(dot_labels.iter().any(|l| l == "weight"), "{:?}", dot_labels);
    assert!(dot_labels.iter().any(|l| l == "tag"), "{:?}", dot_labels);
    assert!(dot_labels.iter().any(|l| l == "label"), "{:?}", dot_labels);

    // 6. Choice variants completion on `h::Mode::`
    change_doc(
        &mut stdin,
        &main_uri,
        &main_src.replace("Return b.weight.", "Let md be h::Mode::"),
    );
    let _ = recv(&mut stdout);
    send(
        &mut stdin,
        JsonValue::object([
            ("jsonrpc", JsonValue::String("2.0".into())),
            ("id", JsonValue::Int(5)),
            ("method", JsonValue::String("textDocument/completion".into())),
            (
                "params",
                JsonValue::object([
                    (
                        "textDocument",
                        JsonValue::object([("uri", JsonValue::String(main_uri.clone()))]),
                    ),
                    (
                        "position",
                        JsonValue::object([
                            ("line", JsonValue::Int(5)),
                            ("character", JsonValue::Int(23)),
                        ]),
                    ),
                ]),
            ),
        ]),
    );
    let mode_labels: Vec<String> = recv(&mut stdout)
        .get("result")
        .unwrap()
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|x| x.get("label").and_then(JsonValue::as_str).map(String::from))
        .collect();
    assert!(mode_labels.iter().any(|l| l == "Fast"), "{:?}", mode_labels);
    assert!(mode_labels.iter().any(|l| l == "Slow"), "{:?}", mode_labels);

    // 7. Restore clean main.syla, open helper.syla with breaking rename -> main receives diagnostics automatically
    change_doc(&mut stdin, &main_uri, main_src);
    let restored = recv(&mut stdout);
    assert!(
        restored
            .get("params")
            .unwrap()
            .get("diagnostics")
            .unwrap()
            .as_array()
            .unwrap()
            .is_empty()
    );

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
                        ("uri", JsonValue::String(helper_uri.clone())),
                        ("languageId", JsonValue::String("syla".into())),
                        ("version", JsonValue::Int(1)),
                        (
                            "text",
                            JsonValue::String(helper_src.replace("build_box", "build_other")),
                        ),
                    ]),
                )]),
            ),
        ]),
    );
    let n1 = recv(&mut stdout);
    let n2 = recv(&mut stdout);
    let main_notif = [n1, n2]
        .into_iter()
        .find(|m| {
            m.get("params")
                .and_then(|p| p.get("uri"))
                .and_then(JsonValue::as_str)
                == Some(main_uri.as_str())
        })
        .expect("main.syla should receive dependent diagnostics update");
    assert!(
        !main_notif
            .get("params")
            .unwrap()
            .get("diagnostics")
            .unwrap()
            .as_array()
            .unwrap()
            .is_empty(),
        "main.syla should report broken helper symbol"
    );

    // Fix helper.syla -> main.syla clears diagnostics cleanly!
    change_doc(&mut stdin, &helper_uri, helper_src);
    let f1 = recv(&mut stdout);
    let f2 = recv(&mut stdout);
    let main_fixed = [f1, f2]
        .into_iter()
        .find(|m| {
            m.get("params")
                .and_then(|p| p.get("uri"))
                .and_then(JsonValue::as_str)
                == Some(main_uri.as_str())
        })
        .expect("main.syla should receive cleared diagnostics update");
    assert!(
        main_fixed
            .get("params")
            .unwrap()
            .get("diagnostics")
            .unwrap()
            .as_array()
            .unwrap()
            .is_empty(),
        "expected cleared diagnostics on main.syla after fixing helper.syla: {:?}",
        main_fixed
    );

    // Clean shutdown
    send(
        &mut stdin,
        JsonValue::object([
            ("jsonrpc", JsonValue::String("2.0".into())),
            ("id", JsonValue::Int(99)),
            ("method", JsonValue::String("shutdown".into())),
            ("params", JsonValue::Null),
        ]),
    );
    let shut = recv(&mut stdout);
    assert_eq!(shut.get("id").unwrap().as_i64(), Some(99));
    send(
        &mut stdin,
        JsonValue::object([
            ("jsonrpc", JsonValue::String("2.0".into())),
            ("method", JsonValue::String("exit".into())),
        ]),
    );
    drop(stdin);
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success(), "LSP failed cleanly exit: {:?}", out.status);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn lsp_stdio_malformed_utf8_and_truncated_framing_resilience() {
    let mut child = Command::new(syla_bin())
        .arg("lsp")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn syla lsp");

    let mut stdin = BufWriter::new(child.stdin.take().unwrap());
    let mut stdout = BufReader::new(child.stdout.take().unwrap());

    // 1. Raw invalid UTF-8 payload framed over stdio -> receives -32700 parse error without crashing
    let invalid_bytes: &[u8] = b"{\"method\":\xff\xfe}";
    write!(stdin, "Content-Length: {}\r\n\r\n", invalid_bytes.len()).unwrap();
    stdin.write_all(invalid_bytes).unwrap();
    stdin.flush().unwrap();

    let raw_err = read_lsp_message(&mut stdout)
        .expect("read error frame")
        .expect("unexpected EOF after invalid UTF-8");
    let err_json = parse_json(&raw_err).expect("valid JSON-RPC error response");
    assert_eq!(
        err_json
            .get("error")
            .unwrap()
            .get("code")
            .unwrap()
            .as_i64(),
        Some(-32700)
    );

    // 2. Server still handles `initialize` cleanly afterwards
    write_lsp_message(
        &mut stdin,
        r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}"#,
    )
    .unwrap();
    let init = parse_json(
        &read_lsp_message(&mut stdout)
            .expect("read init")
            .expect("unexpected EOF after init"),
    )
    .unwrap();
    assert_eq!(init.get("id").unwrap().as_i64(), Some(1));

    // 3. Truncated Content-Length payload then EOF -> exits gracefully without Rust panic
    write!(stdin, "Content-Length: 200\r\n\r\n{{\"jsonrpc\":\"2.0\"").unwrap();
    stdin.flush().unwrap();
    drop(stdin);

    let out = child.wait_with_output().unwrap();
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        !stderr.contains("panicked at"),
        "LSP panicked on truncated frame:\n{}",
        stderr
    );
}
