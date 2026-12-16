//! Zero-dependency HTTP server and static exporter for the SYLA Browser WASM Playground.

use std::collections::BTreeMap;
use std::fs;
use std::io::{Read, Write};
use std::net::{IpAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, mpsc};
use std::time::Duration;

use syla_codegen::{native, wasm};
use syla_diagnostics::Severity;
use syla_lsp::json::{JsonValue, parse_json};
use syla_opt::OptLevel;

use crate::pipeline::{FormatStyle, compile_source_in_dir, format_program};
use crate::tools::render_mermaid_for_program;

const EMBED_INDEX_HTML: &str = include_str!("../../../playground/index.html");
const EMBED_STYLE_CSS: &str = include_str!("../../../playground/style.css");
const EMBED_APP_JS: &str = include_str!("../../../playground/app.js");
const EMBED_LEARN_HTML: &str = include_str!("../../../playground/learn/index.html");
const EMBED_DOCS_HTML: &str = include_str!("../../../playground/docs/index.html");
const EMBED_DOWNLOADS_HTML: &str = include_str!("../../../playground/downloads/index.html");
const EMBED_STATUS_HTML: &str = include_str!("../../../playground/status/index.html");
const EMBED_PLAYGROUND_HTML: &str = include_str!("../../../playground/playground/index.html");
const EMBED_COMMUNITY_HTML: &str = include_str!("../../../playground/community/index.html");

/// Sub-pages exported to static hosting, in addition to the root index.
const SUBPAGES: [(&str, &str); 6] = [
    ("learn", EMBED_LEARN_HTML),
    ("docs", EMBED_DOCS_HTML),
    ("downloads", EMBED_DOWNLOADS_HTML),
    ("status", EMBED_STATUS_HTML),
    ("playground", EMBED_PLAYGROUND_HTML),
    ("community", EMBED_COMMUNITY_HTML),
];

const MAX_HEADER_BYTES: usize = 64 * 1024;
const MAX_BODY_BYTES: usize = 256 * 1024;
const MAX_CONCURRENT_REQUESTS: usize = 16;
const SOCKET_TIMEOUT: Duration = Duration::from_secs(5);
const COMPILE_TIMEOUT: Duration = Duration::from_secs(5);

struct ActiveWorkerGuard(Arc<AtomicUsize>);
impl Drop for ActiveWorkerGuard {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

fn is_loopback_host(host: &str) -> bool {
    let trimmed = host.trim().trim_start_matches('[').trim_end_matches(']');
    if trimmed.eq_ignore_ascii_case("localhost") {
        return true;
    }
    trimmed.parse::<IpAddr>().is_ok_and(|ip| ip.is_loopback())
}

fn is_loopback_origin(origin: &str) -> bool {
    let lower = origin.trim().to_ascii_lowercase();
    let rest = lower
        .strip_prefix("http://")
        .or_else(|| lower.strip_prefix("https://"));
    let Some(authority) = rest else {
        return false;
    };
    let authority = authority.split('/').next().unwrap_or("");
    let host = if let Some(after_bracket) = authority.strip_prefix('[') {
        after_bracket.split(']').next().unwrap_or("")
    } else {
        authority.split(':').next().unwrap_or("")
    };
    is_loopback_host(host)
}

/// CLI entrypoint for `syla playground [--port <N>] [--host <IP>] [--allow-remote] [--export-static <dir>]`.
pub fn cmd_playground(args: &[String]) -> i32 {
    let mut host = "127.0.0.1".to_string();
    let mut allow_remote = false;
    let mut port: u16 = 7878;
    let mut export_static: Option<PathBuf> = None;
    let mut examples_dir: Option<PathBuf> = None;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--port" => {
                if i + 1 >= args.len() {
                    eprintln!("Missing port number after `--port`");
                    return 1;
                }
                match args[i + 1].parse::<u16>() {
                    Ok(p) => port = p,
                    Err(_) => {
                        eprintln!("Invalid port `{}`", args[i + 1]);
                        return 1;
                    }
                }
                i += 2;
            }
            "--host" => {
                if i + 1 >= args.len() {
                    eprintln!("Missing host address after `--host`");
                    return 1;
                }
                host = args[i + 1].clone();
                i += 2;
            }
            "--allow-remote" => {
                allow_remote = true;
                i += 1;
            }
            "--export-static" => {
                if i + 1 >= args.len() {
                    eprintln!("Missing directory path after `--export-static`");
                    return 1;
                }
                export_static = Some(PathBuf::from(&args[i + 1]));
                i += 2;
            }
            "--examples-dir" => {
                if i + 1 >= args.len() {
                    eprintln!("Missing path after `--examples-dir`");
                    return 1;
                }
                examples_dir = Some(PathBuf::from(&args[i + 1]));
                i += 2;
            }
            "--help" | "-h" => {
                print_playground_help();
                return 0;
            }
            other => {
                eprintln!("Unknown option `{}` for `syla playground`.", other);
                print_playground_help();
                return 1;
            }
        }
    }

    if let Some(out_dir) = export_static {
        match export_static_bundle(&out_dir, examples_dir.as_deref()) {
            Ok(count) => {
                println!(
                    "Exported static SYLA WASM playground ({} examples) to `{}`",
                    count,
                    out_dir.display()
                );
                return 0;
            }
            Err(e) => {
                eprintln!("Failed to export static playground: {}", e);
                return 1;
            }
        }
    }

    if !is_loopback_host(&host) && !allow_remote {
        eprintln!(
            "Refusing to bind unauthenticated playground server to non-loopback address `{}` without `--allow-remote`.",
            host
        );
        return 1;
    }

    let bind_addr = format!("{}:{}", host, port);
    let listener = match TcpListener::bind(&bind_addr) {
        Ok(l) => l,
        Err(e) => {
            eprintln!("Failed to bind `{}`: {}", bind_addr, e);
            return 1;
        }
    };
    let actual_addr = listener
        .local_addr()
        .map(|a| a.to_string())
        .unwrap_or(bind_addr);
    println!("SYLA playground listening on http://{}", actual_addr);
    let _ = std::io::stdout().flush();

    let resolved_examples = find_examples_dir(examples_dir.as_deref());
    let resolved_assets = find_playground_dir();
    let active_workers = Arc::new(AtomicUsize::new(0));

    for stream in listener.incoming() {
        match stream {
            Ok(mut conn) => {
                let prev = active_workers.fetch_add(1, Ordering::SeqCst);
                if prev >= MAX_CONCURRENT_REQUESTS {
                    active_workers.fetch_sub(1, Ordering::SeqCst);
                    let _ = conn.set_write_timeout(Some(SOCKET_TIMEOUT));
                    let _ = write_http_response(
                        &mut conn,
                        503,
                        "application/json; charset=utf-8",
                        br#"{"ok":false,"error":"Playground server busy; too many concurrent requests"}"#,
                        None,
                    );
                    continue;
                }
                let guard = ActiveWorkerGuard(Arc::clone(&active_workers));
                let ex_dir = resolved_examples.clone();
                let assets_dir = resolved_assets.clone();
                std::thread::spawn(move || {
                    let _guard = guard;
                    let _ = handle_connection(conn, ex_dir.as_deref(), assets_dir.as_deref());
                });
            }
            Err(e) => {
                eprintln!("Playground accept error: {}", e);
            }
        }
    }
    0
}

