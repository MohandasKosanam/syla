//! Browser compiler bridge for the SYLA playground.
//!
//! Compiles SYLA source to genuine WebAssembly in the browser, following the
//! same pipeline as the native `syla` CLI (`compile_source_in_dir` with no
//! module search directory): lex -> parse -> semantic analysis -> safety
//! verification -> IR lowering -> IR verification -> optimization -> WASM
//! emission. Only single-file programs are supported here by design; `Use
//! module ...` statements fail explicitly instead of resolving files.
//!
//! The bridge is used by a Web Worker that runs compilation off the main
//! thread. Communication is a simple length-prefixed binary protocol over
//! exported functions (see `take_output`/`take_tokens`).
//!
//! Platform contract:
//! - `compile_source_json(source, opt)` `#[unsafe(no_mangle)]` pure function returning
//!   a JSON string. Pure and testable on the host target.
//! - `syla_compile(ptr, len) -> i32` reads UTF-8 source from linear memory
//!   (pointer/length are byte offsets into the module memory the host passed
//!   via `syla_input`) and stores the JSON result for the host to copy out.
//! - `syla_output_ptr/len` expose the result buffer; `syla_free_output` frees
//!   it. Buffers are drained (freed) on every call so a long-lived worker
//!   cannot leak one result per run.
//! - `syla_input_ptr` exposes scratch space for up to `MAX_SOURCE_BYTES`
//!   of source; the host writes the source there and passes its length.
//! - `syla_tokens(ptr, len) -> i32` lexes source and stores compact token
//!   spans for optional syntax highlighting (`take_tokens`).
//!
//! Memory buffers are kept in thread-locals; the worker is single-threaded
//! per module instance as required by wasm32-unknown-unknown.

use std::cell::RefCell;

use syla_diagnostics::{DiagnosticBag, Severity, SourceMap};
use syla_ir::lower;
use syla_lexer::{tokenize_with_comments, TokenKind};
use syla_lsp::formatter::format_program_preserving_comments;
use syla_lsp::json::{JsonValue, parse_json};
use syla_opt::{OptLevel, optimize};
use syla_parser::parse_with_comments;
use syla_safety::verify;
use syla_sema::analyze;

/// Maximum source size the bridge accepts (256 KiB, matching the native
/// playground server limit). Larger input returns an explicit error.
pub const MAX_SOURCE_BYTES: usize = 256 * 1024;
/// Maximum WASM output size accepted from the compiler (16 MiB).
pub const MAX_WASM_BYTES: usize = 16 * 1024 * 1024;
/// Maximum IR text size in the JSON payload (4 MiB).
pub const MAX_IR_BYTES: usize = 4 * 1024 * 1024;

thread_local! {
    /// Length-prefixed source scratch buffer exposed to the host.
    static INPUT_BUF: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
    /// Last compile/tokenize JSON result, drained by the host.
    static OUTPUT_BUF: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
    /// Last token-span buffer, drained by the host.
    static TOKEN_BUF: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
}

fn diag_to_json(d: &syla_diagnostics::Diagnostic, sm: &SourceMap) -> JsonValue {
    let mut m = std::collections::BTreeMap::new();
    m.insert("code".into(), JsonValue::String(d.code.clone()));
    let sev = match d.severity {
        Severity::Error => "error",
        Severity::Warning => "warning",
        Severity::Note => "note",
    };
    m.insert("severity".into(), JsonValue::String(sev.into()));
    m.insert("title".into(), JsonValue::String(d.title.clone()));
    m.insert("message".into(), JsonValue::String(d.message.clone()));
    if let Some(h) = &d.help {
        m.insert("help".into(), JsonValue::String(h.clone()));
    }
    if (d.span.start > 0 || d.span.end > 0)
        && let Some(sf) = sm.get(d.span.file_id) {
            let lc = sf.line_col(d.span.start);
            m.insert("line".into(), JsonValue::Int(lc.line as i64));
            m.insert("col".into(), JsonValue::Int(lc.column as i64));
            m.insert("endLine".into(), JsonValue::Int(sf.line_col(d.span.end).line as i64));
            m.insert("endCol".into(), JsonValue::Int(sf.line_col(d.span.end).column as i64));
        }
    JsonValue::Object(m)
}

