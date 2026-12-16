//! Deterministic Language Server Protocol (LSP) implementation for SYLA (`.syla`).
//!
//! Zero external crate dependencies: implements Content-Length framed JSON-RPC 2.0
//! over stdio backed directly by `syla_diagnostics`, `syla_lexer`, `syla_parser`,
//! `syla_ast`, `syla_sema`, and `syla_safety`.

pub mod analysis;
pub mod features;
pub mod formatter;
pub mod json;
pub mod position;

use std::collections::HashMap;
use std::io::{self, BufRead, Write};
use std::path::PathBuf;


use crate::analysis::{
    DocumentAnalysis, OpenDocument, analyze_document, compute_definition, compute_hover,
};
use crate::features::{
    compute_code_actions, compute_completion, compute_document_symbols, compute_references,
    compute_rename,
};
use crate::json::{JsonValue, parse_json};
use crate::position::{LspPosition, LspRange, apply_content_changes, uri_to_path};

/// Persistent state for a SYLA LSP server session.
#[derive(Default)]
pub struct LspServerState {
    pub initialized: bool,
    pub shutdown_received: bool,
    pub exit_requested: bool,
    pub workspace_roots: Vec<PathBuf>,
    pub documents: HashMap<String, OpenDocument>,
    pub analyses: HashMap<String, DocumentAnalysis>,
}

impl LspServerState {
    pub fn new() -> Self {
        Self::default()
    }
}

/// Maximum allowed byte length of a single LSP header line (16 KiB).
pub const MAX_LSP_HEADER_BYTES: usize = 16 * 1024;
/// Maximum allowed number of headers on a single LSP message.
pub const MAX_LSP_HEADERS: usize = 64;
/// Maximum allowed Content-Length payload for a single LSP message (16 MiB).
pub const MAX_LSP_MESSAGE_BYTES: usize = 16 * 1024 * 1024;

/// Processes a raw LSP payload byte slice, returning a JSON-RPC `-32700` parse error on
/// invalid UTF-8 rather than panicking or silently dropping malformed input.
pub fn handle_message_bytes(state: &mut LspServerState, raw_bytes: &[u8]) -> Vec<String> {
    match std::str::from_utf8(raw_bytes) {
        Ok(json_msg) => handle_message(state, json_msg),
        Err(err) => vec![json_rpc_error(
            JsonValue::Null,
            -32700,
            &format!("Parse error: invalid UTF-8 payload ({})", err),
        )],
    }
}

/// Processes a single JSON-RPC 2.0 message string and returns zero or more JSON-RPC
/// response/notification strings to send back to the client.
pub fn handle_message(state: &mut LspServerState, json_msg: &str) -> Vec<String> {
    let msg = match parse_json(json_msg) {
        Ok(v) => v,
        Err(err) => {
            return vec![json_rpc_error(
                JsonValue::Null,
                -32700,
                &format!("Parse error: {}", err),
            )];
        }
    };

    let Some(obj) = msg.as_object() else {
        return vec![json_rpc_error(
            JsonValue::Null,
            -32600,
            "Invalid Request: expected JSON object",
        )];
    };

    let id = obj.get("id").cloned();
    let Some(method) = obj.get("method").and_then(JsonValue::as_str) else {
        if let Some(req_id) = id {
            return vec![json_rpc_error(
                req_id,
                -32600,
                "Invalid Request: missing `method`",
            )];
        }
        return Vec::new();
    };
    let params = obj.get("params").cloned().unwrap_or(JsonValue::Null);

    if method == "exit" {
        state.exit_requested = true;
        return Vec::new();
    }

    if state.shutdown_received {
        if let Some(req_id) = id {
            return vec![json_rpc_error(
                req_id,
                -32600,
                "Invalid Request: server has received `shutdown`",
            )];
        }
        return Vec::new();
    }

    match method {
        "initialize" => {
            capture_workspace_roots(state, &params);
            let result = JsonValue::object([
                (
                    "capabilities",
                    JsonValue::object([
                        (
                            "textDocumentSync",
                            JsonValue::object([
                                ("openClose", JsonValue::Bool(true)),
                                ("change", JsonValue::Int(1)),
                                (
                                    "save",
                                    JsonValue::object([("includeText", JsonValue::Bool(false))]),
                                ),
                            ]),
                        ),
                        ("hoverProvider", JsonValue::Bool(true)),
                        ("definitionProvider", JsonValue::Bool(true)),
                        ("documentFormattingProvider", JsonValue::Bool(true)),
                        (
                            "completionProvider",
                            JsonValue::object([(
                                "triggerCharacters",
                                JsonValue::Array(vec![
                                    JsonValue::String(".".to_string()),
                                    JsonValue::String(":".to_string()),
                                ]),
                            )]),
                        ),
                        ("codeActionProvider", JsonValue::Bool(true)),
                        ("renameProvider", JsonValue::Bool(true)),
                        ("documentSymbolProvider", JsonValue::Bool(true)),
                        ("referencesProvider", JsonValue::Bool(true)),
                    ]),
                ),
                (
                    "serverInfo",
                    JsonValue::object([
                        ("name", JsonValue::String("syla-lsp".to_string())),
                        ("version", JsonValue::String(env!("CARGO_PKG_VERSION").to_string())),
                    ]),
                ),
            ]);
            vec![json_rpc_result(id.unwrap_or(JsonValue::Null), result)]
        }

        "initialized" => {
            state.initialized = true;
            Vec::new()
        }

        "shutdown" => {
            state.shutdown_received = true;
            vec![json_rpc_result(
                id.unwrap_or(JsonValue::Null),
                JsonValue::Null,
            )]
        }

        "textDocument/didOpen" => {
            let Some(td) = params.get("textDocument") else {
                return Vec::new();
            };
            let Some(uri) = td.get("uri").and_then(JsonValue::as_str) else {
                return Vec::new();
            };
            let version = td.get("version").and_then(JsonValue::as_i64);
            let text = td
                .get("text")
                .and_then(JsonValue::as_str)
                .unwrap_or("")
                .to_string();

            let doc = OpenDocument {
                uri: uri.to_string(),
                version,
                text: text.clone(),
            };
            state.documents.insert(uri.to_string(), doc);

            let analysis = analyze_document(uri, &text, &state.documents, &state.workspace_roots);
            let notif = publish_diagnostics_notification(uri, version, &analysis.lsp_diagnostics);
            state.analyses.insert(uri.to_string(), analysis);
            let mut out = vec![notif];
            out.extend(reanalyze_open_dependents(state, uri));
            out
        }

        "textDocument/didChange" => {
            let Some(td) = params.get("textDocument") else {
                return Vec::new();
            };
            let Some(uri) = td.get("uri").and_then(JsonValue::as_str) else {
                return Vec::new();
            };
            let version = td.get("version").and_then(JsonValue::as_i64);
            let changes = params
                .get("contentChanges")
                .and_then(JsonValue::as_array)
                .unwrap_or(&[]);

            let current_text = state
                .documents
                .get(uri)
                .map(|d| d.text.as_str())
                .unwrap_or("");
            let new_text = apply_content_changes(current_text, changes);

            let doc = OpenDocument {
                uri: uri.to_string(),
                version,
                text: new_text.clone(),
            };
            state.documents.insert(uri.to_string(), doc);

            let analysis =
                analyze_document(uri, &new_text, &state.documents, &state.workspace_roots);
            let notif = publish_diagnostics_notification(uri, version, &analysis.lsp_diagnostics);
            state.analyses.insert(uri.to_string(), analysis);
            let mut out = vec![notif];
            out.extend(reanalyze_open_dependents(state, uri));
            out
        }

        "textDocument/didClose" => {
            let Some(td) = params.get("textDocument") else {
                return Vec::new();
            };
            let Some(uri) = td.get("uri").and_then(JsonValue::as_str) else {
                return Vec::new();
            };
            state.documents.remove(uri);
            state.analyses.remove(uri);
            let mut out = vec![publish_diagnostics_notification(uri, None, &[])];
            out.extend(reanalyze_open_dependents(state, uri));
            out
        }

        "textDocument/hover" => {
            let req_id = id.unwrap_or(JsonValue::Null);
            let result = handle_hover(state, &params).unwrap_or(JsonValue::Null);
            vec![json_rpc_result(req_id, result)]
        }

        "textDocument/definition" => {
            let req_id = id.unwrap_or(JsonValue::Null);
            let result = handle_definition(state, &params).unwrap_or(JsonValue::Null);
            vec![json_rpc_result(req_id, result)]
        }

        "textDocument/formatting" => {
            let req_id = id.unwrap_or(JsonValue::Null);
            let result = handle_formatting(state, &params);
            vec![json_rpc_result(req_id, result)]
        }

        "textDocument/completion" => {
            let req_id = id.unwrap_or(JsonValue::Null);
            let result = handle_completion(state, &params);
            vec![json_rpc_result(req_id, result)]
        }

        "textDocument/codeAction" => {
            let req_id = id.unwrap_or(JsonValue::Null);
            let result = handle_code_action(state, &params);
            vec![json_rpc_result(req_id, result)]
        }

        "textDocument/rename" => {
            let req_id = id.unwrap_or(JsonValue::Null);
            match handle_rename(state, &params) {
                Ok(result) => vec![json_rpc_result(req_id, result)],
                Err((code, msg)) => vec![json_rpc_error(req_id, code, &msg)],
            }
        }

        "textDocument/documentSymbol" => {
            let req_id = id.unwrap_or(JsonValue::Null);
            let result = handle_document_symbol(state, &params);
            vec![json_rpc_result(req_id, result)]
        }

        "textDocument/references" => {
            let req_id = id.unwrap_or(JsonValue::Null);
            let result = handle_references(state, &params);
            vec![json_rpc_result(req_id, result)]
        }

        other => {
            if let Some(req_id) = id {
                vec![json_rpc_error(
                    req_id,
                    -32601,
                    &format!("Method not found: {}", other),
                )]
            } else {
                // Unknown notifications (e.g. `$/cancelRequest`, `$/setTrace`) are ignored per LSP spec.
                Vec::new()
            }
        }
    }
}