fn print_playground_help() {
    println!("Usage: syla playground [options]");
    println!();
    println!("OPTIONS:");
    println!("  --port <N>              TCP port to listen on (default: 7878; 0 picks an ephemeral port)");
    println!("  --host <IP>             Bind address (default: 127.0.0.1; non-loopback requires --allow-remote)");
    println!("  --allow-remote          Explicitly allow binding to a non-loopback address");
    println!("  --export-static <dir>   Pre-compile examples to `.wasm` + `static_bundle.json` for static hosting");
    println!("  --examples-dir <dir>    Override directory containing `.syla` playground examples");
}

fn find_playground_dir() -> Option<PathBuf> {
    if let Ok(cwd) = std::env::current_dir() {
        let p = cwd.join("playground");
        if p.join("index.html").is_file() {
            return Some(p);
        }
    }
    None
}

fn find_examples_dir(explicit: Option<&Path>) -> Option<PathBuf> {
    if let Some(p) = explicit
        && p.is_dir() {
            return Some(p.to_path_buf());
        }
    if let Ok(cwd) = std::env::current_dir() {
        let mut cur = Some(cwd.as_path());
        while let Some(dir) = cur {
            let cand = dir.join("examples");
            if cand.is_dir() {
                return Some(cand);
            }
            cur = dir.parent();
        }
    }
    if let Ok(exe) = std::env::current_exe() {
        let mut cur = exe.parent();
        while let Some(dir) = cur {
            let cand = dir.join("examples");
            if cand.is_dir() {
                return Some(cand);
            }
            cur = dir.parent();
        }
    }
    None
}

#[derive(Debug, Clone)]
struct ExampleEntry {
    id: String,
    name: String,
    filename: String,
    source: String,
    /// Confined virtual module files available to the browser compiler for
    /// this example (relative path below the examples directory -> source).
    files: BTreeMap<String, String>,
}

/// Collects the local module files used (transitively) by `source`, confined
/// to `examples_root`. The resulting map is embedded in the browser bundle so
/// edits to the main program still resolve its bundled modules in memory.
fn collect_virtual_module_files(
    examples_root: &Path,
    source: &str,
) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    let Ok(canon_root) = std::fs::canonicalize(examples_root) else {
        return out;
    };
    let mut stack: Vec<PathBuf> = Vec::new();
    collect_module_files_from_source(source, &canon_root, &canon_root, &mut out, &mut stack);
    out
}