fn error_result(code: &str, message: &str) -> String {
    let mut m = std::collections::BTreeMap::new();
    m.insert("ok".into(), JsonValue::Bool(false));
    let mut dm = std::collections::BTreeMap::new();
    dm.insert("code".into(), JsonValue::String(code.into()));
    dm.insert("severity".into(), JsonValue::String("error".into()));
    dm.insert("title".into(), JsonValue::String("Browser compiler".into()));
    dm.insert("message".into(), JsonValue::String(message.into()));
    m.insert("diagnostics".into(), JsonValue::Array(vec![JsonValue::Object(dm)]));
    m.insert("ir".into(), JsonValue::String(String::new()));
    m.insert("wasm_base64".into(), JsonValue::String(String::new()));
    m.insert("c_source".into(), JsonValue::String(String::new()));
    m.insert("fmt_source".into(), JsonValue::String(String::new()));
    m.insert("module_uses".into(), JsonValue::Array(Vec::new()));
    JsonValue::Object(m).to_json_string()
}

/// Compiles `source` to WASM and returns a JSON object with:
/// `ok`, `diagnostics` (code/severity/title/message/help/line/col/endLine/endCol),
/// `ir`, `wasm_base64`, `c_source`, `fmt_source`, `module_uses`.
///
/// Pure host-side entry point (also used by tests); the browser Worker calls
/// the pointer/length ABI (`syla_compile`) instead.
pub fn compile_source_json(source: &str, opt: bool) -> String {
    compile_internal(source, opt)
}