/// Runs the Content-Length framed JSON-RPC 2.0 LSP server loop over stdin/stdout.
pub fn run_stdio() {
    let stdin = io::stdin();
    let stdout = io::stdout();
    let mut reader = io::BufReader::new(stdin.lock());
    let mut writer = io::BufWriter::new(stdout.lock());
    let mut state = LspServerState::new();

    loop {
        match read_lsp_message_bytes(&mut reader) {
            Ok(Some(raw)) => {
                let responses = handle_message_bytes(&mut state, &raw);
                for resp in responses {
                    if write_lsp_message(&mut writer, &resp).is_err() {
                        return;
                    }
                }
                if state.exit_requested {
                    if !state.shutdown_received {
                        std::process::exit(1);
                    }
                    return;
                }
            }
            Ok(None) => return,
            Err(_) => return,
        }
    }
}

fn read_header_line_bounded<R: BufRead>(reader: &mut R) -> io::Result<Option<Vec<u8>>> {
    let mut line = Vec::new();
    loop {
        let buf = reader.fill_buf()?;
        if buf.is_empty() {
            return if line.is_empty() {
                Ok(None)
            } else {
                Ok(Some(line))
            };
        }
        if let Some(pos) = buf.iter().position(|&b| b == b'\n') {
            let take = pos + 1;
            if line.len().saturating_add(take) > MAX_LSP_HEADER_BYTES {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "LSP header line exceeds maximum length",
                ));
            }
            line.extend_from_slice(&buf[..take]);
            reader.consume(take);
            return Ok(Some(line));
        }
        if line.len().saturating_add(buf.len()) > MAX_LSP_HEADER_BYTES {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "LSP header line exceeds maximum length",
            ));
        }
        let n = buf.len();
        line.extend_from_slice(buf);
        reader.consume(n);
    }
}

/// Reads a bounded Content-Length framed LSP payload as raw bytes from `reader`.
pub fn read_lsp_message_bytes<R: BufRead>(reader: &mut R) -> io::Result<Option<Vec<u8>>> {
    let mut content_length: Option<usize> = None;
    let mut saw_header = false;
    let mut header_count = 0usize;

    loop {
        let Some(raw_line) = read_header_line_bounded(reader)? else {
            if !saw_header {
                return Ok(None);
            }
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "Unexpected EOF while reading LSP headers",
            ));
        };
        saw_header = true;
        header_count += 1;
        if header_count > MAX_LSP_HEADERS {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "Too many LSP header lines",
            ));
        }
        let line = String::from_utf8_lossy(&raw_line);
        let trimmed = line.trim_end_matches(['\r', '\n']);
        if trimmed.is_empty() {
            break;
        }
        if let Some((name, value)) = trimmed.split_once(':')
            && name.trim().eq_ignore_ascii_case("Content-Length")
        {
            let len = value.trim().parse::<usize>().map_err(|_| {
                io::Error::new(io::ErrorKind::InvalidData, "Invalid Content-Length header")
            })?;
            if len > MAX_LSP_MESSAGE_BYTES {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "Content-Length exceeds maximum allowed LSP message size",
                ));
            }
            content_length = Some(len);
        }
    }

    let len = content_length.ok_or_else(|| {
        io::Error::new(io::ErrorKind::InvalidData, "Missing Content-Length header")
    })?;
    let mut buf = vec![0u8; len];
    reader.read_exact(&mut buf)?;
    Ok(Some(buf))
}

/// Reads a single Content-Length framed UTF-8 LSP message from `reader`.
pub fn read_lsp_message<R: BufRead>(reader: &mut R) -> io::Result<Option<String>> {
    let Some(buf) = read_lsp_message_bytes(reader)? else {
        return Ok(None);
    };
    String::from_utf8(buf)
        .map(Some)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
}

fn same_doc_uri(a: &str, b: &str) -> bool {
    if a == b {
        return true;
    }
    match (uri_to_path(a), uri_to_path(b)) {
        (Some(pa), Some(pb)) => {
            crate::position::normalize_path_key(&pa) == crate::position::normalize_path_key(&pb)
        }
        _ => false,
    }
}

fn reanalyze_open_dependents(state: &mut LspServerState, changed_uri: &str) -> Vec<String> {
    let changed_stem = uri_to_path(changed_uri)
        .and_then(|p| p.file_stem().map(|s| s.to_string_lossy().into_owned()));

    let mut targets: Vec<(String, OpenDocument)> = state
        .documents
        .iter()
        .filter(|(other_uri, doc)| {
            if same_doc_uri(other_uri, changed_uri) {
                return false;
            }
            let references_module = state
                .analyses
                .get(*other_uri)
                .map(|a| {
                    a.module_units
                        .iter()
                        .any(|m| same_doc_uri(&m.uri, changed_uri))
                })
                .unwrap_or(false);
            let text_mentions_stem = changed_stem.as_deref().is_some_and(|stem| {
                (doc.text.contains("Use module") || doc.text.contains("import"))
                    && doc.text.contains(stem)
            });
            references_module || text_mentions_stem
        })
        .map(|(u, d)| (u.clone(), d.clone()))
        .collect();
    targets.sort_by(|a, b| a.0.cmp(&b.0));

    let mut out = Vec::with_capacity(targets.len());
    for (dep_uri, dep_doc) in targets {
        let dep_analysis = analyze_document(
            &dep_uri,
            &dep_doc.text,
            &state.documents,
            &state.workspace_roots,
        );
        out.push(publish_diagnostics_notification(
            &dep_uri,
            dep_doc.version,
            &dep_analysis.lsp_diagnostics,
        ));
        state.analyses.insert(dep_uri, dep_analysis);
    }
    out
}

/// Writes a single Content-Length framed LSP message to `writer` and flushes.
pub fn write_lsp_message<W: Write>(writer: &mut W, payload: &str) -> io::Result<()> {
    write!(writer, "Content-Length: {}\r\n\r\n{}", payload.len(), payload)?;
    writer.flush()
}

fn capture_workspace_roots(state: &mut LspServerState, params: &JsonValue) {
    if let Some(root_uri) = params.get("rootUri").and_then(JsonValue::as_str)
        && let Some(p) = uri_to_path(root_uri)
            && !state.workspace_roots.contains(&p) {
                state.workspace_roots.push(p);
            }
    if let Some(root_path) = params.get("rootPath").and_then(JsonValue::as_str) {
        let p = PathBuf::from(root_path);
        if !state.workspace_roots.contains(&p) {
            state.workspace_roots.push(p);
        }
    }
    if let Some(folders) = params.get("workspaceFolders").and_then(JsonValue::as_array) {
        for f in folders {
            if let Some(u) = f.get("uri").and_then(JsonValue::as_str)
                && let Some(p) = uri_to_path(u)
                    && !state.workspace_roots.contains(&p) {
                        state.workspace_roots.push(p);
                    }
        }
    }
}

fn handle_hover(state: &mut LspServerState, params: &JsonValue) -> Option<JsonValue> {
    let uri = params
        .get("textDocument")
        .and_then(|td| td.get("uri"))
        .and_then(JsonValue::as_str)?;
    let pos = LspPosition::from_json(params.get("position")?)?;
    let analysis = ensure_analysis(state, uri)?;
    let info = compute_hover(analysis, pos)?;
    Some(JsonValue::object([
        (
            "contents",
            JsonValue::object([
                ("kind", JsonValue::String("markdown".to_string())),
                ("value", JsonValue::String(info.markdown)),
            ]),
        ),
        ("range", info.range.to_json()),
    ]))
}

fn handle_definition(state: &mut LspServerState, params: &JsonValue) -> Option<JsonValue> {
    let uri = params
        .get("textDocument")
        .and_then(|td| td.get("uri"))
        .and_then(JsonValue::as_str)?;
    let pos = LspPosition::from_json(params.get("position")?)?;
    let analysis = ensure_analysis(state, uri)?;
    let loc = compute_definition(analysis, pos)?;
    Some(JsonValue::object([
        ("uri", JsonValue::String(loc.uri)),
        ("range", loc.range.to_json()),
    ]))
}

fn handle_formatting(state: &mut LspServerState, params: &JsonValue) -> JsonValue {
    let Some(uri) = params
        .get("textDocument")
        .and_then(|td| td.get("uri"))
        .and_then(JsonValue::as_str)
    else {
        return JsonValue::Array(Vec::new());
    };
    let Some(analysis) = ensure_analysis(state, uri) else {
        return JsonValue::Array(Vec::new());
    };

    // Only format if lexing and parsing of the current file succeeded without syntax errors
    let (toks, ldiags, comments) =
        syla_lexer::tokenize_with_comments(analysis.primary_fid, &analysis.text);
    if ldiags.iter().any(|d| d.severity == syla_diagnostics::Severity::Error) {
        return JsonValue::Array(Vec::new());
    }
    let parsed = syla_parser::parse_with_comments(&toks, comments);
    if parsed
        .diagnostics
        .iter()
        .any(|d| d.severity == syla_diagnostics::Severity::Error)
    {
        return JsonValue::Array(Vec::new());
    }

    let indent_unit = match params.get("options") {
        Some(opts) => {
            let insert_spaces = opts
                .get("insertSpaces")
                .and_then(JsonValue::as_bool)
                .unwrap_or(true);
            if insert_spaces {
                let tab_size = opts
                    .get("tabSize")
                    .and_then(JsonValue::as_u64)
                    .unwrap_or(4)
                    .clamp(1, 16) as usize;
                " ".repeat(tab_size)
            } else {
                "\t".to_string()
            }
        }
        None => "    ".to_string(),
    };

    let formatted = crate::formatter::format_program_with_indent_preserving_comments(
        &parsed.program,
        &indent_unit,
    );
    let end_pos = analysis
        .line_index
        .offset_to_position(&analysis.text, analysis.text.len());
    let full_range = LspRange {
        start: LspPosition {
            line: 0,
            character: 0,
        },
        end: end_pos,
    };

    JsonValue::Array(vec![JsonValue::object([
        ("range", full_range.to_json()),
        ("newText", JsonValue::String(formatted)),
    ])])
}

fn handle_completion(state: &mut LspServerState, params: &JsonValue) -> JsonValue {
    let Some(uri) = params
        .get("textDocument")
        .and_then(|td| td.get("uri"))
        .and_then(JsonValue::as_str)
    else {
        return JsonValue::Array(Vec::new());
    };
    let Some(pos) = params.get("position").and_then(LspPosition::from_json) else {
        return JsonValue::Array(Vec::new());
    };
    let Some(analysis) = ensure_analysis(state, uri) else {
        return JsonValue::Array(Vec::new());
    };
    JsonValue::Array(compute_completion(analysis, pos))
}