fn collect_module_files_from_source(
    source: &str,
    canon_root: &Path,
    dir: &Path,
    out: &mut BTreeMap<String, String>,
    stack: &mut Vec<PathBuf>,
) {
    let mut sm = syla_diagnostics::SourceMap::new();
    let fid = sm.add_file("main.syla", source);
    let (toks, _diags, comments) = syla_lexer::tokenize_with_comments(fid, source);
    let parsed = syla_parser::parse_with_comments(&toks, comments);
    for stmt in &parsed.program.statements {
        let syla_ast::StmtKind::UseModule { path, .. } = &stmt.kind else {
            continue;
        };
        if path.is_empty()
            || path[0] == "std"
            || crate::pipeline::is_builtin_std_module(&path[0])
        {
            continue;
        }
        let rel = syla_diagnostics::build_module_rel_path(path);
        if syla_diagnostics::rel_path_has_escape(&rel) {
            continue;
        }
        let Ok(Some((file, _legacy))) = syla_diagnostics::resolve_module_in_dir(dir, path) else {
            continue;
        };
        if !syla_diagnostics::module_path_is_confined(&file, &[canon_root]) {
            continue;
        }
        let Ok(canon) = std::fs::canonicalize(&file) else {
            continue;
        };
        if stack.contains(&canon) {
            continue;
        }
        let Ok(mod_src) = std::fs::read_to_string(&canon) else {
            continue;
        };
        let Ok(rel_to_root) = canon.strip_prefix(canon_root) else {
            continue;
        };
        let key = rel_to_root.to_string_lossy().replace('\\', "/");
        out.entry(key).or_insert_with(|| mod_src.clone());
        let mod_dir = canon.parent().unwrap_or(canon_root).to_path_buf();
        stack.push(canon);
        collect_module_files_from_source(&mod_src, canon_root, &mod_dir, out, stack);
        stack.pop();
    }
}

fn json_files_object(files: &BTreeMap<String, String>) -> JsonValue {
    let mut obj = BTreeMap::new();
    for (k, v) in files {
        obj.insert(k.clone(), JsonValue::String(v.clone()));
    }
    JsonValue::Object(obj)
}

fn load_examples(examples_dir: Option<&Path>) -> Vec<ExampleEntry> {
    let mut list = Vec::new();
    if let Some(dir) = examples_dir
        && let Ok(rd) = fs::read_dir(dir) {
            let mut paths: Vec<PathBuf> = rd
                .filter_map(|e| e.ok().map(|d| d.path()))
                .filter(|p| syla_diagnostics::is_canonical_source_path(p))
                .collect();
            paths.sort();
            for p in paths {
                if let Ok(source) = fs::read_to_string(&p) {
                    let filename = p
                        .file_name()
                        .and_then(|s| s.to_str())
                        .unwrap_or("example.syla")
                        .to_string();
                    let stem = p
                        .file_stem()
                        .and_then(|s| s.to_str())
                        .unwrap_or("example")
                        .to_string();
                    let files = collect_virtual_module_files(dir, &source);
                    list.push(ExampleEntry {
                        id: stem.clone(),
                        name: stem.replace('_', " "),
                        filename,
                        source,
                        files,
                    });
                }
            }
        }
    if list.is_empty() {
        list.push(ExampleEntry {
            id: "hello_syla".into(),
            name: "hello syla".into(),
            filename: "hello_syla.syla".into(),
            source: "Edition 2026.\nLet x be 20.\nCalculate y as x + 22.\nYield y.\n".into(),
            files: BTreeMap::new(),
        });
    }
    list
}