fn compile_internal(source: &str, opt: bool) -> String {
    if source.len() > MAX_SOURCE_BYTES {
        return error_result(
            "E_BRIDGE_SIZE",
            &format!(
                "Source is {} bytes; the browser compiler accepts at most {} bytes.",
                source.len(),
                MAX_SOURCE_BYTES
            ),
        );
    }
    // Invalid UTF-8 cannot arrive through `&str` on the host path, but the
    // memory path validates explicitly before calling this.
    let mut sm = SourceMap::new();
    let mut bag = DiagnosticBag::new();
    let fid = sm.add_file("playground.syla", source);
    let (toks, lex_diags, comments) = tokenize_with_comments(fid, source);
    bag.extend(lex_diags);

    let parsed = parse_with_comments(&toks, comments);
    bag.extend(parsed.diagnostics);
    let program = parsed.program;

    // Single-file browser profile: local modules and package imports are
    // rejected explicitly (never silently dropped).
    let mut module_uses: Vec<String> = Vec::new();
    for stmt in &program.statements {
        if let syla_ast::StmtKind::UseModule { path, .. } = &stmt.kind {
            module_uses.push(path.join("::"));
        }
    }

    let success = !bag.has_errors();
    let mut ir_text = String::new();
    let mut wasm_b64 = String::new();
    let mut c_source = String::new();
    let mut fmt_source = String::new();

    if success {
        let checked = analyze(&program);
        bag.extend(checked.diagnostics.clone());
        if !bag.has_errors() {
            let safety = verify(&checked);
            bag.extend(safety.diagnostics);
            if !bag.has_errors() {
                let mut ir = lower(&checked);
                let opt_level = if opt {
                    OptLevel::Standard
                } else {
                    OptLevel::None
                };
                optimize(&mut ir, opt_level);
                match syla_ir::verify::verify(&ir) {
                    Ok(()) => {
                        ir_text = ir.pretty_print();
                        if ir_text.len() > MAX_IR_BYTES {
                            ir_text.truncate(MAX_IR_BYTES);
                        }
                        let wasm_bytes = syla_codegen::wasm::emit_wasm_binary(&ir);
                        if wasm_bytes.len() <= MAX_WASM_BYTES {
                            wasm_b64 = base64_encode(&wasm_bytes);
                        } else {
                            bag.push(syla_diagnostics::Diagnostic::error(
                                "E_BRIDGE_WASM_SIZE",
                                "Generated WebAssembly is too large for the browser playground",
                                format!(
                                    "Program compiled to {} bytes of WebAssembly; the browser limit is {}.",
                                    wasm_bytes.len(),
                                    MAX_WASM_BYTES
                                ),
                                syla_diagnostics::Span::dummy(),
                            ));
                        }
                        c_source = syla_codegen::c99::emit_c99(&ir);
                    }
                    Err(violations) => {
                        for v in violations {
                            bag.push(syla_diagnostics::Diagnostic::error(
                                "E0900",
                                "Internal compiler error",
                                format!("lowered IR is malformed: {v}"),
                                syla_diagnostics::Span::dummy(),
                            ));
                        }
                    }
                }
            }
        }
        // Formatting (canonical style) only when the program parsed cleanly.
        if !bag
            .items()
            .iter()
            .any(|d| d.code.starts_with("E00") || d.code.starts_with("E01"))
        {
            fmt_source = format_program_preserving_comments(&program);
        }
    }

    if !module_uses.is_empty() {
        bag.push(syla_diagnostics::Diagnostic::error(
            "E_BRIDGE_MODULE",
            "Multi-file programs are not supported in the browser playground",
            format!(
                "This program uses local module(s): {}. The browser compiler is single-file; run multi-file programs with the `syla` CLI.",
                module_uses.join(", ")
            ),
            syla_diagnostics::Span::dummy(),
        ));
        wasm_b64.clear();
        c_source.clear();
    }

    let ok = !bag.has_errors() && !wasm_b64.is_empty();
    let diags: Vec<JsonValue> = bag.items().iter().map(|d| diag_to_json(d, &sm)).collect();
    let mut m = std::collections::BTreeMap::new();
    m.insert("ok".into(), JsonValue::Bool(ok));
    m.insert("diagnostics".into(), JsonValue::Array(diags));
    m.insert("ir".into(), JsonValue::String(ir_text));
    m.insert("wasm_base64".into(), JsonValue::String(wasm_b64));
    m.insert("c_source".into(), JsonValue::String(c_source));
    m.insert("fmt_source".into(), JsonValue::String(fmt_source));
    m.insert(
        "module_uses".into(),
        JsonValue::Array(
            module_uses
                .into_iter()
                .map(JsonValue::String)
                .collect::<Vec<_>>(),
        ),
    );
    JsonValue::Object(m).to_json_string()
}

fn kind_code(kind: &TokenKind) -> u32 {
    match kind {
        TokenKind::IntLit(_)
        | TokenKind::FloatLit(_)
        | TokenKind::StringLit(_)
        | TokenKind::CharLit(_)
        | TokenKind::BoolLit(_)
        | TokenKind::NothingLit => 1,
        TokenKind::Ident(_) => 2,
        TokenKind::KwLet
        | TokenKind::KwSet
        | TokenKind::KwCalculate
        | TokenKind::KwYield
        | TokenKind::KwPrint
        | TokenKind::KwIf
        | TokenKind::KwThen
        | TokenKind::KwElse
        | TokenKind::KwWhile
        | TokenKind::KwFor
        | TokenKind::KwRepeat
        | TokenKind::KwDo
        | TokenKind::KwEnd
        | TokenKind::KwReturn
        | TokenKind::KwBreak
        | TokenKind::KwContinue
        | TokenKind::KwDefine
        | TokenKind::KwFn
        | TokenKind::KwStruct
        | TokenKind::KwEnum
        | TokenKind::KwImpl
        | TokenKind::KwMatch
        | TokenKind::KwCase
        | TokenKind::KwUse
        | TokenKind::KwImport
        | TokenKind::KwModule
        | TokenKind::KwRequire
        | TokenKind::KwExtend
        | TokenKind::KwExtern
        | TokenKind::KwEdition
        | TokenKind::KwTest
        | TokenKind::KwAssert
        | TokenKind::KwMut
        | TokenKind::KwConst
        | TokenKind::KwSpawn
        | TokenKind::KwAwait
        | TokenKind::KwAnd
        | TokenKind::KwOr
        | TokenKind::KwNot => 3,
        _ => 4,
    }
}