fn handle_code_action(state: &mut LspServerState, params: &JsonValue) -> JsonValue {
    let Some(uri) = params
        .get("textDocument")
        .and_then(|td| td.get("uri"))
        .and_then(JsonValue::as_str)
    else {
        return JsonValue::Array(Vec::new());
    };
    let range = params
        .get("range")
        .and_then(LspRange::from_json)
        .unwrap_or(LspRange {
            start: LspPosition {
                line: 0,
                character: 0,
            },
            end: LspPosition {
                line: 0,
                character: 0,
            },
        });
    let Some(analysis) = ensure_analysis(state, uri) else {
        return JsonValue::Array(Vec::new());
    };
    JsonValue::Array(compute_code_actions(analysis, range))
}

fn handle_rename(
    state: &mut LspServerState,
    params: &JsonValue,
) -> Result<JsonValue, (i64, String)> {
    let Some(uri) = params
        .get("textDocument")
        .and_then(|td| td.get("uri"))
        .and_then(JsonValue::as_str)
    else {
        return Ok(JsonValue::Null);
    };
    let Some(pos) = params.get("position").and_then(LspPosition::from_json) else {
        return Ok(JsonValue::Null);
    };
    let Some(new_name) = params.get("newName").and_then(JsonValue::as_str) else {
        return Err((-32602, "Missing `newName` in rename request".to_string()));
    };
    let open_docs_snapshot = state.documents.clone();
    let Some(analysis) = ensure_analysis(state, uri) else {
        return Ok(JsonValue::Null);
    };
    compute_rename(analysis, &open_docs_snapshot, pos, new_name)
}

fn handle_document_symbol(state: &mut LspServerState, params: &JsonValue) -> JsonValue {
    let Some(uri) = params
        .get("textDocument")
        .and_then(|td| td.get("uri"))
        .and_then(JsonValue::as_str)
    else {
        return JsonValue::Array(Vec::new());
    };
    let Some(analysis) = ensure_analysis(state, uri) else {
        return JsonValue::Array(Vec::new());
    };
    compute_document_symbols(analysis)
}

fn handle_references(state: &mut LspServerState, params: &JsonValue) -> JsonValue {
    let Some(uri) = params
        .get("textDocument")
        .and_then(|td| td.get("uri"))
        .and_then(JsonValue::as_str)
    else {
        return JsonValue::Array(Vec::new());
    };
    let Some(pos) = params.get("position").and_then(LspPosition::from_json) else {
        return JsonValue::Array(Vec::new());
    };
    let include_decl = params
        .get("context")
        .and_then(|c| c.get("includeDeclaration"))
        .and_then(JsonValue::as_bool)
        .unwrap_or(true);
    let open_docs_snapshot = state.documents.clone();
    let Some(analysis) = ensure_analysis(state, uri) else {
        return JsonValue::Array(Vec::new());
    };
    compute_references(analysis, &open_docs_snapshot, pos, include_decl)
}

fn ensure_analysis<'a>(
    state: &'a mut LspServerState,
    uri: &str,
) -> Option<&'a DocumentAnalysis> {
    if !state.analyses.contains_key(uri) {
        if let Some(doc) = state.documents.get(uri).cloned() {
            let analysis =
                analyze_document(uri, &doc.text, &state.documents, &state.workspace_roots);
            state.analyses.insert(uri.to_string(), analysis);
        } else if let Some(path) = uri_to_path(uri)
            && let Ok(text) = std::fs::read_to_string(&path) {
                let analysis =
                    analyze_document(uri, &text, &state.documents, &state.workspace_roots);
                state.analyses.insert(uri.to_string(), analysis);
            }
    }
    state.analyses.get(uri)
}

fn json_rpc_result(id: JsonValue, result: JsonValue) -> String {
    JsonValue::object([
        ("jsonrpc", JsonValue::String("2.0".to_string())),
        ("id", id),
        ("result", result),
    ])
    .to_json_string()
}

fn json_rpc_error(id: JsonValue, code: i64, message: &str) -> String {
    JsonValue::object([
        ("jsonrpc", JsonValue::String("2.0".to_string())),
        ("id", id),
        (
            "error",
            JsonValue::object([
                ("code", JsonValue::Int(code)),
                ("message", JsonValue::String(message.to_string())),
            ]),
        ),
    ])
    .to_json_string()
}

fn publish_diagnostics_notification(
    uri: &str,
    version: Option<i64>,
    diagnostics: &[JsonValue],
) -> String {
    let mut params_entries = vec![
        ("uri", JsonValue::String(uri.to_string())),
        ("diagnostics", JsonValue::Array(diagnostics.to_vec())),
    ];
    if let Some(v) = version {
        params_entries.push(("version", JsonValue::Int(v)));
    }
    JsonValue::object([
        ("jsonrpc", JsonValue::String("2.0".to_string())),
        (
            "method",
            JsonValue::String("textDocument/publishDiagnostics".to_string()),
        ),
        ("params", JsonValue::object(params_entries)),
    ])
    .to_json_string()
}

#[cfg(test)]
mod tests {
    use syla_lexer::tokenize;
    use syla_parser::parse;
    use syla_types::Type;

    use super::*;
    use std::io::Cursor;

    #[test]
    fn framing_round_trip() {
        let payload = r#"{"jsonrpc":"2.0","id":1,"method":"shutdown"}"#;
        let mut wire = Vec::new();
        write_lsp_message(&mut wire, payload).unwrap();

        let expected_prefix = format!("Content-Length: {}\r\n\r\n", payload.len());
        assert!(String::from_utf8_lossy(&wire).starts_with(&expected_prefix));

        let mut reader = Cursor::new(wire);
        let decoded = read_lsp_message(&mut reader).unwrap().unwrap();
        assert_eq!(decoded, payload);
        assert_eq!(read_lsp_message(&mut reader).unwrap(), None);
    }

    #[test]
    fn full_lsp_lifecycle_diagnostics_hover_definition_formatting() {
        let mut state = LspServerState::new();

        // 1. initialize -> initialized
        let init_resp = handle_message(
            &mut state,
            r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}"#,
        );
        assert_eq!(init_resp.len(), 1);
        let init_json = parse_json(&init_resp[0]).unwrap();
        let caps = init_json.get("result").unwrap().get("capabilities").unwrap();
        assert_eq!(caps.get("hoverProvider").unwrap().as_bool(), Some(true));
        assert_eq!(
            caps.get("definitionProvider").unwrap().as_bool(),
            Some(true)
        );
        assert_eq!(
            caps.get("documentFormattingProvider").unwrap().as_bool(),
            Some(true)
        );

        let initialized_resp = handle_message(
            &mut state,
            r#"{"jsonrpc":"2.0","method":"initialized","params":{}}"#,
        );
        assert!(initialized_resp.is_empty());
        assert!(state.initialized);

        // 2. didOpen with valid capability + type + hoverable variables
        let doc_uri = "file:///virtual/test.syla";
        let src = "Require capability FileRead.\nLet mutable count be 10.\ndata = fs::read_file(\"a.txt\").\nYield count.\n";
        let open_msg = JsonValue::object([
            ("jsonrpc", JsonValue::String("2.0".into())),
            ("method", JsonValue::String("textDocument/didOpen".into())),
            (
                "params",
                JsonValue::object([(
                    "textDocument",
                    JsonValue::object([
                        ("uri", JsonValue::String(doc_uri.into())),
                        ("languageId", JsonValue::String("syla".into())),
                        ("version", JsonValue::Int(1)),
                        ("text", JsonValue::String(src.into())),
                    ]),
                )]),
            ),
        ])
        .to_json_string();

        let open_resps = handle_message(&mut state, &open_msg);
        assert_eq!(open_resps.len(), 1);
        let diag_notif = parse_json(&open_resps[0]).unwrap();
        assert_eq!(
            diag_notif.get("method").unwrap().as_str(),
            Some("textDocument/publishDiagnostics")
        );
        assert!(
            diag_notif
                .get("params")
                .unwrap()
                .get("diagnostics")
                .unwrap()
                .as_array()
                .unwrap()
                .is_empty()
        );

        // 3. Hover on `count` at line 3, char 6 (`Yield count.`)
        let hover_msg = JsonValue::object([
            ("jsonrpc", JsonValue::String("2.0".into())),
            ("id", JsonValue::Int(2)),
            ("method", JsonValue::String("textDocument/hover".into())),
            (
                "params",
                JsonValue::object([
                    (
                        "textDocument",
                        JsonValue::object([("uri", JsonValue::String(doc_uri.into()))]),
                    ),
                    (
                        "position",
                        JsonValue::object([
                            ("line", JsonValue::Int(3)),
                            ("character", JsonValue::Int(7)),
                        ]),
                    ),
                ]),
            ),
        ])
        .to_json_string();
        let hover_resp = parse_json(&handle_message(&mut state, &hover_msg)[0]).unwrap();
        let hover_md = hover_resp
            .get("result")
            .unwrap()
            .get("contents")
            .unwrap()
            .get("value")
            .unwrap()
            .as_str()
            .unwrap();
        assert!(hover_md.contains("Integer"), "Hover missing type: {}", hover_md);
        assert!(hover_md.contains("mutable"), "Hover missing mutability: {}", hover_md);
        assert!(hover_md.contains("Copy"), "Hover missing ownership: {}", hover_md);

        // 4. Hover on `fs::read_file` at line 2, char 8 -> must show FileRead capability!
        let hover_cap_msg = JsonValue::object([
            ("jsonrpc", JsonValue::String("2.0".into())),
            ("id", JsonValue::Int(3)),
            ("method", JsonValue::String("textDocument/hover".into())),
            (
                "params",
                JsonValue::object([
                    (
                        "textDocument",
                        JsonValue::object([("uri", JsonValue::String(doc_uri.into()))]),
                    ),
                    (
                        "position",
                        JsonValue::object([
                            ("line", JsonValue::Int(2)),
                            ("character", JsonValue::Int(11)),
                        ]),
                    ),
                ]),
            ),
        ])
        .to_json_string();
        let hover_cap_resp = parse_json(&handle_message(&mut state, &hover_cap_msg)[0]).unwrap();
        let hover_cap_md = hover_cap_resp
            .get("result")
            .unwrap()
            .get("contents")
            .unwrap()
            .get("value")
            .unwrap()
            .as_str()
            .unwrap();
        assert!(
            hover_cap_md.contains("FileRead"),
            "Hover missing capability: {}",
            hover_cap_md
        );