fn export_static_bundle(out_dir: &Path, examples_dir: Option<&Path>) -> Result<usize, String> {
    let wasm_dir = out_dir.join("examples");
    fs::create_dir_all(&wasm_dir)
        .map_err(|e| format!("Failed creating `{}`: {}", wasm_dir.display(), e))?;

    let assets_dir = find_playground_dir();
    let index_html = load_asset(assets_dir.as_deref(), "index.html", EMBED_INDEX_HTML);
    let style_css = load_asset(assets_dir.as_deref(), "style.css", EMBED_STYLE_CSS);
    let app_js = load_asset(assets_dir.as_deref(), "app.js", EMBED_APP_JS);

    fs::write(out_dir.join("index.html"), index_html)
        .map_err(|e| format!("Failed writing index.html: {}", e))?;
    fs::write(out_dir.join("style.css"), style_css)
        .map_err(|e| format!("Failed writing style.css: {}", e))?;
    fs::write(out_dir.join("app.js"), app_js)
        .map_err(|e| format!("Failed writing app.js: {}", e))?;

    // Subpages (served at learn/, docs/, downloads/, status/, playground/, community/).
    for (sub, embed) in SUBPAGES {
        let sub_dir = out_dir.join(sub);
        fs::create_dir_all(&sub_dir)
            .map_err(|e| format!("Failed creating `{}`: {}", sub_dir.display(), e))?;
        let page = load_asset(assets_dir.as_deref(), &format!("{sub}/index.html"), embed);
        fs::write(sub_dir.join("index.html"), page)
            .map_err(|e| format!("Failed writing {sub}/index.html: {}", e))?;
    }

    // Brand assets: logos, favicon, social card and locally hosted fonts.
    if let Some(dir) = assets_dir.as_deref()
        && dir.join("assets").is_dir()
    {
        copy_dir_all(&dir.join("assets"), &out_dir.join("assets"))
            .map_err(|e| format!("Failed copying site assets: {}", e))?;
    }

    // Browser compiler asset (genuine SYLA -> WASM compiler in a worker).
    // Copied when present next to the CLI or in the target tree; the page
    // degrades to the local-server / precompiled-example paths without it.
    if let Some(asset) = find_web_compiler_asset() {
        fs::copy(&asset, out_dir.join("syla_web.wasm"))
            .map_err(|e| format!("Failed copying browser compiler asset: {}", e))?;
    }

    let dir = find_examples_dir(examples_dir);
    let examples = load_examples(dir.as_deref());
    let mut bundle_items = Vec::new();
    for ex in &examples {
        let compiled = compile_payload(
            &ex.filename,
            &ex.source,
            dir.as_deref(),
            FormatStyle::Preserve,
            true,
        );
        if let Some(ref wasm_bytes) = compiled.wasm_bytes {
            let wasm_path = wasm_dir.join(format!("{}.wasm", ex.id));
            fs::write(&wasm_path, wasm_bytes)
                .map_err(|e| format!("Failed writing `{}`: {}", wasm_path.display(), e))?;
        }
        let mut obj = compiled.into_json_map();
        obj.insert("id".into(), JsonValue::String(ex.id.clone()));
        obj.insert("name".into(), JsonValue::String(ex.name.clone()));
        obj.insert("filename".into(), JsonValue::String(ex.filename.clone()));
        obj.insert("source".into(), JsonValue::String(ex.source.clone()));
        obj.insert("files".into(), json_files_object(&ex.files));
        if let Some(reason) = obj.get("browser_unsupported").and_then(|v| v.as_str()) {
            obj.insert("name".into(), JsonValue::String(format!("{} (CLI only: {})", ex.name, reason)));
        }
        bundle_items.push(JsonValue::Object(obj));
    }

    let mut root = BTreeMap::new();
    root.insert("examples".into(), JsonValue::Array(bundle_items));
    let bundle_json = JsonValue::Object(root).to_string();
    fs::write(out_dir.join("static_bundle.json"), bundle_json)
        .map_err(|e| format!("Failed writing static_bundle.json: {}", e))?;

    Ok(examples.len())
}

fn copy_dir_all(src: &Path, dst: &Path) -> std::io::Result<()> {
    fs::create_dir_all(dst)?;
    for entry in fs::read_dir(src)? {
        let entry = entry?;
        let path = entry.path();
        let target = dst.join(entry.file_name());
        if path.is_dir() {
            copy_dir_all(&path, &target)?;
        } else {
            fs::copy(&path, &target)?;
        }
    }
    Ok(())
}

/// Resolve a request path below `/assets/` to a file inside the assets
/// directory, rejecting traversal attempts and directories.
fn resolve_asset_file(assets_dir: Option<&Path>, path: &str) -> Option<PathBuf> {
    let rel = path.strip_prefix("/assets/")?;
    if rel.is_empty() || rel.contains("..") || rel.contains('\\') || rel.contains(':') {
        return None;
    }
    let base = assets_dir?.join("assets");
    let candidate = base.join(rel);
    if candidate.is_file() { Some(candidate) } else { None }
}

fn asset_content_type(path: &Path) -> &'static str {
    match path.extension().and_then(|e| e.to_str()).unwrap_or("") {
        "svg" => "image/svg+xml",
        "woff2" => "font/woff2",
        "css" => "text/css; charset=utf-8",
        "png" => "image/png",
        "txt" => "text/plain; charset=utf-8",
        _ => "application/octet-stream",
    }
}

fn load_asset(dir: Option<&Path>, filename: &str, fallback: &str) -> String {
    if let Some(d) = dir
        && let Ok(s) = fs::read_to_string(d.join(filename)) {
            return s;
        }
    fallback.to_string()
}