/// Lexes `source` and stores compact token spans (start, end, kind) as
/// little-endian `u32` triples for the editor highlighter.
pub fn token_spans_json(source: &str) -> Vec<u8> {
    let mut sm = SourceMap::new();
    let fid = sm.add_file("playground.syla", source);
    let (toks, _d, comments) = tokenize_with_comments(fid, source);
    let mut recs: Vec<(usize, usize, u32)> = Vec::new();
    for t in &toks {
        if t.span.end > t.span.start {
            recs.push((t.span.start, t.span.end, kind_code(&t.kind)));
        }
    }
    for c in &comments {
        recs.push((c.span.start, c.span.end, 5));
    }
    recs.sort_by_key(|r| r.0);
    let mut out = Vec::with_capacity(recs.len() * 12);
    for (s, e, k) in recs {
        out.extend_from_slice(&(s as u32).to_le_bytes());
        out.extend_from_slice(&(e as u32).to_le_bytes());
        out.extend_from_slice(&k.to_le_bytes());
    }
    out
}

fn base64_encode(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = if chunk.len() > 1 { chunk[1] as u32 } else { 0 };
        let b2 = if chunk.len() > 2 { chunk[2] as u32 } else { 0 };
        let triple = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((triple >> 18) & 0x3f) as usize] as char);
        out.push(TABLE[((triple >> 12) & 0x3f) as usize] as char);
        if chunk.len() > 1 {
            out.push(TABLE[((triple >> 6) & 0x3f) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(TABLE[(triple & 0x3f) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

/// Drains the pending output buffer (compile result JSON).
pub fn take_output() -> Vec<u8> {
    OUTPUT_BUF.with(|b| std::mem::take(&mut *b.borrow_mut()))
}

/// Drains the pending token buffer.
pub fn take_tokens() -> Vec<u8> {
    TOKEN_BUF.with(|b| std::mem::take(&mut *b.borrow_mut()))
}

// ------------------------------------------------------------------
// WASM exports (pointer/length ABI over linear memory)
// ------------------------------------------------------------------

/// Parses the worker request JSON `{"source": "...", "opt": true, "op": "compile"|"tokens"|"format"}`.
/// The `format` op returns `{"ok":..., "fmt_source":..., "diagnostics":[...]}`.
fn handle_request_json(req: &str) -> String {
    let val = match parse_json(req) {
        Ok(v) => v,
        Err(e) => return error_result("E_BRIDGE_JSON", &format!("Invalid request JSON: {e}")),
    };
    let source = val.get("source").and_then(|v| v.as_str()).unwrap_or("");
    let opt = val.get("opt").and_then(|v| v.as_bool()).unwrap_or(true);
    let op = val.get("op").and_then(|v| v.as_str()).unwrap_or("compile");
    match op {
        "tokens" => {
            let bytes = token_spans_json(source);
            TOKEN_BUF.with(|b| *b.borrow_mut() = bytes);
            r#"{"ok":true}"#.to_string()
        }
        "format" => {
            let mut sm = SourceMap::new();
            let mut bag = DiagnosticBag::new();
            let fid = sm.add_file("playground.syla", source);
            let (toks, lex_diags, comments) = tokenize_with_comments(fid, source);
            bag.extend(lex_diags);
            let parsed = parse_with_comments(&toks, comments);
            bag.extend(parsed.diagnostics);
            let mut m = std::collections::BTreeMap::new();
            let has_parse_error = bag.items().iter().any(|d| {
                d.code.starts_with("E00") || d.code.starts_with("E01")
            });
            m.insert("ok".into(), JsonValue::Bool(!has_parse_error));
            m.insert("fmt_source".into(), JsonValue::String(if has_parse_error {
                String::new()
            } else {
                format_program_preserving_comments(&parsed.program)
            }));
            let diags: Vec<JsonValue> = bag.items().iter().map(|d| diag_to_json(d, &sm)).collect();
            m.insert("diagnostics".into(), JsonValue::Array(diags));
            JsonValue::Object(m).to_json_string()
        }
        _ => compile_internal(source, opt),
    }
}

/// Writes `bytes` into `buf` and returns its length.
fn store_output(buf: &'static std::thread::LocalKey<RefCell<Vec<u8>>>, bytes: Vec<u8>) -> i32 {
    let len = bytes.len() as i32;
    buf.with(|b| *b.borrow_mut() = bytes);
    len
}

/// # Safety
/// `ptr` must point to `len` readable bytes (or `len` must be 0).
unsafe fn read_memory(ptr: u32, len: u32) -> Result<Vec<u8>, String> {
    if len == 0 {
        return Ok(Vec::new());
    }
    if ptr == 0 {
        return Err("null source pointer".into());
    }
    if len as usize > MAX_SOURCE_BYTES {
        return Err(format!(
            "request of {len} bytes exceeds the {} byte limit",
            MAX_SOURCE_BYTES
        ));
    }
    let slice = unsafe { std::slice::from_raw_parts(ptr as *const u8, len as usize) };
    Ok(slice.to_vec())
}

#[unsafe(no_mangle)]
pub extern "C" fn syla_version() -> i32 {
    1
}

/// Pointer to the source scratch buffer. The host copies the request JSON
/// here (up to `MAX_SOURCE_BYTES`) and passes its byte length to
/// `syla_compile`.
#[unsafe(no_mangle)]
pub extern "C" fn syla_input_ptr() -> *mut u8 {
    INPUT_BUF.with(|b| {
        let mut v = b.borrow_mut();
        if v.len() < MAX_SOURCE_BYTES {
            v.resize(MAX_SOURCE_BYTES, 0);
        }
        v.as_mut_ptr()
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn syla_input_capacity() -> i32 {
    MAX_SOURCE_BYTES as i32
}

/// Runs a compile/format request. Returns the byte length of the stored JSON
/// result, or a negative value on failure (result still stored).
#[unsafe(no_mangle)]
pub extern "C" fn syla_compile(len: u32) -> i32 {
    let ptr = INPUT_BUF.with(|b| b.borrow().as_ptr() as u32);
    let bytes = match unsafe { read_memory(ptr, len) } {
        Ok(b) => b,
        Err(e) => return store_output(&OUTPUT_BUF, error_result("E_BRIDGE_SIZE", &e).into_bytes()),
    };
    let req = match String::from_utf8(bytes) {
        Ok(s) => s,
        Err(e) => {
            return store_output(
                &OUTPUT_BUF,
                error_result("E_BRIDGE_UTF8", &format!("Request is not valid UTF-8: {e}")).into_bytes(),
            );
        }
    };
    store_output(&OUTPUT_BUF, handle_request_json(&req).into_bytes())
}

/// Tokenizes the request source for syntax highlighting. The request JSON
/// must be `{"source": "...", "op": "tokens"}`.
#[unsafe(no_mangle)]
pub extern "C" fn syla_tokens(len: u32) -> i32 {
    let ptr = INPUT_BUF.with(|b| b.borrow().as_ptr() as u32);
    let bytes = match unsafe { read_memory(ptr, len) } {
        Ok(b) => b,
        Err(e) => return store_output(&TOKEN_BUF, e.into_bytes()),
    };
    let req = match String::from_utf8(bytes) {
        Ok(s) => s,
        Err(e) => return store_output(&TOKEN_BUF, format!("invalid UTF-8: {e}").into_bytes()),
    };
    let val = match parse_json(&req) {
        Ok(v) => v,
        Err(e) => return store_output(&TOKEN_BUF, format!("invalid JSON: {e}").into_bytes()),
    };
    let source = val.get("source").and_then(|v| v.as_str()).unwrap_or("");
    store_output(&TOKEN_BUF, token_spans_json(source))
}

#[unsafe(no_mangle)]
pub extern "C" fn syla_output_ptr() -> *mut u8 {
    OUTPUT_BUF.with(|b| b.borrow_mut().as_mut_ptr())
}

#[unsafe(no_mangle)]
pub extern "C" fn syla_output_len() -> i32 {
    OUTPUT_BUF.with(|b| b.borrow().len() as i32)
}

#[unsafe(no_mangle)]
pub extern "C" fn syla_free_output() {
    OUTPUT_BUF.with(|b| b.borrow_mut().clear());
}

#[unsafe(no_mangle)]
pub extern "C" fn syla_token_ptr() -> *mut u8 {
    TOKEN_BUF.with(|b| b.borrow_mut().as_mut_ptr())
}

#[unsafe(no_mangle)]
pub extern "C" fn syla_token_len() -> i32 {
    TOKEN_BUF.with(|b| b.borrow().len() as i32)
}

#[unsafe(no_mangle)]
pub extern "C" fn syla_free_tokens() {
    TOKEN_BUF.with(|b| b.borrow_mut().clear());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compiles_hello_to_wasm() {
        let json = compile_internal(
            "Edition 2026.\nLet x be 20.\nCalculate y as x + 22.\nYield y.\n",
            true,
        );
        let v = parse_json(&json).expect("valid JSON");
        assert_eq!(v.get("ok").and_then(|v| v.as_bool()), Some(true), "json={json}");
        let b64 = v.get("wasm_base64").and_then(|v| v.as_str()).unwrap();
        let bytes = base64_decode_for_test(b64);
        assert!(bytes.starts_with(b"\x00asm\x01\x00\x00\x00"), "expected WASM magic");
        let ir = v.get("ir").and_then(|v| v.as_str()).unwrap_or("");
        assert!(ir.contains("__main"), "IR should contain __main: {ir}");
    }

    #[test]
    fn invalid_source_returns_diagnostics() {
        let json = compile_internal("Please compute something random.\n", true);
        let v = parse_json(&json).expect("valid JSON");
        assert_eq!(v.get("ok").and_then(|v| v.as_bool()), Some(false));
        let diags = v.get("diagnostics").and_then(|v| v.as_array()).unwrap();
        assert!(!diags.is_empty());
        assert_eq!(
            diags[0].get("code").and_then(|v| v.as_str()),
            Some("E0105")
        );
    }

    #[test]
    fn module_use_is_rejected_explicitly() {
        let json = compile_internal(
            "Edition 2026.\nUse module math_helpers.\nYield square_int(12).\n",
            true,
        );
        let v = parse_json(&json).expect("valid JSON");
        assert_eq!(v.get("ok").and_then(|v| v.as_bool()), Some(false));
        let uses = v.get("module_uses").and_then(|v| v.as_array()).unwrap();
        assert_eq!(uses.len(), 1);
    }

    #[test]
    fn format_op_round_trips() {
        let json = handle_request_json(
            r#"{"op":"format","source":"Edition 2026.\nLet x be 20.\nYield x.\n"}"#,
        );
        let v = parse_json(&json).expect("valid JSON");
        assert_eq!(v.get("ok").and_then(|v| v.as_bool()), Some(true));
        let fmt = v.get("fmt_source").and_then(|v| v.as_str()).unwrap_or("");
        assert!(fmt.contains("20"), "formatted source: {fmt}");
    }

    #[test]
    fn token_spans_cover_source() {
        let spans = token_spans_json("Let x be 20.");
        assert!(!spans.is_empty());
        assert_eq!(spans.len() % 12, 0);
    }

    fn base64_decode_for_test(b64: &str) -> Vec<u8> {
        const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let mut rev = [255u8; 256];
        for (i, &c) in TABLE.iter().enumerate() {
            rev[c as usize] = i as u8;
        }
        let mut out = Vec::new();
        for chunk in b64.as_bytes().chunks(4) {
            if chunk.len() < 4 {
                break;
            }
            let mut vals = [0u32; 4];
            for (i, &b) in chunk.iter().enumerate() {
                vals[i] = if b == b'=' { 0 } else { rev[b as usize] as u32 };
            }
            let triple = (vals[0] << 18) | (vals[1] << 12) | (vals[2] << 6) | vals[3];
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
}