        // 5. Definition on `count` at line 3 -> jumps to line 1 (`Let mutable count be 10.`)
        let def_msg = JsonValue::object([
            ("jsonrpc", JsonValue::String("2.0".into())),
            ("id", JsonValue::Int(4)),
            ("method", JsonValue::String("textDocument/definition".into())),
            (
                "params",
                JsonValue::object([
                    (
                        "textDocument",
                        JsonValue::object([("uri", JsonValue::String(doc_uri.into()))]),
                    ),
                    (
                        "position",
                        JsonValue::object([
                            ("line", JsonValue::Int(3)),
                            ("character", JsonValue::Int(7)),
                        ]),
                    ),
                ]),
            ),
        ])
        .to_json_string();
        let def_resp = parse_json(&handle_message(&mut state, &def_msg)[0]).unwrap();
        let def_loc = def_resp.get("result").unwrap();
        assert_eq!(def_loc.get("uri").unwrap().as_str(), Some(doc_uri));
        assert_eq!(
            def_loc
                .get("range")
                .unwrap()
                .get("start")
                .unwrap()
                .get("line")
                .unwrap()
                .as_i64(),
            Some(1)
        );
        assert_eq!(
            def_loc
                .get("range")
                .unwrap()
                .get("start")
                .unwrap()
                .get("character")
                .unwrap()
                .as_i64(),
            Some(12)
        );

        // 6. Formatting
        let fmt_msg = JsonValue::object([
            ("jsonrpc", JsonValue::String("2.0".into())),
            ("id", JsonValue::Int(5)),
            ("method", JsonValue::String("textDocument/formatting".into())),
            (
                "params",
                JsonValue::object([(
                    "textDocument",
                    JsonValue::object([("uri", JsonValue::String(doc_uri.into()))]),
                )]),
            ),
        ])
        .to_json_string();
        let fmt_resp = parse_json(&handle_message(&mut state, &fmt_msg)[0]).unwrap();
        let edits = fmt_resp.get("result").unwrap().as_array().unwrap();
        assert_eq!(edits.len(), 1);
        let new_text = edits[0].get("newText").unwrap().as_str().unwrap();
        assert!(new_text.contains("Let mutable count be 10."));

        // 7. didChange triggering syntax, type, ownership, and capability diagnostics
        let bad_cases = [
            ("Let x be 10\n", "E0101", 0),
            ("price = 10.\ntotal = price * missing_var.\n", "E0201", 1),
            ("a = [1, 2, 3].\nb = a.\nYield a.\n", "E0301", 2),
            ("d = fs::read_file(\"x.txt\").\n", "E0401", 0),
        ];
        for (idx, (bad_src, expected_code, expected_line)) in bad_cases.iter().enumerate() {
            let change_msg = JsonValue::object([
                ("jsonrpc", JsonValue::String("2.0".into())),
                ("method", JsonValue::String("textDocument/didChange".into())),
                (
                    "params",
                    JsonValue::object([
                        (
                            "textDocument",
                            JsonValue::object([
                                ("uri", JsonValue::String(doc_uri.into())),
                                ("version", JsonValue::Int(2 + idx as i64)),
                            ]),
                        ),
                        (
                            "contentChanges",
                            JsonValue::Array(vec![JsonValue::object([(
                                "text",
                                JsonValue::String((*bad_src).into()),
                            )])]),
                        ),
                    ]),
                ),
            ])
            .to_json_string();
            let resp = parse_json(&handle_message(&mut state, &change_msg)[0]).unwrap();
            let diags = resp
                .get("params")
                .unwrap()
                .get("diagnostics")
                .unwrap()
                .as_array()
                .unwrap();
            assert!(!diags.is_empty(), "Expected diagnostics for {}", expected_code);
            assert_eq!(diags[0].get("code").unwrap().as_str(), Some(*expected_code));
            assert_eq!(
                diags[0]
                    .get("range")
                    .unwrap()
                    .get("start")
                    .unwrap()
                    .get("line")
                    .unwrap()
                    .as_i64(),
                Some(*expected_line)
            );
        }

        // 8. didClose clears diagnostics
        let close_msg = JsonValue::object([
            ("jsonrpc", JsonValue::String("2.0".into())),
            ("method", JsonValue::String("textDocument/didClose".into())),
            (
                "params",
                JsonValue::object([(
                    "textDocument",
                    JsonValue::object([("uri", JsonValue::String(doc_uri.into()))]),
                )]),
            ),
        ])
        .to_json_string();
        let close_resp = parse_json(&handle_message(&mut state, &close_msg)[0]).unwrap();
        assert!(
            close_resp
                .get("params")
                .unwrap()
                .get("diagnostics")
                .unwrap()
                .as_array()
                .unwrap()
                .is_empty()
        );

        // 9. shutdown -> exit
        let shut_resp = parse_json(
            &handle_message(
                &mut state,
                r#"{"jsonrpc":"2.0","id":99,"method":"shutdown","params":null}"#,
            )[0],
        )
        .unwrap();
        assert_eq!(shut_resp.get("result"), Some(&JsonValue::Null));
        assert!(state.shutdown_received);

        let exit_resps = handle_message(&mut state, r#"{"jsonrpc":"2.0","method":"exit"}"#);
        assert!(exit_resps.is_empty());
        assert!(state.exit_requested);
    }