/// Locates a built `syla_web.wasm` browser-compiler artifact: (1) next to
/// the executable, (2) in `target/wasm32-unknown-unknown/{release,debug}/`,
/// or (3) in the current directory tree. Returns `None` when absent;
/// callers then use the local-server or precompiled-example paths.
fn find_web_compiler_asset() -> Option<PathBuf> {
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Ok(exe) = std::env::current_exe()
        && let Some(d) = exe.parent() {
            candidates.push(d.join("syla_web.wasm"));
        }
    if let Ok(cwd) = std::env::current_dir() {
        candidates.push(cwd.join("syla_web.wasm"));
        let mut cur = Some(cwd.as_path());
        while let Some(dir) = cur {
            candidates.push(dir.join("target/wasm32-unknown-unknown/release/syla_web.wasm"));
            candidates.push(dir.join("target/wasm32-unknown-unknown/debug/syla_web.wasm"));
            cur = dir.parent();
        }
    }
    candidates.into_iter().find(|p| p.is_file())
}

fn load_web_compiler_asset() -> Option<Vec<u8>> {
    find_web_compiler_asset().and_then(|p| fs::read(&p).ok())
}

struct CompileOutput {
    ok: bool,
    diagnostics_json: Vec<JsonValue>,
    ir: String,
    graph: String,
    wasm_bytes: Option<Vec<u8>>,
    rust_source: String,
    fmt_source: String,
    /// Present when the program uses a host operation the browser WASM
    /// profile cannot execute (C FFI or Python host calls).
    browser_unsupported: Option<String>,
}

impl CompileOutput {
    fn into_json_map(self) -> BTreeMap<String, JsonValue> {
        let mut obj = BTreeMap::new();
        obj.insert("ok".into(), JsonValue::Bool(self.ok));
        obj.insert("diagnostics".into(), JsonValue::Array(self.diagnostics_json));
        obj.insert("ir".into(), JsonValue::String(self.ir));
        obj.insert("graph".into(), JsonValue::String(self.graph));
        obj.insert(
            "wasm_base64".into(),
            JsonValue::String(
                self.wasm_bytes
                    .as_deref()
                    .map(base64_encode)
                    .unwrap_or_default(),
            ),
        );
        obj.insert("rust_source".into(), JsonValue::String(self.rust_source));
        obj.insert("fmt_source".into(), JsonValue::String(self.fmt_source));
        if let Some(reason) = self.browser_unsupported {
            obj.insert("browser_unsupported".into(), JsonValue::String(reason));
        }
        obj
    }
}

fn compile_payload(
    name: &str,
    source: &str,
    base_dir: Option<&Path>,
    style: FormatStyle,
    opt: bool,
) -> CompileOutput {
    let opt_level = if opt {
        OptLevel::Standard
    } else {
        OptLevel::None
    };
    let unit = compile_source_in_dir(name, source, base_dir, opt_level);
    let ok = !unit.diagnostics.has_errors();
    let diagnostics_json: Vec<JsonValue> = unit
        .diagnostics
        .items()
        .iter()
        .map(|d| {
            let mut m = BTreeMap::new();
            m.insert("code".into(), JsonValue::String(d.code.clone()));
            let sev = match d.severity {
                Severity::Error => "error",
                Severity::Warning => "warning",
                Severity::Note => "note",
            };
            m.insert("severity".into(), JsonValue::String(sev.into()));
            m.insert("title".into(), JsonValue::String(d.title.clone()));
            m.insert("message".into(), JsonValue::String(d.message.clone()));
            if let Some(ref h) = d.help {
                m.insert("help".into(), JsonValue::String(h.clone()));
            }
            if (d.span.start > 0 || d.span.end > 0)
                && let Some(sf) = unit.source_map.get(d.span.file_id) {
                    let lc = sf.line_col(d.span.start);
                    m.insert("line".into(), JsonValue::Int(lc.line as i64));
                    m.insert("col".into(), JsonValue::Int(lc.column as i64));
                }
            JsonValue::Object(m)
        })
        .collect();

    let graph = render_mermaid_for_program(name, &unit.program);
    let fmt_source = if unit
        .diagnostics
        .items()
        .iter()
        .any(|d| d.code.starts_with("E00") || d.code.starts_with("E01"))
    {
        String::new()
    } else {
        format_program(&unit.program, style)
    };

    let browser_unsupported = unit.ir.as_ref().and_then(wasm_host_unsupported);
    let mut diagnostics_json = diagnostics_json;
    let (ir_text, wasm_bytes, rust_source, ok) = if let Some(ref ir) = unit.ir {
        let text = ir.pretty_print();
        if let Some(reason) = &browser_unsupported {
            let mut m = BTreeMap::new();
            m.insert("code".into(), JsonValue::String("E0416".into()));
            m.insert("severity".into(), JsonValue::String("error".into()));
            m.insert("title".into(), JsonValue::String("Host operation unavailable in the browser playground".into()));
            m.insert(
                "message".into(),
                JsonValue::String(format!(
                    "This program uses {reason}, which the browser WebAssembly profile cannot execute. Use the `syla` CLI or `syla playground` server instead."
                )),
            );
            diagnostics_json.push(JsonValue::Object(m));
            (text, None, String::new(), false)
        } else {
            (text, Some(wasm::emit_wasm_binary(ir)), native::emit_rust(ir), ok)
        }
    } else {
        (String::new(), None, String::new(), ok)
    };

    CompileOutput {
        ok,
        diagnostics_json,
        ir: ir_text,
        graph,
        wasm_bytes,
        rust_source,
        fmt_source,
        browser_unsupported,
    }
}

/// Returns a reason when lowered IR uses a host operation the browser
/// WebAssembly profile cannot execute (C FFI or Python host calls).
fn wasm_host_unsupported(ir: &syla_ir::IrModule) -> Option<String> {
    if let Some(name) = ir.extern_fns.first() {
        return Some(format!("foreign function `{name}` (Extern)"));
    }
    for f in &ir.functions {
        for b in &f.blocks {
            for instr in &b.instrs {
                if let syla_ir::IrInstr::Call {
                    callee: syla_ir::CallTarget::Named(name),
                    ..
                } = instr
                    && name.starts_with("py::")
                {
                    return Some(format!("host call `{name}` (std::py)"));
                }
            }
        }
    }
    None
}

fn handle_connection(
    mut stream: TcpStream,
    examples_dir: Option<&Path>,
    assets_dir: Option<&Path>,
) -> std::io::Result<()> {
    let _ = stream.set_read_timeout(Some(SOCKET_TIMEOUT));
    let _ = stream.set_write_timeout(Some(SOCKET_TIMEOUT));

    let req = match read_http_request(&mut stream)? {
        ReadRequestResult::Ok(req) => req,
        ReadRequestResult::HeaderTooLarge => {
            return write_http_response(
                &mut stream,
                431,
                "application/json; charset=utf-8",
                br#"{"ok":false,"error":"Request headers exceed maximum allowed size"}"#,
                None,
            );
        }
        ReadRequestResult::PayloadTooLarge => {
            return write_http_response(
                &mut stream,
                413,
                "application/json; charset=utf-8",
                br#"{"ok":false,"error":"Request payload exceeds 256 KiB limit"}"#,
                None,
            );
        }
        ReadRequestResult::Empty => return Ok(()),
    };

    let allowed_cors = req
        .origin
        .as_deref()
        .filter(|o| is_loopback_origin(o));
    let path = req.target.split('?').next().unwrap_or("/");

    match (req.method.as_str(), path) {
        ("OPTIONS", _) => write_http_response(
            &mut stream,
            204,
            "text/plain; charset=utf-8",
            b"",
            allowed_cors,
        ),
        ("GET", "/" | "/index.html") => {
            let html = load_asset(assets_dir, "index.html", EMBED_INDEX_HTML);
            write_http_response(
                &mut stream,
                200,
                "text/html; charset=utf-8",
                html.as_bytes(),
                allowed_cors,
            )
        }
        ("GET", "/style.css" | "/learn/style.css" | "/docs/style.css" | "/downloads/style.css" | "/status/style.css" | "/playground/style.css" | "/community/style.css") => {
            let css = load_asset(assets_dir, "style.css", EMBED_STYLE_CSS);
            write_http_response(
                &mut stream,
                200,
                "text/css; charset=utf-8",
                css.as_bytes(),
                allowed_cors,
            )
        }
        ("GET", "/app.js" | "/learn/app.js" | "/docs/app.js" | "/downloads/app.js" | "/status/app.js" | "/playground/app.js" | "/community/app.js") => {
            let js = load_asset(assets_dir, "app.js", EMBED_APP_JS);
            write_http_response(
                &mut stream,
                200,
                "application/javascript; charset=utf-8",
                js.as_bytes(),
                allowed_cors,
            )
        }
        ("GET", "/syla_web.wasm") => match load_web_compiler_asset() {
            Some(bytes) => {
                write_http_response(
                    &mut stream,
                    200,
                    "application/wasm",
                    &bytes,
                    allowed_cors,
                )
            }
            None => write_http_response(
                &mut stream,
                404,
                "text/plain; charset=utf-8",
                b"Browser compiler asset not built; build syla_web for wasm32-unknown-unknown",
                allowed_cors,
            ),
        },
        ("GET", "/learn" | "/learn/" | "/learn/index.html") => {
            let html = load_asset(assets_dir, "learn/index.html", EMBED_LEARN_HTML);
            write_http_response(&mut stream, 200, "text/html; charset=utf-8", html.as_bytes(), allowed_cors)
        }
        ("GET", "/docs" | "/docs/" | "/docs/index.html") => {
            let html = load_asset(assets_dir, "docs/index.html", EMBED_DOCS_HTML);
            write_http_response(&mut stream, 200, "text/html; charset=utf-8", html.as_bytes(), allowed_cors)
        }
        ("GET", "/downloads" | "/downloads/" | "/downloads/index.html") => {
            let html = load_asset(assets_dir, "downloads/index.html", EMBED_DOWNLOADS_HTML);
            write_http_response(&mut stream, 200, "text/html; charset=utf-8", html.as_bytes(), allowed_cors)
        }
        ("GET", "/status" | "/status/" | "/status/index.html") => {
            let html = load_asset(assets_dir, "status/index.html", EMBED_STATUS_HTML);
            write_http_response(&mut stream, 200, "text/html; charset=utf-8", html.as_bytes(), allowed_cors)
        }
        ("GET", "/playground" | "/playground/" | "/playground/index.html") => {
            let html = load_asset(assets_dir, "playground/index.html", EMBED_PLAYGROUND_HTML);
            write_http_response(&mut stream, 200, "text/html; charset=utf-8", html.as_bytes(), allowed_cors)
        }
        ("GET", "/community" | "/community/" | "/community/index.html") => {
            let html = load_asset(assets_dir, "community/index.html", EMBED_COMMUNITY_HTML);
            write_http_response(&mut stream, 200, "text/html; charset=utf-8", html.as_bytes(), allowed_cors)
        }
        ("GET", p) if p.starts_with("/assets/") => match resolve_asset_file(assets_dir, p) {
            Some(file) => match fs::read(&file) {
                Ok(bytes) => write_http_response(
                    &mut stream,
                    200,
                    asset_content_type(&file),
                    &bytes,
                    allowed_cors,
                ),
                Err(_) => write_http_response(&mut stream, 404, "text/plain; charset=utf-8", b"Not Found", allowed_cors),
            },
            None => write_http_response(&mut stream, 404, "text/plain; charset=utf-8", b"Not Found", allowed_cors),
        },
        ("GET", "/api/examples") => {
            let arr: Vec<JsonValue> = load_examples(examples_dir)
                .into_iter()
                .map(|ex| {
                    let mut obj = BTreeMap::new();
                    obj.insert("id".into(), JsonValue::String(ex.id));
                    obj.insert("name".into(), JsonValue::String(ex.name));
                    obj.insert("filename".into(), JsonValue::String(ex.filename));
                    obj.insert("source".into(), JsonValue::String(ex.source));
                    obj.insert("files".into(), json_files_object(&ex.files));
                    JsonValue::Object(obj)
                })
                .collect();
            let json = JsonValue::Array(arr).to_string();
            write_http_response(
                &mut stream,
                200,
                "application/json; charset=utf-8",
                json.as_bytes(),
                allowed_cors,
            )
        }
        ("POST", "/api/compile") => {
            let body_str = String::from_utf8_lossy(&req.body);
            match parse_json(&body_str) {
                Ok(val) => {
                    let source = val
                        .get("source")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_string();
                    let style = match val.get("style").and_then(|v| v.as_str()) {
                        Some("english") => FormatStyle::English,
                        Some("conventional") => FormatStyle::Conventional,
                        _ => FormatStyle::Preserve,
                    };
                    let opt = val
                        .get("opt")
                        .and_then(|v| v.as_bool())
                        .unwrap_or(true);
                    let ex_dir = examples_dir.map(Path::to_path_buf);
                    let (tx, rx) = mpsc::sync_channel(1);
                    std::thread::spawn(move || {
                        let res = compile_payload(
                            "playground.syla",
                            &source,
                            ex_dir.as_deref(),
                            style,
                            opt,
                        );
                        let _ = tx.send(res);
                    });
                    match rx.recv_timeout(COMPILE_TIMEOUT) {
                        Ok(res) => {
                            let json = JsonValue::Object(res.into_json_map()).to_string();
                            write_http_response(
                                &mut stream,
                                200,
                                "application/json; charset=utf-8",
                                json.as_bytes(),
                                allowed_cors,
                            )
                        }
                        Err(_) => write_http_response(
                            &mut stream,
                            504,
                            "application/json; charset=utf-8",
                            br#"{"ok":false,"error":"Compilation timed out"}"#,
                            allowed_cors,
                        ),
                    }
                }
                Err(e) => {
                    let mut obj = BTreeMap::new();
                    obj.insert("ok".into(), JsonValue::Bool(false));
                    obj.insert("error".into(), JsonValue::String(e));
                    let json = JsonValue::Object(obj).to_string();
                    write_http_response(
                        &mut stream,
                        400,
                        "application/json; charset=utf-8",
                        json.as_bytes(),
                        allowed_cors,
                    )
                }
            }
        }
        _ => write_http_response(
            &mut stream,
            404,
            "text/plain; charset=utf-8",
            b"Not Found",
            allowed_cors,
        ),
    }
}