    #[test]
    fn cross_file_definition_and_formatter_round_trip_examples() {
        let repo_root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .parent()
            .unwrap()
            .to_path_buf();

        // Cross-file definition from examples/09_modular_import.syla -> examples/math_helpers.syla
        let mod_main = repo_root.join("examples/09_modular_import.syla");
        let mod_helper = repo_root.join("examples/math_helpers.syla");
        let main_uri = crate::position::path_to_uri(&mod_main);
        let helper_uri = crate::position::path_to_uri(&mod_helper);
        let main_src = std::fs::read_to_string(&mod_main).unwrap();

        let mut state = LspServerState::new();
        let open_msg = JsonValue::object([
            ("jsonrpc", JsonValue::String("2.0".into())),
            ("method", JsonValue::String("textDocument/didOpen".into())),
            (
                "params",
                JsonValue::object([(
                    "textDocument",
                    JsonValue::object([
                        ("uri", JsonValue::String(main_uri.clone())),
                        ("version", JsonValue::Int(1)),
                        ("text", JsonValue::String(main_src)),
                    ]),
                )]),
            ),
        ])
        .to_json_string();
        let _ = handle_message(&mut state, &open_msg);

        // `Yield square_int(12).` is on line 3 (0-based), `square_int` starts at char 6
        let def_msg = JsonValue::object([
            ("jsonrpc", JsonValue::String("2.0".into())),
            ("id", JsonValue::Int(10)),
            ("method", JsonValue::String("textDocument/definition".into())),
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
                            ("line", JsonValue::Int(3)),
                            ("character", JsonValue::Int(8)),
                        ]),
                    ),
                ]),
            ),
        ])
        .to_json_string();
        let def_resp = parse_json(&handle_message(&mut state, &def_msg)[0]).unwrap();
        let loc = def_resp.get("result").unwrap();
        assert_eq!(loc.get("uri").unwrap().as_str(), Some(helper_uri.as_str()));
        assert_eq!(
            loc.get("range")
                .unwrap()
                .get("start")
                .unwrap()
                .get("line")
                .unwrap()
                .as_i64(),
            Some(3)
        );

        // Canonical formatter round-trip + idempotence on all examples
        for entry in std::fs::read_dir(repo_root.join("examples")).unwrap() {
            let path = entry.unwrap().path();
            if path.extension().is_some_and(|e| e == "syl") {
                let text = std::fs::read_to_string(&path).unwrap();
                let mut sm = syla_diagnostics::SourceMap::new();
                let fid = sm.add_file(path.display().to_string(), &text);
                let (toks, ldiags) = tokenize(fid, &text);
                assert!(ldiags.is_empty(), "{:?}: {:?}", path, ldiags);
                let parsed = parse(&toks);
                assert!(parsed.diagnostics.is_empty(), "{:?}: {:?}", path, parsed.diagnostics);

                let formatted1 = crate::formatter::format_program(&parsed.program);
                let mut sm2 = syla_diagnostics::SourceMap::new();
                let fid2 = sm2.add_file("fmt1.syla", &formatted1);
                let (toks2, ldiags2) = tokenize(fid2, &formatted1);
                assert!(ldiags2.is_empty(), "Formatted lex error for {:?}:\n{}", path, formatted1);
                let parsed2 = parse(&toks2);
                assert!(
                    parsed2.diagnostics.is_empty(),
                    "Formatted parse error for {:?}: {:?}\n{}",
                    path,
                    parsed2.diagnostics,
                    formatted1
                );

                let formatted2 = crate::formatter::format_program(&parsed2.program);
                assert_eq!(formatted1, formatted2, "Formatter not idempotent for {:?}", path);
            }
        }
    }

    #[test]
    fn incremental_edits_utf16_json_surrogates_and_rpc_errors() {
        let mut state = LspServerState::new();
        let doc_uri = "file:///virtual/utf16.syla";
        // Include a supplementary-plane emoji (2 UTF-16 code units, 4 UTF-8 bytes) in string literal
        let src = "s = \"\u{1F600}\".\nYield missing_ident.\n";
        let open = JsonValue::object([
            ("jsonrpc", JsonValue::String("2.0".into())),
            ("method", JsonValue::String("textDocument/didOpen".into())),
            (
                "params",
                JsonValue::object([(
                    "textDocument",
                    JsonValue::object([
                        ("uri", JsonValue::String(doc_uri.into())),
                        ("version", JsonValue::Int(1)),
                        ("text", JsonValue::String(src.into())),
                    ]),
                )]),
            ),
        ])
        .to_json_string();
        let resps = handle_message(&mut state, &open);
        let parsed_notif = parse_json(&resps[0]).unwrap();
        let diags = parsed_notif
            .get("params")
            .unwrap()
            .get("diagnostics")
            .unwrap()
            .as_array()
            .unwrap();
        assert_eq!(diags[0].get("code").unwrap().as_str(), Some("E0201"));
        assert_eq!(
            diags[0].get("range").unwrap().get("start").unwrap().get("line").unwrap().as_i64(),
            Some(1)
        );
        assert_eq!(
            diags[0].get("range").unwrap().get("start").unwrap().get("character").unwrap().as_i64(),
            Some(6)
        );

        // Incremental edit: replace `missing_ident` on line 1 (chars 6..19) with `s`
        let inc_change = JsonValue::object([
            ("jsonrpc", JsonValue::String("2.0".into())),
            ("method", JsonValue::String("textDocument/didChange".into())),
            (
                "params",
                JsonValue::object([
                    (
                        "textDocument",
                        JsonValue::object([
                            ("uri", JsonValue::String(doc_uri.into())),
                            ("version", JsonValue::Int(2)),
                        ]),
                    ),
                    (
                        "contentChanges",
                        JsonValue::Array(vec![JsonValue::object([
                            (
                                "range",
                                JsonValue::object([
                                    (
                                        "start",
                                        JsonValue::object([
                                            ("line", JsonValue::Int(1)),
                                            ("character", JsonValue::Int(6)),
                                        ]),
                                    ),
                                    (
                                        "end",
                                        JsonValue::object([
                                            ("line", JsonValue::Int(1)),
                                            ("character", JsonValue::Int(19)),
                                        ]),
                                    ),
                                ]),
                            ),
                            ("text", JsonValue::String("s".into())),
                        ])]),
                    ),
                ]),
            ),
        ])
        .to_json_string();
        let resps2 = handle_message(&mut state, &inc_change);
        let notif2 = parse_json(&resps2[0]).unwrap();
        assert!(
            notif2
                .get("params")
                .unwrap()
                .get("diagnostics")
                .unwrap()
                .as_array()
                .unwrap()
                .is_empty()
        );

        // UTF-16 JSON escape parsing (\uD83D\uDE00 == 😀)
        let parsed_surrogate = parse_json(r#"{"emoji":"\uD83D\uDE00"}"#).unwrap();
        assert_eq!(
            parsed_surrogate.get("emoji").unwrap().as_str(),
            Some("\u{1F600}")
        );

        // JSON-RPC error codes & unknown notifications
        assert!(handle_message(&mut state, r#"{"jsonrpc":"2.0","method":"$/setTrace"}"#).is_empty());

        let parse_err = parse_json(&handle_message(&mut state, "{not valid json")[0]).unwrap();
        assert_eq!(
            parse_err.get("error").unwrap().get("code").unwrap().as_i64(),
            Some(-32700)
        );

        let not_found = parse_json(
            &handle_message(
                &mut state,
                r#"{"jsonrpc":"2.0","id":"abc","method":"workspace/unknown"}"#,
            )[0],
        )
        .unwrap();
        assert_eq!(not_found.get("id").unwrap().as_str(), Some("abc"));
        assert_eq!(
            not_found.get("error").unwrap().get("code").unwrap().as_i64(),
            Some(-32601)
        );

        let _ = handle_message(
            &mut state,
            r#"{"jsonrpc":"2.0","id":5,"method":"shutdown","params":null}"#,
        );
        let post_shut = parse_json(
            &handle_message(
                &mut state,
                r#"{"jsonrpc":"2.0","id":6,"method":"textDocument/hover","params":{}}"#,
            )[0],
        )
        .unwrap();
        assert_eq!(
            post_shut.get("error").unwrap().get("code").unwrap().as_i64(),
            Some(-32600)
        );
    }

    #[test]
    fn hover_and_definition_records_methods_shadowing_and_transitive_caps() {
        let mut state = LspServerState::new();
        let doc_uri = "file:///virtual/complex.syla";
        let src = "\
Require capability FileRead.
Define record Rect with
    width: Float,
    height: Float
End.
impl Rect {
    fn area(self) -> Float {
        return self.width * self.height.
    }
}
Let x be 10.
fn greet(x: String) -> String {
    return x.
}
fn read_cfg(p: String) -> Result<String, String> {
    return fs::read_file(p).
}
Let r be Rect { width: 4.0, height: 5.0 }.
Yield r.width.
Yield r.area().
Yield read_cfg(\"cfg.toml\").
";
        let open = JsonValue::object([
            ("jsonrpc", JsonValue::String("2.0".into())),
            ("method", JsonValue::String("textDocument/didOpen".into())),
            (
                "params",
                JsonValue::object([(
                    "textDocument",
                    JsonValue::object([
                        ("uri", JsonValue::String(doc_uri.into())),
                        ("version", JsonValue::Int(1)),
                        ("text", JsonValue::String(src.into())),
                    ]),
                )]),
            ),
        ])
        .to_json_string();
        let open_resps = handle_message(&mut state, &open);
        let diag_notif = parse_json(&open_resps[0]).unwrap();
        let diags = diag_notif.get("params").unwrap().get("diagnostics").unwrap().as_array().unwrap();
        assert!(diags.is_empty(), "Unexpected diags: {:?}", diags);

        let query = |state: &mut LspServerState, method: &str, line: i64, character: i64| -> JsonValue {
            let msg = JsonValue::object([
                ("jsonrpc", JsonValue::String("2.0".into())),
                ("id", JsonValue::Int(1)),
                ("method", JsonValue::String(method.into())),
                (
                    "params",
                    JsonValue::object([
                        (
                            "textDocument",
                            JsonValue::object([("uri", JsonValue::String(doc_uri.into()))]),
                        ),
                        (
                            "position",
                            JsonValue::object([
                                ("line", JsonValue::Int(line)),
                                ("character", JsonValue::Int(character)),
                            ]),
                        ),
                    ]),
                ),
            ])
            .to_json_string();
            parse_json(&handle_message(state, &msg)[0]).unwrap()
        };

        // Line 12: `    return x.` -> parameter `x: String` at line 11, NOT global `x: Integer` at line 10!
        let x_def = query(&mut state, "textDocument/definition", 12, 11);
        assert_eq!(
            x_def.get("result").unwrap().get("range").unwrap().get("start").unwrap().get("line").unwrap().as_i64(),
            Some(11)
        );
        let x_hover = query(&mut state, "textDocument/hover", 12, 11);
        let x_md = x_hover.get("result").unwrap().get("contents").unwrap().get("value").unwrap().as_str().unwrap();
        assert!(x_md.contains("String"), "Expected String hover, got: {}", x_md);

        // Line 18: `Yield r.width.` -> jumps to `width: Float` on line 2
        let w_def = query(&mut state, "textDocument/definition", 18, 9);
        assert_eq!(
            w_def.get("result").unwrap().get("range").unwrap().get("start").unwrap().get("line").unwrap().as_i64(),
            Some(2)
        );

        // Line 19: `Yield r.area().` -> jumps to `fn area` on line 6
        let a_def = query(&mut state, "textDocument/definition", 19, 9);
        assert_eq!(
            a_def.get("result").unwrap().get("range").unwrap().get("start").unwrap().get("line").unwrap().as_i64(),
            Some(6)
        );

        // Line 20: `Yield read_cfg("cfg.toml").` -> hover shows transitive FileRead capability!
        let rc_hover = query(&mut state, "textDocument/hover", 20, 8);
        let rc_md = rc_hover.get("result").unwrap().get("contents").unwrap().get("value").unwrap().as_str().unwrap();
        assert!(rc_md.contains("FileRead"), "Expected transitive FileRead cap: {}", rc_md);
    }

    #[test]
    fn formatter_preserves_precedence_and_floats() {
        let src = "a = 10.\nb = 20.\nc = (a + b) * 2.\nw = 4.0.\n";
        let mut sm = syla_diagnostics::SourceMap::new();
        let fid = sm.add_file("prec.syla", src);
        let (toks, _) = tokenize(fid, src);
        let parsed = parse(&toks);
        assert!(parsed.diagnostics.is_empty());
        let formatted = crate::formatter::format_program(&parsed.program);
        assert!(formatted.contains("(a + b) * 2"), "Lost parens: {}", formatted);
        assert!(formatted.contains("4.0"), "Lost float suffix: {}", formatted);
    }

    #[test]
    fn manifest_discovery_enforces_capabilities_and_module_paths() {
        let tmp = std::env::temp_dir().join("syla_lsp_manifest_test");
        let _ = std::fs::remove_dir_all(&tmp);
        let src_dir = tmp.join("src");
        let lib_dir = tmp.join("lib");
        std::fs::create_dir_all(&src_dir).unwrap();
        std::fs::create_dir_all(&lib_dir).unwrap();

        std::fs::write(
            tmp.join("syla.toml"),
            "[package]\nname = \"demo\"\nversion = \"0.1.0\"\nedition = \"2026\"\nentry = \"src/main.syla\"\n\n[paths]\nmodule_paths = [\"src\", \"lib\"]\n\n[capabilities]\nallow = [\"Console\", \"FileRead\"]\ndeny = [\"Network\"]\n",
        )
        .unwrap();
        std::fs::write(
            lib_dir.join("extra_math.syla"),
            "Edition 2026.\nfn triple(n: Integer) -> Integer {\n    return n * 3.\n}\n",
        )
        .unwrap();

        let main_path = src_dir.join("main.syla");
        let main_uri = crate::position::path_to_uri(&main_path);
        let lib_uri = crate::position::path_to_uri(&lib_dir.join("extra_math.syla"));

        let bad_src = "Edition 2026.\nRequire capability Network.\nUse module extra_math.\nYield triple(7).\n";
        std::fs::write(&main_path, bad_src).unwrap();

        let mut state = LspServerState::new();
        let open_msg = JsonValue::object([
            ("jsonrpc", JsonValue::String("2.0".into())),
            ("method", JsonValue::String("textDocument/didOpen".into())),
            (
                "params",
                JsonValue::object([(
                    "textDocument",
                    JsonValue::object([
                        ("uri", JsonValue::String(main_uri.clone())),
                        ("version", JsonValue::Int(1)),
                        ("text", JsonValue::String(bad_src.into())),
                    ]),
                )]),
            ),
        ])
        .to_json_string();
        let resps = handle_message(&mut state, &open_msg);
        let notif = parse_json(&resps[0]).unwrap();
        let diags = notif
            .get("params")
            .unwrap()
            .get("diagnostics")
            .unwrap()
            .as_array()
            .unwrap();
        assert_eq!(diags[0].get("code").unwrap().as_str(), Some("E0403"));

        // Definition on `triple` in `Yield triple(7).` (line 3, col 7) resolves into `lib/extra_math.syla`!
        let def_msg = JsonValue::object([
            ("jsonrpc", JsonValue::String("2.0".into())),
            ("id", JsonValue::Int(2)),
            ("method", JsonValue::String("textDocument/definition".into())),
            (
                "params",
                JsonValue::object([
                    (
                        "textDocument",
                        JsonValue::object([("uri", JsonValue::String(main_uri))]),
                    ),
                    (
                        "position",
                        JsonValue::object([
                            ("line", JsonValue::Int(3)),
                            ("character", JsonValue::Int(7)),
                        ]),
                    ),
                ]),
            ),
        ])
        .to_json_string();
        let def_resp = parse_json(&handle_message(&mut state, &def_msg)[0]).unwrap();
        assert_eq!(
            def_resp.get("result").unwrap().get("uri").unwrap().as_str(),
            Some(lib_uri.as_str())
        );

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn completion_code_action_and_rename_v03() {
        let mut state = LspServerState::new();
        let _ = handle_message(
            &mut state,
            r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}"#,
        );

        let uri = "file:///completion_test.syla";
        let src = "Edition 2026.\nDefine record Rect with width: Float, height: Float End.\nLet r be Rect { width: 3.0, height: 4.0 }.\nLet x be r.\nLet y be math::\nRequire capability \n";
        let open = JsonValue::object([
            ("jsonrpc", JsonValue::String("2.0".into())),
            ("method", JsonValue::String("textDocument/didOpen".into())),
            (
                "params",
                JsonValue::object([(
                    "textDocument",
                    JsonValue::object([
                        ("uri", JsonValue::String(uri.into())),
                        ("version", JsonValue::Int(1)),
                        ("text", JsonValue::String(src.into())),
                    ]),
                )]),
            ),
        ])
        .to_json_string();
        let _ = handle_message(&mut state, &open);

        // 1. Member completion on `r.` (line 3, col 11) -> record fields width & height
        let comp_dot = JsonValue::object([
            ("jsonrpc", JsonValue::String("2.0".into())),
            ("id", JsonValue::Int(2)),
            ("method", JsonValue::String("textDocument/completion".into())),
            (
                "params",
                JsonValue::object([
                    ("textDocument", JsonValue::object([("uri", JsonValue::String(uri.into()))])),
                    ("position", JsonValue::object([("line", JsonValue::Int(3)), ("character", JsonValue::Int(11))])),
                ]),
            ),
        ])
        .to_json_string();
        let dot_json = parse_json(&handle_message(&mut state, &comp_dot)[0]).unwrap();
        let dot_labels: Vec<&str> = dot_json
            .get("result")
            .unwrap()
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|it| it.get("label").and_then(JsonValue::as_str))
            .collect();
        assert!(dot_labels.contains(&"width") && dot_labels.contains(&"height"), "Got {:?}", dot_labels);

        // 2. Namespace completion on `math::` (line 4, col 15)
        let comp_ns = JsonValue::object([
            ("jsonrpc", JsonValue::String("2.0".into())),
            ("id", JsonValue::Int(3)),
            ("method", JsonValue::String("textDocument/completion".into())),
            (
                "params",
                JsonValue::object([
                    ("textDocument", JsonValue::object([("uri", JsonValue::String(uri.into()))])),
                    ("position", JsonValue::object([("line", JsonValue::Int(4)), ("character", JsonValue::Int(15))])),
                ]),
            ),
        ])
        .to_json_string();
        let ns_json = parse_json(&handle_message(&mut state, &comp_ns)[0]).unwrap();
        let ns_labels: Vec<&str> = ns_json
            .get("result")
            .unwrap()
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|it| it.get("label").and_then(JsonValue::as_str))
            .collect();
        assert!(ns_labels.contains(&"sqrt") && ns_labels.contains(&"abs_int"));

        // 3. Capability completion on `Require capability ` (line 5, col 19)
        let comp_cap = JsonValue::object([
            ("jsonrpc", JsonValue::String("2.0".into())),
            ("id", JsonValue::Int(4)),
            ("method", JsonValue::String("textDocument/completion".into())),
            (
                "params",
                JsonValue::object([
                    ("textDocument", JsonValue::object([("uri", JsonValue::String(uri.into()))])),
                    ("position", JsonValue::object([("line", JsonValue::Int(5)), ("character", JsonValue::Int(19))])),
                ]),
            ),
        ])
        .to_json_string();
        let cap_json = parse_json(&handle_message(&mut state, &comp_cap)[0]).unwrap();
        let cap_labels: Vec<&str> = cap_json
            .get("result")
            .unwrap()
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|it| it.get("label").and_then(JsonValue::as_str))
            .collect();
        assert!(cap_labels.contains(&"FileRead") && cap_labels.contains(&"Concurrency"));

        // 4. CodeAction quick-fixes on immutability (`E0205`) & missing capability (`E0401`) & move (`E0301`)
        let ca_uri = "file:///quickfix.syla";
        let ca_src = "Edition 2026.\nLet counter be 10.\nSet counter to 20.\n";
        let ca_open = JsonValue::object([
            ("jsonrpc", JsonValue::String("2.0".into())),
            ("method", JsonValue::String("textDocument/didOpen".into())),
            (
                "params",
                JsonValue::object([(
                    "textDocument",
                    JsonValue::object([
                        ("uri", JsonValue::String(ca_uri.into())),
                        ("version", JsonValue::Int(1)),
                        ("text", JsonValue::String(ca_src.into())),
                    ]),
                )]),
            ),
        ])
        .to_json_string();
        let _ = handle_message(&mut state, &ca_open);
        let ca_req = JsonValue::object([
            ("jsonrpc", JsonValue::String("2.0".into())),
            ("id", JsonValue::Int(5)),
            ("method", JsonValue::String("textDocument/codeAction".into())),
            (
                "params",
                JsonValue::object([
                    ("textDocument", JsonValue::object([("uri", JsonValue::String(ca_uri.into()))])),
                    (
                        "range",
                        JsonValue::object([
                            ("start", JsonValue::object([("line", JsonValue::Int(2)), ("character", JsonValue::Int(0))])),
                            ("end", JsonValue::object([("line", JsonValue::Int(2)), ("character", JsonValue::Int(18))])),
                        ]),
                    ),
                ]),
            ),
        ])
        .to_json_string();
        let ca_resp = parse_json(&handle_message(&mut state, &ca_req)[0]).unwrap();
        let actions = ca_resp.get("result").unwrap().as_array().unwrap();
        assert!(!actions.is_empty(), "Expected quickfix codeAction for E0205");
        assert!(actions[0].get("title").unwrap().as_str().unwrap().contains("mutable"));

        // 5. Symbol rename on `counter` (line 1, col 5) -> `total`
        let ren_req = JsonValue::object([
            ("jsonrpc", JsonValue::String("2.0".into())),
            ("id", JsonValue::Int(6)),
            ("method", JsonValue::String("textDocument/rename".into())),
            (
                "params",
                JsonValue::object([
                    ("textDocument", JsonValue::object([("uri", JsonValue::String(ca_uri.into()))])),
                    ("position", JsonValue::object([("line", JsonValue::Int(1)), ("character", JsonValue::Int(5))])),
                    ("newName", JsonValue::String("total".into())),
                ]),
            ),
        ])
        .to_json_string();
        let ren_resp = parse_json(&handle_message(&mut state, &ren_req)[0]).unwrap();
        let edits = ren_resp
            .get("result")
            .unwrap()
            .get("changes")
            .unwrap()
            .get(ca_uri)
            .unwrap()
            .as_array()
            .unwrap();
        assert_eq!(edits.len(), 2, "Expected 2 rename edits for `counter`");
    }

    #[test]
    fn document_symbols_and_references_work_with_and_without_decl() {
        let mut state = LspServerState::new();
        let init_resp = handle_message(
            &mut state,
            r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}"#,
        );
        let init_json = parse_json(&init_resp[0]).unwrap();
        let caps = init_json.get("result").unwrap().get("capabilities").unwrap();
        assert_eq!(
            caps.get("documentSymbolProvider").unwrap().as_bool(),
            Some(true)
        );
        assert_eq!(caps.get("referencesProvider").unwrap().as_bool(), Some(true));

        let uri = "file:///sym_ref_test.syla";
        let src = "\
Edition 2026.
public record Point { x: Integer, y: Integer }
impl Point {
    public fn sum(self) -> Integer { return self.x + self.y. }
}
public fn helper(n: Integer) -> Integer { return n * 2. }
Let a be helper(3) + helper(4).
Yield a.
";
        let open_msg = JsonValue::object([
            ("jsonrpc", JsonValue::String("2.0".into())),
            ("method", JsonValue::String("textDocument/didOpen".into())),
            (
                "params",
                JsonValue::object([(
                    "textDocument",
                    JsonValue::object([
                        ("uri", JsonValue::String(uri.into())),
                        ("languageId", JsonValue::String("syla".into())),
                        ("version", JsonValue::Int(1)),
                        ("text", JsonValue::String(src.into())),
                    ]),
                )]),
            ),
        ])
        .to_json_string();
        let _ = handle_message(&mut state, &open_msg);

        let sym_req = JsonValue::object([
            ("jsonrpc", JsonValue::String("2.0".into())),
            ("id", JsonValue::Int(2)),
            ("method", JsonValue::String("textDocument/documentSymbol".into())),
            (
                "params",
                JsonValue::object([(
                    "textDocument",
                    JsonValue::object([("uri", JsonValue::String(uri.into()))]),
                )]),
            ),
        ])
        .to_json_string();
        let sym_resp = parse_json(&handle_message(&mut state, &sym_req)[0]).unwrap();
        let syms = sym_resp.get("result").unwrap().as_array().unwrap();
        assert!(
            syms.iter()
                .any(|s| s.get("name").and_then(JsonValue::as_str) == Some("Point")
                    && s.get("children").and_then(JsonValue::as_array).is_some_and(|c| c.len() == 2)),
            "Expected Point record symbol with 2 field children, got {:?}",
            syms
        );
        assert!(
            syms.iter()
                .any(|s| s.get("name").and_then(JsonValue::as_str) == Some("helper"))
        );

        let query_refs = |st: &mut LspServerState, id: i64, inc: bool| -> Vec<JsonValue> {
            let req = JsonValue::object([
                ("jsonrpc", JsonValue::String("2.0".into())),
                ("id", JsonValue::Int(id)),
                ("method", JsonValue::String("textDocument/references".into())),
                (
                    "params",
                    JsonValue::object([
                        ("textDocument", JsonValue::object([("uri", JsonValue::String(uri.into()))])),
                        ("position", JsonValue::object([("line", JsonValue::Int(5)), ("character", JsonValue::Int(12))])),
                        ("context", JsonValue::object([("includeDeclaration", JsonValue::Bool(inc))])),
                    ]),
                ),
            ])
            .to_json_string();
            let resp = parse_json(&handle_message(st, &req)[0]).unwrap();
            resp.get("result").unwrap().as_array().unwrap().to_vec()
        };

        let with_decl = query_refs(&mut state, 3, true);
        let without_decl = query_refs(&mut state, 4, false);
        assert_eq!(with_decl.len(), 3, "Expected 3 locations (decl + 2 calls)");
        assert_eq!(without_decl.len(), 2, "Expected 2 call-site references without decl");
    }

    #[test]
    fn formatting_preserves_comments_via_lsp_protocol() {
        let mut state = LspServerState::new();
        let uri = "file:///virtual/comments.syla";
        let src = "Edition 2026.\n# header note\nlet price = 10.\nYield price. // total\n";
        let open_msg = JsonValue::object([
            ("jsonrpc", JsonValue::String("2.0".into())),
            ("method", JsonValue::String("textDocument/didOpen".into())),
            (
                "params",
                JsonValue::object([(
                    "textDocument",
                    JsonValue::object([
                        ("uri", JsonValue::String(uri.into())),
                        ("languageId", JsonValue::String("syla".into())),
                        ("version", JsonValue::Int(1)),
                        ("text", JsonValue::String(src.into())),
                    ]),
                )]),
            ),
        ])
        .to_json_string();
        let _ = handle_message(&mut state, &open_msg);

        let fmt_msg = JsonValue::object([
            ("jsonrpc", JsonValue::String("2.0".into())),
            ("id", JsonValue::Int(9)),
            ("method", JsonValue::String("textDocument/formatting".into())),
            (
                "params",
                JsonValue::object([(
                    "textDocument",
                    JsonValue::object([("uri", JsonValue::String(uri.into()))]),
                )]),
            ),
        ])
        .to_json_string();
        let resp = parse_json(&handle_message(&mut state, &fmt_msg)[0]).unwrap();
        let edits = resp.get("result").unwrap().as_array().unwrap();
        assert_eq!(edits.len(), 1);
        let new_text = edits[0].get("newText").unwrap().as_str().unwrap();
        assert!(
            new_text.contains("# header note"),
            "LSP formatting dropped a comment: {}",
            new_text
        );
        assert!(
            new_text.contains("// total"),
            "LSP formatting dropped a trailing comment: {}",
            new_text
        );
    }
    #[test]
    fn hover_and_completion_cover_scopes_channels_and_cancellation() {
        let mut state = LspServerState::new();
        let _ = handle_message(
            &mut state,
            r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}"#,
        );
        let uri = "file:///scopes.syla";
        let src = "Edition 2026.