struct HttpRequest {
    method: String,
    target: String,
    origin: Option<String>,
    body: Vec<u8>,
}

enum ReadRequestResult {
    Ok(HttpRequest),
    Empty,
    HeaderTooLarge,
    PayloadTooLarge,
}

fn read_http_request(stream: &mut TcpStream) -> std::io::Result<ReadRequestResult> {
    let mut buf = Vec::new();
    let mut tmp = [0u8; 4096];
    let header_end;
    loop {
        let n = stream.read(&mut tmp)?;
        if n == 0 {
            if buf.is_empty() {
                return Ok(ReadRequestResult::Empty);
            }
            header_end = buf.len();
            break;
        }
        buf.extend_from_slice(&tmp[..n]);
        if let Some(pos) = find_double_crlf(&buf) {
            header_end = pos;
            break;
        }
        if buf.len() > MAX_HEADER_BYTES {
            return Ok(ReadRequestResult::HeaderTooLarge);
        }
    }

    if header_end > MAX_HEADER_BYTES {
        return Ok(ReadRequestResult::HeaderTooLarge);
    }

    let head_str = String::from_utf8_lossy(&buf[..header_end]);
    let mut lines = head_str.split("\r\n");
    let Some(req_line) = lines.next() else {
        return Ok(ReadRequestResult::Empty);
    };
    let mut parts = req_line.split_whitespace();
    let method = parts.next().unwrap_or("").to_string();
    let target = parts.next().unwrap_or("/").to_string();

    let mut content_len = 0usize;
    let mut origin: Option<String> = None;
    for line in lines {
        if let Some((k, v)) = line.split_once(':') {
            if k.trim().eq_ignore_ascii_case("content-length") {
                content_len = v.trim().parse::<usize>().unwrap_or(usize::MAX);
            } else if k.trim().eq_ignore_ascii_case("origin") {
                origin = Some(v.trim().to_string());
            }
        }
    }

    if content_len > MAX_BODY_BYTES {
        return Ok(ReadRequestResult::PayloadTooLarge);
    }

    let body_start = (header_end + 4).min(buf.len());
    let mut body = buf[body_start..].to_vec();
    if body.len() > MAX_BODY_BYTES {
        return Ok(ReadRequestResult::PayloadTooLarge);
    }
    while body.len() < content_len {
        let n = stream.read(&mut tmp)?;
        if n == 0 {
            break;
        }
        if body.len() + n > MAX_BODY_BYTES {
            return Ok(ReadRequestResult::PayloadTooLarge);
        }
        body.extend_from_slice(&tmp[..n]);
    }
    body.truncate(content_len);
    Ok(ReadRequestResult::Ok(HttpRequest {
        method,
        target,
        origin,
        body,
    }))
}