Require capability Concurrency.
let items: Channel<Integer> = Channel::bounded(2).
let res = TaskScope::run(fn(scope) {
    let t = scope.spawn(fn() { return 42. }).
    return await t.
}).
let tok = CancellationToken::new().
";
        let open = JsonValue::object([
            ("jsonrpc", JsonValue::String("2.0".into())),
            ("method", JsonValue::String("textDocument/didOpen".into())),
            (
                "params",
                JsonValue::object([(
                    "textDocument",
                    JsonValue::object([
                        ("uri", JsonValue::String(uri.into())),
                        ("version", JsonValue::Int(1)),
                        ("text", JsonValue::String(src.into())),
                    ]),
                )]),
            ),
        ])
        .to_json_string();
        let open_resps = handle_message(&mut state, &open);
        let diag_msg = parse_json(&open_resps[0]).unwrap();
        let diags = diag_msg
            .get("params")
            .unwrap()
            .get("diagnostics")
            .unwrap()
            .as_array()
            .unwrap();
        assert!(diags.is_empty(), "unexpected diagnostics: {:?}", diags);

        let query = |state: &mut LspServerState, method: &str, line: i64, character: i64| -> JsonValue {
            let msg = JsonValue::object([
                ("jsonrpc", JsonValue::String("2.0".into())),
                ("id", JsonValue::Int(1)),
                ("method", JsonValue::String(method.into())),
                (
                    "params",
                    JsonValue::object([
                        (
                            "textDocument",
                            JsonValue::object([("uri", JsonValue::String(uri.into()))]),
                        ),
                        (
                            "position",
                            JsonValue::object([
                                ("line", JsonValue::Int(line)),
                                ("character", JsonValue::Int(character)),
                            ]),
                        ),
                    ]),
                ),
            ])
            .to_json_string();
            parse_json(&handle_message(state, &msg)[0]).unwrap()
        };

        // Hover on `spawn` reports the TaskScope method signature and task result type.
        let spawn_hover = query(&mut state, "textDocument/hover", 4, 18);
        let spawn_md = spawn_hover
            .get("result")
            .unwrap()
            .get("contents")
            .unwrap()
            .get("value")
            .unwrap()
            .as_str()
            .unwrap();
        assert!(
            spawn_md.contains("TaskScope.spawn") && spawn_md.contains("Task<"),
            "expected TaskScope.spawn hover, got: {}",
            spawn_md
        );

        // Hover on the channel binding reports its generic element type.
        let ch_hover = query(&mut state, "textDocument/hover", 2, 5);
        let ch_md = ch_hover
            .get("result")
            .unwrap()
            .get("contents")
            .unwrap()
            .get("value")
            .unwrap()
            .as_str()
            .unwrap();
        assert!(
            ch_md.contains("Channel") && ch_md.contains("Integer"),
            "expected Channel<Integer> hover, got: {}",
            ch_md
        );

        // Completion offers the execution builtins, including bounded channels and scopes.
        let comp = query(&mut state, "textDocument/completion", 8, 0);
        let labels: Vec<&str> = comp
            .get("result")
            .unwrap()
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|it| it.get("label").and_then(JsonValue::as_str))
            .collect();
        for expected in [
            "Channel::bounded",
            "TaskScope::run",
            "TaskScope::run_limited",
            "CancellationToken::new",
            "Concurrency::active_tasks",
        ] {
            assert!(
                labels.contains(&expected),
                "completion missing {}: {:?}",
                expected,
                labels
            );
        }

        // Every method in the authoritative channel table is offered by the
        // editor. The compiler types calls from the same table, so editor and
        // compiler cannot drift apart silently.
        for method in syla_types::CHANNEL_METHODS {
            assert!(
                labels.contains(&method.name),
                "completion missing channel method `{}`: {:?}",
                method.name,
                labels
            );
            let signature = syla_types::channel_method_signature(method, &Type::Integer);
            assert!(
                signature.contains(method.name) && signature.contains("Channel."),
                "bad rendered signature for `{}`: {}",
                method.name,
                signature
            );
        }
    }

    #[test]
    fn lsp_polish_completions_workspace_sync_and_malformed_resilience() {
        use std::sync::atomic::{AtomicU64, Ordering};
        static SEQ: AtomicU64 = AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!(
            "syla_lsp_polish_{}_{}",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        std::fs::write(
            dir.join("syla.toml"),
            "[package]\nname = \"polish_ws\"\nversion = \"0.1.0\"\nedition = \"2026\"\n",
        )
        .unwrap();

        let helper_path = dir.join("helper.syla");
        let main_path = dir.join("main.syla");
        let helper_src = "\
Edition 2026.
Module helper.
public record Widget {
    count: Integer,
    label: String,
}
public choice Status {
    Ready,
    Busy(Integer),
}
public trait Describable {
    fn describe(self) -> String.
}
impl Describable for Widget {
    public fn describe(self) -> String {
        return self.label.
    }
}
public fn make_widget() -> Widget {
    return Widget { count: 7, label: \"ok\" }.
}
private fn hidden_helper() -> Integer {
    return 1.
}
";
        let main_src = "\
Edition 2026.
Use module helper as h.
Define function alpha(local_arg: Integer) returning Integer:
    Let scoped_x be local_arg + 1.
    Let w be h::make_widget().
    Return w.count.
End.
Define function beta(other_only: Integer) returning Integer:
    Return other_only.
End.
";
        std::fs::write(&helper_path, helper_src).unwrap();
        std::fs::write(&main_path, main_src).unwrap();

        let helper_uri = crate::position::path_to_uri(&helper_path);
        let main_uri = crate::position::path_to_uri(&main_path);
        let root_uri = crate::position::path_to_uri(&dir);

        let mut state = LspServerState::new();
        handle_message(
            &mut state,
            &JsonValue::object([
                ("jsonrpc", JsonValue::String("2.0".into())),
                ("id", JsonValue::Int(1)),
                ("method", JsonValue::String("initialize".into())),
                (
                    "params",
                    JsonValue::object([("rootUri", JsonValue::String(root_uri))]),
                ),
            ])
            .to_json_string(),
        );

        let open_main = handle_message(
            &mut state,
            &JsonValue::object([
                ("jsonrpc", JsonValue::String("2.0".into())),
                ("method", JsonValue::String("textDocument/didOpen".into())),
                (
                    "params",
                    JsonValue::object([(
                        "textDocument",
                        JsonValue::object([
                            ("uri", JsonValue::String(main_uri.clone())),
                            ("version", JsonValue::Int(1)),
                            ("text", JsonValue::String(main_src.into())),
                        ]),
                    )]),
                ),
            ])
            .to_json_string(),
        );
        assert_eq!(open_main.len(), 1);
        let open_main_json = parse_json(&open_main[0]).unwrap();
        assert!(
            open_main_json
                .get("params")
                .unwrap()
                .get("diagnostics")
                .unwrap()
                .as_array()
                .unwrap()
                .is_empty(),
            "unexpected diagnostics on clean main.syla: {:?}",
            open_main[0]
        );

        // 1. Scope-aware local completion inside `alpha`: sees `local_arg`, `scoped_x`, NOT `other_only`.
        let mut cursor_main = main_src.replace("Return w.count.", "Return ");
        handle_message(
            &mut state,
            &JsonValue::object([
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
                                JsonValue::String(cursor_main.clone()),
                            )])]),
                        ),
                    ]),
                ),
            ])
            .to_json_string(),
        );
        let comp_local = handle_message(
            &mut state,
            &JsonValue::object([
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
            ])
            .to_json_string(),
        );
        let local_labels: Vec<String> = parse_json(&comp_local[0])
            .unwrap()
            .get("result")
            .unwrap()
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|item| item.get("label").and_then(JsonValue::as_str).map(String::from))
            .collect();
        assert!(local_labels.iter().any(|l| l == "local_arg"), "{:?}", local_labels);
        assert!(local_labels.iter().any(|l| l == "scoped_x"), "{:?}", local_labels);
        assert!(
            !local_labels.iter().any(|l| l == "other_only"),
            "other function's parameter leaked into alpha scope: {:?}",
            local_labels
        );

        // 2. Imported alias completion `h::` (exported symbols only)
        cursor_main = main_src.replace("Return w.count.", "Return h::");
        handle_message(
            &mut state,
            &JsonValue::object([
                ("jsonrpc", JsonValue::String("2.0".into())),
                ("method", JsonValue::String("textDocument/didChange".into())),
                (
                    "params",
                    JsonValue::object([
                        (
                            "textDocument",
                            JsonValue::object([
                                ("uri", JsonValue::String(main_uri.clone())),
                                ("version", JsonValue::Int(3)),
                            ]),
                        ),
                        (
                            "contentChanges",
                            JsonValue::Array(vec![JsonValue::object([(
                                "text",
                                JsonValue::String(cursor_main.clone()),
                            )])]),
                        ),
                    ]),
                ),
            ])
            .to_json_string(),
        );
        let comp_mod = handle_message(
            &mut state,
            &JsonValue::object([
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
            ])
            .to_json_string(),
        );
        let mod_labels: Vec<String> = parse_json(&comp_mod[0])
            .unwrap()
            .get("result")
            .unwrap()
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|item| item.get("label").and_then(JsonValue::as_str).map(String::from))
            .collect();
        assert!(mod_labels.iter().any(|l| l == "make_widget"), "{:?}", mod_labels);
        assert!(mod_labels.iter().any(|l| l == "Widget"), "{:?}", mod_labels);
        assert!(mod_labels.iter().any(|l| l == "Status"), "{:?}", mod_labels);
        assert!(mod_labels.iter().any(|l| l == "Describable"), "{:?}", mod_labels);
        assert!(
            !mod_labels.iter().any(|l| l == "hidden_helper"),
            "non-exported function leaked in `h::` completion: {:?}",
            mod_labels
        );

        // 3. Record fields + trait method completion on `w.` and `h::Status::`
        cursor_main = main_src.replace("Return w.count.", "Let x be w.\n    Return 0.");
        handle_message(
            &mut state,
            &JsonValue::object([
                ("jsonrpc", JsonValue::String("2.0".into())),
                ("method", JsonValue::String("textDocument/didChange".into())),
                (
                    "params",
                    JsonValue::object([
                        (
                            "textDocument",
                            JsonValue::object([
                                ("uri", JsonValue::String(main_uri.clone())),
                                ("version", JsonValue::Int(4)),
                            ]),
                        ),
                        (
                            "contentChanges",
                            JsonValue::Array(vec![JsonValue::object([(
                                "text",
                                JsonValue::String(cursor_main.clone()),
                            )])]),
                        ),
                    ]),
                ),
            ])
            .to_json_string(),
        );
        let comp_member = handle_message(
            &mut state,
            &JsonValue::object([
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
            ])
            .to_json_string(),
        );
        let member_labels: Vec<String> = parse_json(&comp_member[0])
            .unwrap()
            .get("result")
            .unwrap()
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|item| item.get("label").and_then(JsonValue::as_str).map(String::from))
            .collect();
        assert!(member_labels.iter().any(|l| l == "count"), "{:?}", member_labels);
        assert!(member_labels.iter().any(|l| l == "label"), "{:?}", member_labels);
        assert!(member_labels.iter().any(|l| l == "describe"), "{:?}", member_labels);

        cursor_main = main_src.replace("Return w.count.", "Let s be h::Status::");
        handle_message(
            &mut state,
            &JsonValue::object([
                ("jsonrpc", JsonValue::String("2.0".into())),
                ("method", JsonValue::String("textDocument/didChange".into())),
                (
                    "params",
                    JsonValue::object([
                        (
                            "textDocument",
                            JsonValue::object([
                                ("uri", JsonValue::String(main_uri.clone())),
                                ("version", JsonValue::Int(5)),
                            ]),
                        ),
                        (
                            "contentChanges",
                            JsonValue::Array(vec![JsonValue::object([(
                                "text",
                                JsonValue::String(cursor_main),
                            )])]),
                        ),
                    ]),
                ),
            ])
            .to_json_string(),
        );
        let comp_choice = handle_message(
            &mut state,
            &JsonValue::object([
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
                                ("character", JsonValue::Int(24)),
                            ]),
                        ),
                    ]),
                ),
            ])
            .to_json_string(),
        );
        let choice_labels: Vec<String> = parse_json(&comp_choice[0])
            .unwrap()
            .get("result")
            .unwrap()
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|item| item.get("label").and_then(JsonValue::as_str).map(String::from))
            .collect();
        assert!(choice_labels.iter().any(|l| l == "Ready"), "{:?}", choice_labels);
        assert!(choice_labels.iter().any(|l| l == "Busy"), "{:?}", choice_labels);

        // 4. Restore valid `main.syla`, open `helper.syla`, and break `make_widget` -> main receives diagnostic.
        handle_message(
            &mut state,
            &JsonValue::object([
                ("jsonrpc", JsonValue::String("2.0".into())),
                ("method", JsonValue::String("textDocument/didChange".into())),
                (
                    "params",
                    JsonValue::object([
                        (
                            "textDocument",
                            JsonValue::object([
                                ("uri", JsonValue::String(main_uri.clone())),
                                ("version", JsonValue::Int(6)),
                            ]),
                        ),
                        (
                            "contentChanges",
                            JsonValue::Array(vec![JsonValue::object([(
                                "text",
                                JsonValue::String(main_src.to_string()),
                            )])]),
                        ),
                    ]),
                ),
            ])
            .to_json_string(),
        );
        let open_helper = handle_message(
            &mut state,
            &JsonValue::object([
                ("jsonrpc", JsonValue::String("2.0".into())),
                ("method", JsonValue::String("textDocument/didOpen".into())),
                (
                    "params",
                    JsonValue::object([(
                        "textDocument",
                        JsonValue::object([
                            ("uri", JsonValue::String(helper_uri.clone())),
                            ("version", JsonValue::Int(1)),
                            (
                                "text",
                                JsonValue::String(helper_src.replace("make_widget", "make_other")),
                            ),
                        ]),
                    )]),
                ),
            ])
            .to_json_string(),
        );
        assert!(
            open_helper.len() >= 2,
            "editing/opening helper should trigger dependent main diagnostics: {:?}",
            open_helper
        );
        let dep_notif = open_helper
            .iter()
            .filter_map(|r| parse_json(r).ok())
            .find(|v| {
                v.get("params")
                    .and_then(|p| p.get("uri"))
                    .and_then(JsonValue::as_str)
                    == Some(main_uri.as_str())
            })
            .expect("missing main.syla dependent notification");
        assert!(
            !dep_notif
                .get("params")
                .unwrap()
                .get("diagnostics")
                .unwrap()
                .as_array()
                .unwrap()
                .is_empty(),
            "main.syla should report error after helper removed exported symbol"
        );

        // 5. Edition mismatch E0160 against workspace `syla.toml`
        let bad_ed = main_src.replace("Edition 2026.", "Edition 2025.");
        let ed_resps = handle_message(
            &mut state,
            &JsonValue::object([
                ("jsonrpc", JsonValue::String("2.0".into())),
                ("method", JsonValue::String("textDocument/didChange".into())),
                (
                    "params",
                    JsonValue::object([
                        (
                            "textDocument",
                            JsonValue::object([
                                ("uri", JsonValue::String(main_uri.clone())),
                                ("version", JsonValue::Int(7)),
                            ]),
                        ),
                        (
                            "contentChanges",
                            JsonValue::Array(vec![JsonValue::object([(
                                "text",
                                JsonValue::String(bad_ed),
                            )])]),
                        ),
                    ]),
                ),
            ])
            .to_json_string(),
        );
        let ed_diag = parse_json(&ed_resps[0]).unwrap();
        assert!(
            ed_diag
                .get("params")
                .unwrap()
                .get("diagnostics")
                .unwrap()
                .as_array()
                .unwrap()
                .iter()
                .any(|d| d.get("code").and_then(JsonValue::as_str) == Some("E0160")),
            "expected E0160 for Edition 2025 vs 2026: {:?}",
            ed_resps[0]
        );

        // 6. Malformed UTF-8 payload, `\u12🦀` escape, oversized Content-Length, and truncated frame resilience.
        let bad_utf8 = handle_message_bytes(&mut state, b"{\"method\":\xff\xfe}");
        assert_eq!(bad_utf8.len(), 1);
        assert_eq!(
            parse_json(&bad_utf8[0])
                .unwrap()
                .get("error")
                .unwrap()
                .get("code")
                .unwrap()
                .as_i64(),
            Some(-32700)
        );

        let bad_escape = handle_message(&mut state, "{\"text\":\"\\u12\u{1F980}\"}");
        assert_eq!(bad_escape.len(), 1);
        assert_eq!(
            parse_json(&bad_escape[0])
                .unwrap()
                .get("error")
                .unwrap()
                .get("code")
                .unwrap()
                .as_i64(),
            Some(-32700)
        );

        let mut oversized = Cursor::new(b"Content-Length: 99999999999\r\n\r\n{}".to_vec());
        let oversized_err = read_lsp_message(&mut oversized).unwrap_err();
        assert_eq!(oversized_err.kind(), io::ErrorKind::InvalidData);

        let mut truncated = Cursor::new(b"Content-Length: 50\r\n\r\n{\"jsonrpc\":\"2.0\"".to_vec());
        let trunc_err = read_lsp_message(&mut truncated).unwrap_err();
        assert_eq!(trunc_err.kind(), io::ErrorKind::UnexpectedEof);

        let _ = std::fs::remove_dir_all(&dir);
    }

}