fn find_double_crlf(data: &[u8]) -> Option<usize> {
    data.windows(4).position(|w| w == b"\r\n\r\n")
}

fn write_http_response(
    stream: &mut TcpStream,
    status: u16,
    content_type: &str,
    body: &[u8],
    allowed_origin: Option<&str>,
) -> std::io::Result<()> {
    let reason = match status {
        200 => "OK",
        204 => "No Content",
        400 => "Bad Request",
        404 => "Not Found",
        413 => "Payload Too Large",
        431 => "Request Header Fields Too Large",
        503 => "Service Unavailable",
        504 => "Gateway Timeout",
        _ => "Error",
    };
    let cors_headers = if let Some(orig) = allowed_origin {
        format!(
            "Access-Control-Allow-Origin: {}\r\nVary: Origin\r\nAccess-Control-Allow-Methods: GET, POST, OPTIONS\r\nAccess-Control-Allow-Headers: Content-Type\r\n",
            orig
        )
    } else {
        "Vary: Origin\r\n".to_string()
    };
    let header = format!(
        "HTTP/1.1 {} {}\r\nContent-Type: {}\r\nContent-Length: {}\r\n{}Connection: close\r\n\r\n",
        status,
        reason,
        content_type,
        body.len(),
        cors_headers
    );
    stream.write_all(header.as_bytes())?;
    stream.write_all(body)?;
    stream.flush()
}

pub fn base64_encode(input: &[u8]) -> String {
    const TABLE: &[u8; 64] =
        b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_matches_rfc4648_vectors() {
        assert_eq!(base64_encode(b""), "");
        assert_eq!(base64_encode(b"M"), "TQ==");
        assert_eq!(base64_encode(b"Ma"), "TWE=");
        assert_eq!(base64_encode(b"Man"), "TWFu");
        assert_eq!(base64_encode(b"\x00asm\x01\x00\x00\x00"), "AGFzbQEAAAA=");
    }

    #[test]
    fn host_and_origin_loopback_guards() {
        assert!(is_loopback_host("127.0.0.1"));
        assert!(is_loopback_host("localhost"));
        assert!(is_loopback_host("::1"));
        assert!(is_loopback_host("[::1]"));
        assert!(!is_loopback_host("0.0.0.0"));
        assert!(!is_loopback_host("192.168.1.5"));

        assert!(is_loopback_origin("http://127.0.0.1:7878"));
        assert!(is_loopback_origin("http://localhost:3000"));
        assert!(!is_loopback_origin("https://evil.example.com"));
        assert!(!is_loopback_origin("null"));
    }
}
