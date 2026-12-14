//! Full compiler-backed LSP document analysis: diagnostics, hover, and go-to-definition.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use syla_ast::*;
use syla_diagnostics::{Diagnostic, DiagnosticBag, FileId, Severity, SourceMap, Span};
use syla_lexer::{Token, TokenKind, tokenize};
use syla_parser::parse;
use syla_safety::verify;
use syla_sema::{CheckedProgram, FnSig, analyze};
use syla_types::{Capability, ChoiceDef, RecordDef, Type};

use crate::json::JsonValue;
use crate::position::{LineIndex, LspPosition, LspRange, normalize_path_key, path_to_uri, uri_to_path};

/// An open document tracked in memory by the LSP server.
#[derive(Debug, Clone)]
pub struct OpenDocument {
    pub uri: String,
    pub version: Option<i64>,
    pub text: String,
}

/// Complete analysis snapshot for a single open document.
pub struct DocumentAnalysis {
    pub uri: String,
    pub primary_fid: FileId,
    pub text: String,
    pub line_index: LineIndex,
    pub primary_tokens: Vec<Token>,
    pub primary_ast: Program,
    pub checked: Option<CheckedProgram>,
    pub diagnostics: Vec<Diagnostic>,
    pub lsp_diagnostics: Vec<JsonValue>,
    pub module_units: Vec<ModuleUnit>,
    pub file_uris: HashMap<FileId, String>,
    pub file_texts: HashMap<FileId, String>,
    pub file_line_indices: HashMap<FileId, LineIndex>,
    pub manifest_dir: Option<PathBuf>,
    pub manifest_caps: Option<ManifestCaps>,
    pub search_dirs: Vec<PathBuf>,
    pub index: SymbolIndex,
}

#[derive(Debug, Clone)]
pub struct ModuleUnit {
    pub fid: FileId,
    pub uri: String,
    pub module_name: Option<String>,
    pub aliases: Vec<String>,
    pub tokens: Vec<Token>,
    pub program: Program,
}

#[derive(Debug, Clone, Default)]
pub struct ManifestCaps {
    pub allow: Option<HashSet<Capability>>,
    pub deny: HashSet<Capability>,
}

#[derive(Debug, Clone)]
pub struct LocationInfo {
    pub uri: String,
    pub range: LspRange,
}

#[derive(Debug, Clone)]
pub struct HoverInfo {
    pub markdown: String,
    pub range: LspRange,
}

/// Analyzes an open SYLA document using the real deterministic compiler pipeline.
pub fn analyze_document(
    uri: &str,
    text: &str,
    open_docs: &HashMap<String, OpenDocument>,
    workspace_roots: &[PathBuf],
) -> DocumentAnalysis {
    let mut sm = SourceMap::new();
    let mut bag = DiagnosticBag::new();

    let primary_path = uri_to_path(uri);
    let display_name = primary_path
        .as_ref()
        .map(|p| p.display().to_string())
        .unwrap_or_else(|| uri.to_string());
    let primary_fid = sm.add_file(display_name.clone(), text);
    if syla_diagnostics::is_legacy_source_path(Path::new(&display_name)) {
        bag.push(
            Diagnostic::warning(
                "W0001",
                "Deprecated `.syl` source file extension",
                format!(
                    "File `{}` uses legacy extension `.syl`; `.syla` is canonical.",
                    display_name
                ),
                Span::new(primary_fid, 0, 0),
            )
            .with_help("Rename the file extension from `.syl` to `.syla`."),
        );
    }

    let mut file_uris = HashMap::new();
    let mut file_texts = HashMap::new();
    let mut file_line_indices = HashMap::new();
    let primary_line_index = LineIndex::new(text);
    file_uris.insert(primary_fid, uri.to_string());
    file_texts.insert(primary_fid, text.to_string());
    file_line_indices.insert(primary_fid, primary_line_index.clone());

    let (primary_tokens, lex_diags, primary_comments) =
        syla_lexer::tokenize_with_comments(primary_fid, text);
    bag.extend(lex_diags);
    let parsed = syla_parser::parse_with_comments(&primary_tokens, primary_comments);
    bag.extend(parsed.diagnostics);
    let primary_ast = parsed.program;

    // Discover syla.toml if present in an ancestor directory
    let search_anchor = primary_path
        .as_deref()
        .and_then(|p| p.parent())
        .or_else(|| workspace_roots.first().map(|p| p.as_path()));
    let manifest_info = search_anchor.and_then(discover_manifest);
    let manifest_dir = manifest_info.as_ref().map(|m| m.root_dir.clone());
    let manifest_caps = manifest_info.as_ref().map(|m| m.caps.clone());
    let manifest_edition = manifest_info.as_ref().and_then(|m| m.edition.clone());
    let extra_paths = manifest_info
        .as_ref()
        .map(|m| m.module_paths.clone())
        .unwrap_or_default();

    // Resolve local module imports recursively
    let mut module_units = Vec::new();
    let mut merged_program = primary_ast.clone();
    let mut import_anchors: HashMap<FileId, Span> = HashMap::new();
    let mut search_dirs = Vec::new();
    let root_mod_name = primary_ast
        .module_name
        .clone()
        .or_else(|| {
            primary_path
                .as_deref()
                .and_then(|p| p.file_stem())
                .and_then(|s| s.to_str())
                .map(|s| s.to_string())
        })
        .unwrap_or_else(|| "main".to_string());
    merged_program
        .file_modules
        .insert(primary_fid.0, root_mod_name.clone());
    if let Some(base_dir) = primary_path
        .as_deref()
        .and_then(|p| p.parent())
        .or_else(|| workspace_roots.first().map(|p| p.as_path()))
    {
        let mut load_state = LspModuleLoadState::default();
        if let Some(ref p) = primary_path {
            let key = normalize_path_key(p);
            load_state
                .loaded
                .insert(key.clone(), (primary_fid.0, root_mod_name));
            load_state.active_stack.push(key);
        }
        search_dirs.push(base_dir.to_path_buf());
        for ep in &extra_paths {
            if !search_dirs.contains(ep) {
                search_dirs.push(ep.clone());
            }
        }
        for wr in workspace_roots {
            if !search_dirs.contains(wr) {
                search_dirs.push(wr.clone());
            }
        }
        resolve_modules_recursive(
            &mut merged_program,
            base_dir,
            &search_dirs,
            open_docs,
            &mut sm,
            &mut bag,
            &mut load_state,
            &mut module_units,
            &mut file_uris,
            &mut file_texts,
            &mut file_line_indices,
            None,
            &mut import_anchors,
        );
    } else {
        for wr in workspace_roots {
            if !search_dirs.contains(wr) {
                search_dirs.push(wr.clone());
            }
        }
    }

    if let Some(ref ed) = manifest_edition {
        check_manifest_edition(&primary_ast, ed, &mut bag);
    }

    // Run semantic & ownership analysis when lex/parse succeeded
    let mut checked_opt = None;
    if !bag.has_errors() {
        let checked = analyze(&merged_program);
        bag.extend(checked.diagnostics.clone());
        let safety = verify(&checked);
        bag.extend(safety.diagnostics);

        // Enforce syla.toml [capabilities] allow/deny policies if a manifest exists
        if let Some(ref mcaps) = manifest_caps {
            check_manifest_capabilities(&checked.program, mcaps, &mut bag);
        }

        checked_opt = Some(checked);
    }

    // Build LSP diagnostics for the primary document
    let lsp_diagnostics = build_lsp_diagnostics(
        primary_fid,
        &bag,
        &primary_ast,
        &import_anchors,
        &file_uris,
        &file_texts,
        &file_line_indices,
    );

    let index = SymbolIndex::build(
        uri,
        primary_fid,
        &primary_tokens,
        &primary_ast,
        &module_units,
        checked_opt.as_ref(),
    );

    DocumentAnalysis {
        uri: uri.to_string(),
        primary_fid,
        text: text.to_string(),
        line_index: primary_line_index,
        primary_tokens,
        primary_ast,
        checked: checked_opt,
        diagnostics: bag.items().to_vec(),
        lsp_diagnostics,
        module_units,
        file_uris,
        file_texts,
        file_line_indices,
        manifest_dir,
        manifest_caps,
        search_dirs,
        index,
    }
}

fn check_manifest_edition(program: &Program, manifest_edition: &str, bag: &mut DiagnosticBag) {
    for stmt in &program.statements {
        if let StmtKind::EditionDecl(ed) = &stmt.kind
            && ed != manifest_edition
        {
            bag.push(
                Diagnostic::error(
                    "E0160",
                    "Edition mismatch",
                    format!(
                        "Source declares `Edition {}`, which mismatches `edition = {:?}` in `syla.toml`.",
                        ed, manifest_edition
                    ),
                    stmt.span,
                )
                .with_help(format!(
                    "Change the source declaration to `Edition {}.` or update `syla.toml`.",
                    manifest_edition
                )),
            );
        }
    }
}

fn check_manifest_cap_allowed(
    cap: Capability,
    mcaps: &ManifestCaps,
    explicit: bool,
    span: Span,
    bag: &mut DiagnosticBag,
) {
    if mcaps.deny.contains(&cap) {
        bag.push(
            Diagnostic::error(
                "E0403",
                "Capability denied by project manifest",
                format!(
                    "Capability `{}` is explicitly denied by `[capabilities].deny` in `syla.toml`.",
                    cap.canonical_name()
                ),
                span,
            )
            .with_help("Remove this capability requirement or update `[capabilities]` in `syla.toml`."),
        );
    } else if let Some(ref allow) = mcaps.allow
        && (explicit || cap != Capability::Console)
        && !allow.contains(&cap)
    {
        bag.push(
            Diagnostic::error(
                "E0401",
                "Capability not permitted by project manifest",
                format!(
                    "Capability `{}` is not listed in `[capabilities].allow` in `syla.toml`.",
                    cap.canonical_name()
                ),
                span,
            )
            .with_help("Add this capability to `allow` in `syla.toml`."),
        );
    }
}

fn check_manifest_capabilities(
    program: &Program,
    mcaps: &ManifestCaps,
    bag: &mut DiagnosticBag,
) {
    for stmt in &program.statements {
        check_stmt_manifest_caps(stmt, mcaps, bag);
    }
}

fn check_stmt_manifest_caps(stmt: &Stmt, mcaps: &ManifestCaps, bag: &mut DiagnosticBag) {
    match &stmt.kind {
        StmtKind::RequireCapability { capabilities } => {
            for cap_name in capabilities {
                if let Some(cap) = Capability::from_name(cap_name) {
                    check_manifest_cap_allowed(cap, mcaps, true, stmt.span, bag);
                }
            }
        }
        StmtKind::ExternFn { .. } => {
            check_manifest_cap_allowed(Capability::Ffi, mcaps, true, stmt.span, bag);
        }
        StmtKind::Yield(expr) => {
            if mcaps.deny.contains(&Capability::Console) {
                check_manifest_cap_allowed(Capability::Console, mcaps, true, stmt.span, bag);
            }
            check_expr_manifest_caps(expr, mcaps, bag);
        }
        StmtKind::ConstDecl { value, .. }
        | StmtKind::VarDecl { value, .. }
        | StmtKind::LetPattern { value, .. }
        | StmtKind::Assign { value, .. }
        | StmtKind::Expr(value)
        | StmtKind::Return(Some(value))
        | StmtKind::Assert { cond: value, .. } => check_expr_manifest_caps(value, mcaps, bag),
        StmtKind::FnDecl(f) => {
            for s in &f.body {
                check_stmt_manifest_caps(s, mcaps, bag);
            }
        }
        StmtKind::ImplBlock { methods, .. } => {
            for m in methods {
                for s in &m.body {
                    check_stmt_manifest_caps(s, mcaps, bag);
                }
            }
        }
        StmtKind::If {
            cond,
            then_branch,
            else_branch,
        } => {
            check_expr_manifest_caps(cond, mcaps, bag);
            for s in then_branch {
                check_stmt_manifest_caps(s, mcaps, bag);
            }
            if let Some(eb) = else_branch {
                for s in eb {
                    check_stmt_manifest_caps(s, mcaps, bag);
                }
            }
        }
        StmtKind::While { cond, body } => {
            check_expr_manifest_caps(cond, mcaps, bag);
            for s in body {
                check_stmt_manifest_caps(s, mcaps, bag);
            }
        }
        StmtKind::Repeat { count, body } => {
            check_expr_manifest_caps(count, mcaps, bag);
            for s in body {
                check_stmt_manifest_caps(s, mcaps, bag);
            }
        }
        StmtKind::ForEach { iterable, body, .. }
        | StmtKind::ForEachPattern { iterable, body, .. } => {
            check_expr_manifest_caps(iterable, mcaps, bag);
            for s in body {
                check_stmt_manifest_caps(s, mcaps, bag);
            }
        }
        StmtKind::ForRange {
            start, end, body, ..
        } => {
            check_expr_manifest_caps(start, mcaps, bag);
            check_expr_manifest_caps(end, mcaps, bag);
            for s in body {
                check_stmt_manifest_caps(s, mcaps, bag);
            }
        }
        StmtKind::TestBlock { body, .. } => {
            for s in body {
                check_stmt_manifest_caps(s, mcaps, bag);
            }
        }
        _ => {}
    }
}

fn check_expr_manifest_caps(expr: &Expr, mcaps: &ManifestCaps, bag: &mut DiagnosticBag) {
    match &expr.kind {
        ExprKind::Spawn(stmts) => {
            check_manifest_cap_allowed(Capability::Concurrency, mcaps, true, expr.span, bag);
            for s in stmts {
                check_stmt_manifest_caps(s, mcaps, bag);
            }
        }
        ExprKind::Call { callee, args } => {
            let is_conc = match &callee.kind {
                ExprKind::Ident(n) => n == "channel",
                ExprKind::Path(p) => matches!(
                    p.join("::").as_str(),
                    "Channel::new"
                        | "Channel::bounded"
                        | "TaskScope::run"
                        | "TaskScope::run_limited"
                        | "CancellationToken::new"
                        | "Concurrency::active_tasks"
                        | "Concurrency::max_tasks"
                        | "Concurrency::max_channel_capacity"
                ),
                _ => false,
            };
            if is_conc {
                check_manifest_cap_allowed(Capability::Concurrency, mcaps, true, expr.span, bag);
            }
            check_expr_manifest_caps(callee, mcaps, bag);
            for a in args {
                check_expr_manifest_caps(a, mcaps, bag);
            }
        }
        ExprKind::Binary { left, right, .. } | ExprKind::Range { start: left, end: right, .. } => {
            check_expr_manifest_caps(left, mcaps, bag);
            check_expr_manifest_caps(right, mcaps, bag);
        }
        ExprKind::Unary { expr: e, .. }
        | ExprKind::Borrow { expr: e, .. }
        | ExprKind::Move(e)
        | ExprKind::Clone(e)
        | ExprKind::Try(e)
        | ExprKind::Await(e)
        | ExprKind::Cast { expr: e, .. }
        | ExprKind::Lambda { body: e, .. }
        | ExprKind::FieldAccess { object: e, .. } => check_expr_manifest_caps(e, mcaps, bag),
        ExprKind::IfExpr {
            cond,
            then_expr,
            else_expr,
        } => {
            check_expr_manifest_caps(cond, mcaps, bag);
            check_expr_manifest_caps(then_expr, mcaps, bag);
            check_expr_manifest_caps(else_expr, mcaps, bag);
        }
        ExprKind::MethodCall { receiver, args, .. } => {
            check_expr_manifest_caps(receiver, mcaps, bag);
            for a in args {
                check_expr_manifest_caps(a, mcaps, bag);
            }
        }
        ExprKind::Index { object, index } => {
            check_expr_manifest_caps(object, mcaps, bag);
            check_expr_manifest_caps(index, mcaps, bag);
        }
        ExprKind::List(xs) | ExprKind::Tuple(xs) => {
            for x in xs {
                check_expr_manifest_caps(x, mcaps, bag);
            }
        }
        ExprKind::Map(ps) => {
            for (k, v) in ps {
                check_expr_manifest_caps(k, mcaps, bag);
                check_expr_manifest_caps(v, mcaps, bag);
            }
        }
        ExprKind::RecordLit { fields, .. } => {
            for (_, v) in fields {
                check_expr_manifest_caps(v, mcaps, bag);
            }
        }
        ExprKind::Match { scrutinee, arms } => {
            check_expr_manifest_caps(scrutinee, mcaps, bag);
            for a in arms {
                if let Some(g) = &a.guard {
                    check_expr_manifest_caps(g, mcaps, bag);
                }
                check_expr_manifest_caps(&a.body, mcaps, bag);
            }
        }
        ExprKind::Block { stmts, tail } => {
            for s in stmts {
                check_stmt_manifest_caps(s, mcaps, bag);
            }
            if let Some(t) = tail {
                check_expr_manifest_caps(t, mcaps, bag);
            }
        }
        _ => {}
    }
}

struct DiscoveredManifest {
    root_dir: PathBuf,
    edition: Option<String>,
    module_paths: Vec<PathBuf>,
    caps: ManifestCaps,
}

fn discover_manifest(start_dir: &Path) -> Option<DiscoveredManifest> {
    let mut dir = Some(start_dir);
    while let Some(d) = dir {
        let candidate = d.join("syla.toml");
        if candidate.is_file()
            && let Ok(content) = std::fs::read_to_string(&candidate) {
                return Some(parse_manifest_hints(d, &content));
            }
        dir = d.parent();
    }
    None
}

fn parse_manifest_hints(root: &Path, content: &str) -> DiscoveredManifest {
    let mut edition: Option<String> = None;
    let mut module_paths = vec![root.join("src")];
    let mut allow: Option<HashSet<Capability>> = None;
    let mut deny: HashSet<Capability> = HashSet::new();

    let mut section = String::new();
    let lines: Vec<&str> = content.lines().collect();
    let mut idx = 0usize;
    while idx < lines.len() {
        let line = strip_toml_comment(lines[idx]).trim();
        idx += 1;
        if line.is_empty() {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            section = line[1..line.len() - 1].trim().to_ascii_lowercase();
            continue;
        }
        let Some((key_raw, val_raw)) = line.split_once('=') else {
            continue;
        };
        let key = key_raw.trim().to_ascii_lowercase();
        let mut val = val_raw.trim().to_string();
        if val.starts_with('[') && !val.contains(']') {
            while idx < lines.len() {
                let cont = strip_toml_comment(lines[idx]).trim();
                idx += 1;
                if !cont.is_empty() {
                    val.push(' ');
                    val.push_str(cont);
                }
                if cont.contains(']') {
                    break;
                }
            }
        }

        match (section.as_str(), key.as_str()) {
            ("package", "edition") => {
                let ed = val.trim().trim_matches('"').trim_matches('\'').trim().to_string();
                if !ed.is_empty() {
                    edition = Some(ed);
                }
            }
            ("paths", "module_paths" | "paths" | "search_paths")
            | ("", "module_paths")
            | ("package", "module_paths") => {
                for item in parse_toml_string_list(&val) {
                    let p = root.join(item);
                    if !module_paths.contains(&p) {
                        module_paths.push(p);
                    }
                }
            }
            ("capabilities", "allow") => {
                let mut set = allow.unwrap_or_default();
                for item in parse_toml_string_list(&val) {
                    if let Some(c) = Capability::from_name(&item) {
                        set.insert(c);
                    }
                }
                allow = Some(set);
            }
            ("capabilities", "deny") => {
                for item in parse_toml_string_list(&val) {
                    if let Some(c) = Capability::from_name(&item) {
                        deny.insert(c);
                    }
                }
            }
            _ => {}
        }
    }

    DiscoveredManifest {
        root_dir: root.to_path_buf(),
        edition,
        module_paths,
        caps: ManifestCaps { allow, deny },
    }
}

fn strip_toml_comment(line: &str) -> &str {
    let mut in_sq = false;
    let mut in_dq = false;
    let mut prev_esc = false;
    for (i, ch) in line.char_indices() {
        if in_dq {
            if prev_esc {
                prev_esc = false;
            } else if ch == '\\' {
                prev_esc = true;
            } else if ch == '"' {
                in_dq = false;
            }
        } else if in_sq {
            if ch == '\'' {
                in_sq = false;
            }
        } else if ch == '"' {
            in_dq = true;
        } else if ch == '\'' {
            in_sq = true;
        } else if ch == '#' {
            return &line[..i];
        }
    }
    line
}

fn parse_toml_string_list(raw: &str) -> Vec<String> {
    let trimmed = raw.trim();
    let inner = trimmed
        .strip_prefix('[')
        .and_then(|s| s.strip_suffix(']'))
        .unwrap_or(trimmed);
    inner
        .split(',')
        .map(|part| part.trim().trim_matches('"').trim_matches('\'').to_string())
        .filter(|s| !s.is_empty())
        .collect()
}

#[allow(clippy::too_many_arguments)]
#[derive(Default)]
struct LspModuleLoadState {
    loaded: HashMap<PathBuf, (u32, String)>,
    active_stack: Vec<PathBuf>,
}

fn push_lsp_import_edges(
    imports: &mut Vec<ModuleImportEdge>,
    importer_file_id: u32,
    path: &[String],
    alias: &Option<String>,
    target_file_id: u32,
    target_module_name: &str,
) {
    let default_qual = path
        .last()
        .map(|s| syla_diagnostics::trim_source_extension(s).to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| target_module_name.to_string());
    let primary_qual = alias.clone().unwrap_or_else(|| default_qual.clone());
    imports.push(ModuleImportEdge {
        importer_file_id,
        qualifier: primary_qual.clone(),
        target_file_id,
        target_module_name: target_module_name.to_string(),
    });
    if alias.is_none() && target_module_name != primary_qual {
        imports.push(ModuleImportEdge {
            importer_file_id,
            qualifier: target_module_name.to_string(),
            target_file_id,
            target_module_name: target_module_name.to_string(),
        });
    }
}

fn format_lsp_cycle_chain(stack: &[PathBuf], repeating: &Path) -> String {
    let start_idx = stack.iter().position(|p| p == repeating).unwrap_or(0);
    let mut parts: Vec<String> = stack[start_idx..]
        .iter()
        .map(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("module")
                .to_string()
        })
        .collect();
    parts.push(
        repeating
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("module")
            .to_string(),
    );
    parts.join(" -> ")
}

#[allow(clippy::too_many_arguments)]
fn resolve_modules_recursive(
    program: &mut Program,
    base_dir: &Path,
    search_dirs: &[PathBuf],
    open_docs: &HashMap<String, OpenDocument>,
    sm: &mut SourceMap,
    bag: &mut DiagnosticBag,
    state: &mut LspModuleLoadState,
    module_units: &mut Vec<ModuleUnit>,
    file_uris: &mut HashMap<FileId, String>,
    file_texts: &mut HashMap<FileId, String>,
    file_line_indices: &mut HashMap<FileId, LineIndex>,
    root_anchor: Option<Span>,
    import_anchors: &mut HashMap<FileId, Span>,
) {
    let mut merged = Vec::new();
    let mut imported_file_modules = std::collections::BTreeMap::new();
    let mut imported_edges = Vec::new();
    let existing = std::mem::take(&mut program.statements);
    for stmt in existing {
        if let StmtKind::UseModule { ref path, ref alias } = stmt.kind
            && !path.is_empty() && path[0] != "std" && !is_builtin_std_module(&path[0]) {
                let rel_path = build_module_rel_path(path);
                if syla_diagnostics::rel_path_has_escape(&rel_path) {
                    bag.push(
                        Diagnostic::error(
                            "E0122",
                            "Module path escapes the permitted root",
                            format!(
                                "Module `{}` contains disallowed traversal or rooted path segments.",
                                path.join("::")
                            ),
                            stmt.span,
                        )
                        .with_help("Use relative module paths confined inside the project directory or `[paths].module_paths`."),
                    );
                    merged.push(stmt);
                    continue;
                }
                match find_module_file(path, base_dir, search_dirs) {
                    Err(ambig_msg) => {
                        bag.push(
                            Diagnostic::error(
                                "E0120",
                                "Ambiguous module file extension",
                                ambig_msg,
                                stmt.span,
                            )
                            .with_help("Keep only the canonical `.syla` module file and remove or rename legacy `.syl`."),
                        );
                        merged.push(stmt);
                        continue;
                    }
                    Ok(Some((found_path, is_legacy))) => {
                        if is_legacy {
                            bag.push(
                                Diagnostic::warning(
                                    "W0001",
                                    "Deprecated `.syl` module file extension",
                                    format!(
                                        "Module `{}` resolved to legacy `.syl` file `{}`; `.syla` is canonical.",
                                        path.join("::"),
                                        found_path.display()
                                    ),
                                    stmt.span,
                                )
                                .with_help("Rename the module file extension from `.syl` to `.syla`."),
                            );
                        }
                        if !lsp_module_path_is_permitted(&found_path, base_dir, search_dirs) {
                            bag.push(
                                Diagnostic::error(
                                    "E0122",
                                    "Module path escapes the permitted root",
                                    format!(
                                        "Module `{}` resolves to `{}`, which is outside the permitted workspace and module paths.",
                                        path.join("::"),
                                        found_path.display()
                                    ),
                                    stmt.span,
                                )
                                .with_help("Move the module inside the project root or add its directory to `[paths].module_paths` in `syla.toml`."),
                            );
                            merged.push(stmt);
                            continue;
                        }
                        let canon = normalize_path_key(&found_path);
                        let mod_uri = path_to_uri(&canon);
                        if state.active_stack.contains(&canon) {
                            let chain = format_lsp_cycle_chain(&state.active_stack, &canon);
                            bag.push(
                                Diagnostic::error(
                                    "E0123",
                                    "Circular module dependency",
                                    format!("Circular module import detected: {}.", chain),
                                    stmt.span,
                                )
                                .with_help("Break the module cycle by extracting shared types or functions into a third module."),
                            );
                        } else if let Some(&(target_fid, ref target_mod_name)) = state.loaded.get(&canon) {
                            push_lsp_import_edges(
                                &mut imported_edges,
                                stmt.span.file_id.0,
                                path,
                                alias,
                                target_fid,
                                target_mod_name,
                            );
                        } else {
                            let content_res = find_open_doc_text(&canon, open_docs)
                                .map(Ok)
                                .unwrap_or_else(|| {
                                    std::fs::read(&canon).and_then(|bytes| {
                                        String::from_utf8(bytes).map_err(|e| {
                                            std::io::Error::new(
                                                std::io::ErrorKind::InvalidData,
                                                format!("Invalid UTF-8 in module: {}", e),
                                            )
                                        })
                                    })
                                });
                            match content_res {
                                Ok(mod_src) => {
                                    let fid = sm.add_file(canon.display().to_string(), &mod_src);
                                    let effective_anchor = root_anchor.unwrap_or(stmt.span);
                                    import_anchors.insert(fid, effective_anchor);
                                    file_uris.insert(fid, mod_uri.clone());
                                    file_texts.insert(fid, mod_src.clone());
                                    file_line_indices.insert(fid, LineIndex::new(&mod_src));

                                    let (toks, ldiags) = tokenize(fid, &mod_src);
                                    bag.extend(ldiags);
                                    let mut parsed = parse(&toks);
                                    bag.extend(parsed.diagnostics);
                                    let mod_ast_copy = parsed.program.clone();
                                    let mod_name = mod_ast_copy.module_name.clone().unwrap_or_else(|| {
                                        canon
                                            .file_stem()
                                            .and_then(|s| s.to_str())
                                            .unwrap_or("module")
                                            .to_string()
                                    });
                                    imported_file_modules.insert(fid.0, mod_name.clone());
                                    state.loaded.insert(canon.clone(), (fid.0, mod_name.clone()));
                                    state.active_stack.push(canon.clone());

                                    let sub_dir = canon.parent().unwrap_or(base_dir);
                                    resolve_modules_recursive(
                                        &mut parsed.program,
                                        sub_dir,
                                        search_dirs,
                                        open_docs,
                                        sm,
                                        bag,
                                        state,
                                        module_units,
                                        file_uris,
                                        file_texts,
                                        file_line_indices,
                                        Some(effective_anchor),
                                        import_anchors,
                                    );
                                    state.active_stack.pop();
                                    imported_file_modules.extend(parsed.program.file_modules);
                                    imported_edges.extend(parsed.program.module_imports);
                                    push_lsp_import_edges(
                                        &mut imported_edges,
                                        stmt.span.file_id.0,
                                        path,
                                        alias,
                                        fid.0,
                                        &mod_name,
                                    );
                                    merged.extend(parsed.program.statements);

                                    let mut aliases = Vec::new();
                                    if let Some(a) = alias {
                                        aliases.push(a.clone());
                                    }
                                    if let Some(ref mname) = mod_ast_copy.module_name {
                                        aliases.push(mname.clone());
                                    }
                                    if let Some(last) = path.last() {
                                        aliases.push(syla_diagnostics::trim_source_extension(last).to_string());
                                    }
                                    module_units.push(ModuleUnit {
                                        fid,
                                        uri: mod_uri,
                                        module_name: mod_ast_copy.module_name.clone(),
                                        aliases,
                                        tokens: toks,
                                        program: mod_ast_copy,
                                    });
                                }
                                Err(e) => {
                                    bag.push(Diagnostic::error(
                                        "E0120",
                                        "Module load error",
                                        format!("Failed to load module `{}`: {}", found_path.display(), e),
                                        stmt.span,
                                    ));
                                }
                            }
                        }
                        merged.push(stmt);
                        continue;
                    }
                    Ok(None) => {
                        let expected = build_module_rel_path(path);
                        bag.push(
                            Diagnostic::error(
                                "E0121",
                                "Module not found",
                                format!(
                                    "Could not find local module `{}` (`{}`).",
                                    path.join("::"),
                                    base_dir.join(&expected).display()
                                ),
                                stmt.span,
                            )
                            .with_help("Verify the module path or use built-in modules like `std::math`, `std::text`, `std::fs`, `std::json`."),
                        );
                    }
                }
            }
        merged.push(stmt);
    }
    program.statements = merged;
    program.file_modules.extend(imported_file_modules);
    program.module_imports.extend(imported_edges);
}

fn build_module_rel_path(path: &[String]) -> PathBuf {
    syla_diagnostics::build_module_rel_path(path)
}

fn lsp_module_path_is_permitted(candidate: &Path, base_dir: &Path, search_dirs: &[PathBuf]) -> bool {
    let mut roots: Vec<&Path> = vec![base_dir];
    roots.extend(search_paths_as_slices(search_dirs));
    syla_diagnostics::module_path_is_confined(candidate, &roots)
}

fn search_paths_as_slices(search_dirs: &[PathBuf]) -> impl Iterator<Item = &Path> {
    search_dirs.iter().map(PathBuf::as_path)
}

fn find_module_file(
    path: &[String],
    base_dir: &Path,
    search_dirs: &[PathBuf],
) -> Result<Option<(PathBuf, bool)>, String> {
    if let Some(res) = syla_diagnostics::resolve_module_in_dir(base_dir, path)? {
        return Ok(Some(res));
    }
    for dir in search_dirs {
        if let Some(res) = syla_diagnostics::resolve_module_in_dir(dir, path)? {
            return Ok(Some(res));
        }
    }
    Ok(None)
}

fn find_open_doc_text(canon: &Path, open_docs: &HashMap<String, OpenDocument>) -> Option<String> {
    for doc in open_docs.values() {
        if let Some(p) = uri_to_path(&doc.uri)
            && normalize_path_key(&p) == canon {
                return Some(doc.text.clone());
            }
    }
    None
}

fn is_builtin_std_module(name: &str) -> bool {
    matches!(
        name,
        "math"
            | "text"
            | "collections"
            | "fs"
            | "json"
            | "time"
            | "sys"
            | "net"
            | "concurrency"
            | "py"
            | "path"
            | "reactive"
    )
}

fn build_lsp_diagnostics(
    primary_fid: FileId,
    bag: &DiagnosticBag,
    primary_ast: &Program,
    import_anchors: &HashMap<FileId, Span>,
    file_uris: &HashMap<FileId, String>,
    file_texts: &HashMap<FileId, String>,
    file_line_indices: &HashMap<FileId, LineIndex>,
) -> Vec<JsonValue> {
    let primary_text = file_texts.get(&primary_fid).map(String::as_str).unwrap_or("");
    let primary_idx = &file_line_indices[&primary_fid];

    let mut out = Vec::new();
    for diag in bag.items() {
        let (range, prefix_note) = if diag.span.file_id == primary_fid {
            (
                primary_idx.span_to_range(primary_text, diag.span.start, diag.span.end),
                None,
            )
        } else {
            // Imported module diagnostic: anchor onto the matching `Use module` statement (or file start)
            let anchor_span = import_anchors
                .get(&diag.span.file_id)
                .copied()
                .or_else(|| find_import_anchor(primary_ast))
                .unwrap_or(Span::new(primary_fid, 0, 0));
            let mod_uri = file_uris
                .get(&diag.span.file_id)
                .map(String::as_str)
                .unwrap_or("<module>");
            let mod_lc = file_line_indices
                .get(&diag.span.file_id)
                .zip(file_texts.get(&diag.span.file_id))
                .map(|(li, txt)| li.offset_to_position(txt, diag.span.start))
                .unwrap_or(LspPosition {
                    line: 0,
                    character: 0,
                });
            (
                primary_idx.span_to_range(primary_text, anchor_span.start, anchor_span.end),
                Some(format!(
                    "In imported module {}:{}:{}: ",
                    mod_uri,
                    mod_lc.line + 1,
                    mod_lc.character + 1
                )),
            )
        };

        let severity = match diag.severity {
            Severity::Error => 1,
            Severity::Warning => 2,
            Severity::Note => 3,
        };

        let mut full_msg = String::new();
        if let Some(prefix) = prefix_note {
            full_msg.push_str(&prefix);
        }
        if !diag.title.is_empty() && diag.message != diag.title {
            full_msg.push_str(&format!("{}: {}", diag.title, diag.message));
        } else {
            full_msg.push_str(&diag.message);
        }
        if let Some(ref help) = diag.help {
            full_msg.push_str(&format!("\nhelp: {}", help));
        }

        let mut entries = vec![
            ("range", range.to_json()),
            ("severity", JsonValue::Int(severity)),
            ("code", JsonValue::String(diag.code.clone())),
            ("source", JsonValue::String("syla".to_string())),
            ("message", JsonValue::String(full_msg)),
        ];

        if !diag.labels.is_empty() {
            let mut related = Vec::new();
            for lbl in &diag.labels {
                if let (Some(l_uri), Some(l_txt), Some(l_idx)) = (
                    file_uris.get(&lbl.span.file_id),
                    file_texts.get(&lbl.span.file_id),
                    file_line_indices.get(&lbl.span.file_id),
                ) {
                    let l_range = l_idx.span_to_range(l_txt, lbl.span.start, lbl.span.end);
                    related.push(JsonValue::object([
                        (
                            "location",
                            JsonValue::object([
                                ("uri", JsonValue::String(l_uri.clone())),
                                ("range", l_range.to_json()),
                            ]),
                        ),
                        ("message", JsonValue::String(lbl.message.clone())),
                    ]));
                }
            }
            if !related.is_empty() {
                entries.push(("relatedInformation", JsonValue::Array(related)));
            }
        }

        out.push(JsonValue::object(entries));
    }
    out
}

fn find_import_anchor(program: &Program) -> Option<Span> {
    program.statements.iter().find_map(|s| match s.kind {
        StmtKind::UseModule { .. } => Some(s.span),
        _ => None,
    })
}

// ---- Symbol Index, Hover & Go-to-Definition ----

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeclKind {
    Variable,
    Constant,
    Parameter,
    Function,
    ExternFn,
    Method(String),
    Record,
    Choice,
    ChoiceVariant(String),
    RecordField(String),
    Trait,
    TraitMethod(String),
    Module,
}

#[derive(Debug, Clone)]
pub struct DeclEntry {
    pub name: String,
    pub kind: DeclKind,
    pub uri: String,
    pub name_span: Span,
    pub ty: Option<Type>,
    pub mutable: bool,
    pub is_const: bool,
    pub visibility: Visibility,
    pub ownership: OwnershipMode,
    pub signature: Option<String>,
    pub required_caps: Vec<Capability>,
    pub aliases: Vec<String>,
}

pub struct SymbolIndex {
    pub decls: Vec<DeclEntry>,
    pub top_level_by_name: HashMap<String, usize>,
    pub types_by_name: HashMap<String, usize>,
    pub fields_by_key: HashMap<(String, String), usize>,
    pub methods_by_key: HashMap<(String, String), usize>,
    pub variants_by_key: HashMap<(String, String), usize>,
    pub trait_methods_by_key: HashMap<(String, String), usize>,
    pub trait_impls: Vec<(String, String)>,
    pub modules_by_path: HashMap<String, String>,
    pub fn_caps: HashMap<String, Vec<Capability>>,
}

impl SymbolIndex {
    pub fn build(
        primary_uri: &str,
        primary_fid: FileId,
        primary_tokens: &[Token],
        primary_ast: &Program,
        module_units: &[ModuleUnit],
        checked: Option<&CheckedProgram>,
    ) -> Self {
        let mut idx = Self {
            decls: Vec::new(),
            top_level_by_name: HashMap::new(),
            types_by_name: HashMap::new(),
            fields_by_key: HashMap::new(),
            methods_by_key: HashMap::new(),
            variants_by_key: HashMap::new(),
            trait_methods_by_key: HashMap::new(),
            trait_impls: Vec::new(),
            modules_by_path: HashMap::new(),
            fn_caps: HashMap::new(),
        };

        // Compute transitive capabilities per function across all statements
        let mut all_stmts = Vec::new();
        for mu in module_units {
            all_stmts.extend(mu.program.statements.iter().cloned());
        }
        all_stmts.extend(primary_ast.statements.iter().cloned());
        idx.fn_caps = compute_transitive_caps(&all_stmts);

        // Index imported modules first
        for mu in module_units {
            for alias in &mu.aliases {
                idx.modules_by_path.insert(alias.clone(), mu.uri.clone());
            }
            if let Some(ref mname) = mu.module_name {
                idx.modules_by_path.insert(mname.clone(), mu.uri.clone());
            }
            idx.collect_top_level(&mu.uri, mu.fid, &mu.tokens, &mu.program, checked, &mu.aliases);
        }

        // Index primary document top-level declarations (overrides or supplements)
        idx.collect_top_level(primary_uri, primary_fid, primary_tokens, primary_ast, checked, &[]);

        idx
    }

    fn push_decl(&mut self, entry: DeclEntry) -> usize {
        let id = self.decls.len();
        self.decls.push(entry);
        id
    }

    fn collect_top_level(
        &mut self,
        uri: &str,
        _fid: FileId,
        tokens: &[Token],
        program: &Program,
        checked: Option<&CheckedProgram>,
        module_aliases: &[String],
    ) {
        for stmt in &program.statements {
            match &stmt.kind {
                StmtKind::FnDecl(f) => {
                    let name_span = find_decl_name_span(tokens, f.span, &f.name, &["define", "function", "to", "fn"])
                        .unwrap_or(f.span);
                    let sig = checked.and_then(|c| c.functions.get(&f.name));
                    let fn_ty = sig.map(|s| Type::Function {
                        params: s.params.iter().map(|p| p.2.clone()).collect(),
                        ret: Box::new(s.ret.clone()),
                    });
                    let caps = self.fn_caps.get(&f.name).cloned().unwrap_or_default();
                    let sig_str = format_fn_sig_from_ast(f, sig);
                    let id = self.push_decl(DeclEntry {
                        name: f.name.clone(),
                        kind: DeclKind::Function,
                        uri: uri.to_string(),
                        name_span,
                        ty: fn_ty,
                        mutable: false,
                        is_const: false,
                        visibility: stmt.visibility,
                        ownership: OwnershipMode::Default,
                        signature: Some(sig_str),
                        required_caps: caps,
                        aliases: module_aliases.to_vec(),
                    });
                    self.top_level_by_name.insert(f.name.clone(), id);
                    for a in module_aliases {
                        self.top_level_by_name.insert(format!("{}::{}", a, f.name), id);
                    }
                }
                StmtKind::ExternFn {
                    abi,
                    name,
                    params,
                    return_type,
                    ..
                } => {
                    let name_span =
                        find_decl_name_span(tokens, stmt.span, name, &["declare", "external", "function", "extern", "fn"])
                            .unwrap_or(stmt.span);
                    let sig = checked.and_then(|c| c.extern_functions.get(name));
                    let fn_ty = sig.map(|s| Type::Function {
                        params: s.params.iter().map(|p| p.2.clone()).collect(),
                        ret: Box::new(s.ret.clone()),
                    });
                    let sig_str = sig
                        .map(format_fn_sig_from_sema)
                        .unwrap_or_else(|| format!("extern \"{}\" fn {}({})", abi, name, format_ast_params(params, return_type.as_ref())));
                    let id = self.push_decl(DeclEntry {
                        name: name.clone(),
                        kind: DeclKind::ExternFn,
                        uri: uri.to_string(),
                        name_span,
                        ty: fn_ty,
                        mutable: false,
                        is_const: false,
                        visibility: stmt.visibility,
                        ownership: OwnershipMode::Default,
                        signature: Some(sig_str),
                        required_caps: vec![Capability::Ffi],
                        aliases: module_aliases.to_vec(),
                    });
                    self.top_level_by_name.insert(name.clone(), id);
                    for a in module_aliases {
                        self.top_level_by_name.insert(format!("{}::{}", a, name), id);
                    }
                }
                StmtKind::RecordDecl {
                    name,
                    type_params,
                    fields,
                    ..
                } => {
                    let name_span = find_decl_name_span(tokens, stmt.span, name, &["define", "record", "struct"])
                        .unwrap_or(stmt.span);
                    let rec_def = checked.and_then(|c| c.records.get(name));
                    let rec_ty = Some(Type::Record {
                        name: name.clone(),
                        type_args: type_params
                            .iter()
                            .map(|tp| Type::GenericParam(tp.clone()))
                            .collect(),
                    });
                    let sig_str = format_record_sig(name, type_params, fields, rec_def);
                    let rec_id = self.push_decl(DeclEntry {
                        name: name.clone(),
                        kind: DeclKind::Record,
                        uri: uri.to_string(),
                        name_span,
                        ty: rec_ty,
                        mutable: false,
                        is_const: false,
                        visibility: stmt.visibility,
                        ownership: OwnershipMode::Default,
                        signature: Some(sig_str),
                        required_caps: vec![],
                        aliases: module_aliases.to_vec(),
                    });
                    self.types_by_name.insert(name.clone(), rec_id);
                    for a in module_aliases {
                        self.types_by_name.insert(format!("{}::{}", a, name), rec_id);
                    }

                    for f in fields {
                        let fspan = find_first_ident_span(tokens, f.span, &f.name).unwrap_or(f.span);
                        let fty = rec_def
                            .and_then(|rd| rd.fields.iter().find(|(n, _)| n == &f.name))
                            .map(|(_, t)| t.clone())
                            .or_else(|| Some(type_expr_to_type(&f.ty)));
                        let fid = self.push_decl(DeclEntry {
                            name: f.name.clone(),
                            kind: DeclKind::RecordField(name.clone()),
                            uri: uri.to_string(),
                            name_span: fspan,
                            ty: fty.clone(),
                            mutable: false,
                            is_const: false,
                            visibility: Visibility::Public,
                            ownership: OwnershipMode::Default,
                            signature: Some(format!(
                                "{}.{}: {}",
                                name,
                                f.name,
                                fty.as_ref().map(|t| t.to_string()).unwrap_or_else(|| "Any".into())
                            )),
                            required_caps: vec![],
                            aliases: vec![],
                        });
                        self.fields_by_key.insert((name.clone(), f.name.clone()), fid);
                    }
                }
                StmtKind::ChoiceDecl {
                    name,
                    type_params,
                    variants,
                    ..
                } => {
                    let name_span = find_decl_name_span(tokens, stmt.span, name, &["define", "choice", "enum"])
                        .unwrap_or(stmt.span);
                    let choice_def = checked.and_then(|c| c.choices.get(name));
                    let ch_ty = Some(Type::Choice {
                        name: name.clone(),
                        type_args: type_params
                            .iter()
                            .map(|tp| Type::GenericParam(tp.clone()))
                            .collect(),
                    });
                    let sig_str = format_choice_sig(name, type_params, variants, choice_def);
                    let ch_id = self.push_decl(DeclEntry {
                        name: name.clone(),
                        kind: DeclKind::Choice,
                        uri: uri.to_string(),
                        name_span,
                        ty: ch_ty.clone(),
                        mutable: false,
                        is_const: false,
                        visibility: stmt.visibility,
                        ownership: OwnershipMode::Default,
                        signature: Some(sig_str),
                        required_caps: vec![],
                        aliases: module_aliases.to_vec(),
                    });
                    self.types_by_name.insert(name.clone(), ch_id);
                    for a in module_aliases {
                        self.types_by_name.insert(format!("{}::{}", a, name), ch_id);
                    }

                    for v in variants {
                        let vspan = find_first_ident_span(tokens, v.span, &v.name).unwrap_or(v.span);
                        let payload_types: Vec<Type> = choice_def
                            .and_then(|cd| cd.variants.iter().find(|cv| cv.name == v.name))
                            .map(|cv| cv.payload.clone())
                            .unwrap_or_else(|| v.payload.iter().map(type_expr_to_type).collect());
                        let v_ty = if payload_types.is_empty() {
                            ch_ty.clone()
                        } else {
                            Some(Type::Function {
                                params: payload_types.clone(),
                                ret: Box::new(ch_ty.clone().unwrap_or(Type::Any)),
                            })
                        };
                        let payload_str = if payload_types.is_empty() {
                            String::new()
                        } else {
                            let ps: Vec<String> = payload_types.iter().map(|t| t.to_string()).collect();
                            format!("({})", ps.join(", "))
                        };
                        let vid = self.push_decl(DeclEntry {
                            name: v.name.clone(),
                            kind: DeclKind::ChoiceVariant(name.clone()),
                            uri: uri.to_string(),
                            name_span: vspan,
                            ty: v_ty,
                            mutable: false,
                            is_const: false,
                            visibility: stmt.visibility,
                            ownership: OwnershipMode::Default,
                            signature: Some(format!("{}::{}{}", name, v.name, payload_str)),
                            required_caps: vec![],
                            aliases: vec![],
                        });
                        self.variants_by_key.insert((name.clone(), v.name.clone()), vid);
                        for a in module_aliases {
                            self.variants_by_key
                                .insert((format!("{}::{}", a, name), v.name.clone()), vid);
                        }
                    }
                }
                StmtKind::TraitDecl {
                    name,
                    type_params,
                    methods,
                    ..
                } => {
                    let name_span = find_decl_name_span(tokens, stmt.span, name, &["define", "trait"])
                        .unwrap_or(stmt.span);
                    let tp_str = if type_params.is_empty() {
                        String::new()
                    } else {
                        format!("<{}>", type_params.join(", "))
                    };
                    let msig: Vec<String> = methods.iter().map(|m| m.name.clone()).collect();
                    let tid = self.push_decl(DeclEntry {
                        name: name.clone(),
                        kind: DeclKind::Trait,
                        uri: uri.to_string(),
                        name_span,
                        ty: None,
                        mutable: false,
                        is_const: false,
                        visibility: stmt.visibility,
                        ownership: OwnershipMode::Default,
                        signature: Some(format!("trait {}{} {{ {} }}", name, tp_str, msig.join(", "))),
                        required_caps: vec![],
                        aliases: module_aliases.to_vec(),
                    });
                    self.types_by_name.insert(name.clone(), tid);
                    for a in module_aliases {
                        self.types_by_name.insert(format!("{}::{}", a, name), tid);
                    }
                    for m in methods {
                        let mspan = find_first_ident_span(tokens, m.span, &m.name).unwrap_or(m.span);
                        let ps = format_ast_params(&m.params, m.return_type.as_ref());
                        let m_ty = Type::Function {
                            params: m
                                .params
                                .iter()
                                .map(|p| {
                                    p.ty.as_ref().map(type_expr_to_type).unwrap_or(Type::Any)
                                })
                                .collect(),
                            ret: Box::new(
                                m.return_type
                                    .as_ref()
                                    .map(type_expr_to_type)
                                    .unwrap_or(Type::Unit),
                            ),
                        };
                        let tmid = self.push_decl(DeclEntry {
                            name: m.name.clone(),
                            kind: DeclKind::TraitMethod(name.clone()),
                            uri: uri.to_string(),
                            name_span: mspan,
                            ty: Some(m_ty),
                            mutable: false,
                            is_const: false,
                            visibility: stmt.visibility,
                            ownership: OwnershipMode::Default,
                            signature: Some(format!("fn {}.{}({}", name, m.name, ps)),
                            required_caps: vec![],
                            aliases: vec![],
                        });
                        self.trait_methods_by_key
                            .insert((name.clone(), m.name.clone()), tmid);
                    }
                }
                StmtKind::ImplBlock {
                    trait_name,
                    target,
                    methods,
                    ..
                } => {
                    if let Some(tr) = trait_name {
                        let pair = (tr.clone(), target.clone());
                        if !self.trait_impls.contains(&pair) {
                            self.trait_impls.push(pair);
                        }
                    }
                    for m in methods {
                        let mspan =
                            find_decl_name_span(tokens, m.span, &m.name, &["define", "function", "to", "fn"])
                                .unwrap_or(m.span);
                        let sig_str = format_method_sig_from_ast(target, m);
                        let caps = self.fn_caps.get(&format!("{}::{}", target, m.name))
                            .or_else(|| self.fn_caps.get(&m.name))
                            .cloned()
                            .unwrap_or_default();
                        let mid = self.push_decl(DeclEntry {
                            name: m.name.clone(),
                            kind: DeclKind::Method(target.clone()),
                            uri: uri.to_string(),
                            name_span: mspan,
                            ty: Some(Type::Function {
                                params: m
                                    .params
                                    .iter()
                                    .map(|p| {
                                        if p.name == "self" && p.ty.is_none() {
                                            Type::Record {
                                                name: target.clone(),
                                                type_args: vec![],
                                            }
                                        } else {
                                            p.ty.as_ref().map(type_expr_to_type).unwrap_or(Type::Any)
                                        }
                                    })
                                    .collect(),
                                ret: Box::new(
                                    m.return_type
                                        .as_ref()
                                        .map(type_expr_to_type)
                                        .unwrap_or(Type::Unit),
                                ),
                            }),
                            mutable: false,
                            is_const: false,
                            visibility: stmt.visibility,
                            ownership: OwnershipMode::Default,
                            signature: Some(sig_str),
                            required_caps: caps,
                            aliases: vec![],
                        });
                        self.methods_by_key.insert((target.clone(), m.name.clone()), mid);
                    }
                }
                StmtKind::ConstDecl { name, ty, value } if !module_aliases.is_empty() => {
                    let name_span = find_decl_name_span_before(tokens, stmt.span.start, value.span.start, name)
                        .unwrap_or(stmt.span);
                    let resolved_ty = checked
                        .and_then(|c| c.expr_types.get(&(value.span.start, value.span.end)).cloned())
                        .or_else(|| ty.as_ref().map(type_expr_to_type));
                    let id = self.push_decl(DeclEntry {
                        name: name.clone(),
                        kind: DeclKind::Constant,
                        uri: uri.to_string(),
                        name_span,
                        ty: resolved_ty,
                        mutable: false,
                        is_const: true,
                        visibility: stmt.visibility,
                        ownership: OwnershipMode::Default,
                        signature: None,
                        required_caps: vec![],
                        aliases: module_aliases.to_vec(),
                    });
                    self.top_level_by_name.insert(name.clone(), id);
                    for a in module_aliases {
                        self.top_level_by_name.insert(format!("{}::{}", a, name), id);
                    }
                }
                StmtKind::VarDecl {
                    name,
                    mutable,
                    ty,
                    value,
                    ..
                } if !module_aliases.is_empty() => {
                    let name_span = find_decl_name_span_before(tokens, stmt.span.start, value.span.start, name)
                        .unwrap_or(stmt.span);
                    let resolved_ty = ty
                        .as_ref()
                        .map(type_expr_to_type)
                        .or_else(|| checked.and_then(|c| c.expr_types.get(&(value.span.start, value.span.end)).cloned()));
                    let id = self.push_decl(DeclEntry {
                        name: name.clone(),
                        kind: DeclKind::Variable,
                        uri: uri.to_string(),
                        name_span,
                        ty: resolved_ty,
                        mutable: *mutable,
                        is_const: false,
                        visibility: stmt.visibility,
                        ownership: OwnershipMode::Default,
                        signature: None,
                        required_caps: vec![],
                        aliases: module_aliases.to_vec(),
                    });
                    self.top_level_by_name.insert(name.clone(), id);
                    for a in module_aliases {
                        self.top_level_by_name.insert(format!("{}::{}", a, name), id);
                    }
                }
                _ => {}
            }
        }
    }
}

/// Computes hover info at a 0-based LSP position.
pub fn compute_hover(analysis: &DocumentAnalysis, pos: LspPosition) -> Option<HoverInfo> {
    let offset = analysis.line_index.position_to_offset(&analysis.text, pos);
    let mut ctx = ResolveCtx::new(analysis, offset);
    ctx.resolve_program_hover()
}

/// Computes go-to-definition location at a 0-based LSP position.
pub fn compute_definition(analysis: &DocumentAnalysis, pos: LspPosition) -> Option<LocationInfo> {
    let offset = analysis.line_index.position_to_offset(&analysis.text, pos);
    let mut ctx = ResolveCtx::new(analysis, offset);
    ctx.resolve_program_definition()
}

#[derive(Debug, Clone)]
struct LocalBinding {
    name: String,
    kind: DeclKind,
    uri: String,
    name_span: Span,
    ty: Type,
    mutable: bool,
    is_const: bool,
    ownership: OwnershipMode,
    caps: Vec<Capability>,
}

enum ResolvedTarget {
    Decl(DeclEntry),
    Local(LocalBinding),
    BuiltinFn(FnSig),
    BuiltinConst {
        name: String,
        ty: Type,
    },
    BuiltinMethod {
        receiver_ty: Type,
        sig_str: String,
        ret_ty: Type,
        mutates_receiver: bool,
    },
    CapabilityInfo {
        cap: Capability,
        span: Span,
    },
    ModuleImport {
        path: Vec<String>,
        target_uri: Option<String>,
        span: Span,
    },
    ExprOnly {
        ty: Type,
        span: Span,
        caps: Vec<Capability>,
    },
}

struct ResolveCtx<'a> {
    analysis: &'a DocumentAnalysis,
    offset: usize,
    cursor_tok: Option<&'a Token>,
    cursor_pos: usize,
    scopes: Vec<HashMap<String, LocalBinding>>,
}

impl<'a> ResolveCtx<'a> {
    fn new(analysis: &'a DocumentAnalysis, offset: usize) -> Self {
        let cursor_tok = find_token_at_offset(&analysis.primary_tokens, offset);
        let cursor_pos = cursor_tok.map(|t| t.span.start).unwrap_or(offset);
        Self {
            analysis,
            offset,
            cursor_tok,
            cursor_pos,
            scopes: vec![HashMap::new()],
        }
    }

    fn push_scope(&mut self) {
        self.scopes.push(HashMap::new());
    }

    fn pop_scope(&mut self) {
        self.scopes.pop();
    }

    fn define_local(&mut self, binding: LocalBinding) {
        if let Some(top) = self.scopes.last_mut() {
            top.insert(binding.name.clone(), binding);
        }
    }

    fn lookup_local(&self, name: &str) -> Option<&LocalBinding> {
        for scope in self.scopes.iter().rev() {
            if let Some(b) = scope.get(name) {
                return Some(b);
            }
        }
        None
    }

    fn span_to_primary_range(&self, span: Span) -> LspRange {
        self.analysis
            .line_index
            .span_to_range(&self.analysis.text, span.start, span.end)
    }

    fn span_to_location(&self, uri: &str, span: Span) -> LocationInfo {
        if let (Some(txt), Some(idx)) = (
            self.analysis.file_texts.get(&span.file_id),
            self.analysis.file_line_indices.get(&span.file_id),
        ) {
            LocationInfo {
                uri: uri.to_string(),
                range: idx.span_to_range(txt, span.start, span.end),
            }
        } else {
            LocationInfo {
                uri: uri.to_string(),
                range: LspRange {
                    start: LspPosition {
                        line: 0,
                        character: 0,
                    },
                    end: LspPosition {
                        line: 0,
                        character: 0,
                    },
                },
            }
        }
    }

    fn expr_type(&self, expr: &Expr) -> Option<Type> {
        if let Some(checked) = self.analysis.checked.as_ref()
            && let Some(t) = checked.expr_types.get(&(expr.span.start, expr.span.end)) {
                return Some(t.clone());
            }
        // Fallback deterministic inference when checked program is unavailable
        match &expr.kind {
            ExprKind::Literal(lit) => Some(match lit {
                Literal::Int(_) => Type::Integer,
                Literal::Float(_) => Type::Float,
                Literal::String(_) => Type::String,
                Literal::Char(_) => Type::Character,
                Literal::Bool(_) => Type::Boolean,
                Literal::Nothing => Type::Unit,
            }),
            ExprKind::Ident(n) => self
                .lookup_local(n)
                .map(|b| b.ty.clone())
                .or_else(|| {
                    self.analysis
                        .index
                        .top_level_by_name
                        .get(n)
                        .and_then(|&id| self.analysis.index.decls[id].ty.clone())
                }),
            ExprKind::Borrow { expr: inner, mutable } => {
                self.expr_type(inner).map(|t| Type::Reference {
                    mutable: *mutable,
                    inner: Box::new(t),
                })
            }
            ExprKind::Move(inner) | ExprKind::Clone(inner) => self.expr_type(inner),
            _ => None,
        }
    }

    fn resolve_program_hover(&mut self) -> Option<HoverInfo> {
        let target = self.resolve_stmt_list(&self.analysis.primary_ast.statements.clone())?;
        self.format_hover(target)
    }

    fn resolve_program_definition(&mut self) -> Option<LocationInfo> {
        let target = self.resolve_stmt_list(&self.analysis.primary_ast.statements.clone())?;
        self.target_to_location(target)
    }

    fn target_to_location(&self, target: ResolvedTarget) -> Option<LocationInfo> {
        match target {
            ResolvedTarget::Decl(d) => Some(self.span_to_location(&d.uri, d.name_span)),
            ResolvedTarget::Local(b) => Some(self.span_to_location(&b.uri, b.name_span)),
            ResolvedTarget::ModuleImport { target_uri: Some(u), .. } => Some(LocationInfo {
                uri: u,
                range: LspRange {
                    start: LspPosition {
                        line: 0,
                        character: 0,
                    },
                    end: LspPosition {
                        line: 0,
                        character: 0,
                    },
                },
            }),
            ResolvedTarget::BuiltinFn(_)
            | ResolvedTarget::BuiltinConst { .. }
            | ResolvedTarget::BuiltinMethod { .. }
            | ResolvedTarget::CapabilityInfo { .. }
            | ResolvedTarget::ModuleImport { target_uri: None, .. }
            | ResolvedTarget::ExprOnly { .. } => None,
        }
    }

    fn format_hover(&self, target: ResolvedTarget) -> Option<HoverInfo> {
        let hover_span = self
            .cursor_tok
            .map(|t| t.span)
            .unwrap_or_else(|| Span::new(self.analysis.primary_fid, self.offset, self.offset));

        match target {
            ResolvedTarget::Local(b) => {
                let mutability = if b.is_const {
                    "constant (immutable)"
                } else if b.mutable {
                    "mutable"
                } else {
                    "immutable"
                };
                let ownership = describe_ownership(&b.ty, b.ownership);
                let caps = format_caps(&b.caps);
                let kw = match b.kind {
                    DeclKind::Parameter => "param",
                    DeclKind::Constant => "const",
                    _ if b.mutable => "let mut",
                    _ => "let",
                };
                let md = format!(
                    "```syla\n{} {}: {}\n```\n\n- **Type**: `{}`\n- **Mutability**: {}\n- **Ownership**: {}\n- **Capabilities**: {}",
                    kw, b.name, b.ty, b.ty, mutability, ownership, caps
                );
                Some(HoverInfo {
                    markdown: md,
                    range: self.span_to_primary_range(hover_span),
                })
            }
            ResolvedTarget::Decl(d) => {
                let ty = d.ty.clone().unwrap_or(Type::Any);
                let mutability = if d.is_const {
                    "constant (immutable)"
                } else if d.mutable {
                    "mutable"
                } else {
                    "immutable"
                };
                let ownership = match d.kind {
                    DeclKind::Function | DeclKind::ExternFn | DeclKind::Method(_) => {
                        format!("callable (return: {})", describe_ret_ownership(&ty))
                    }
                    _ => describe_ownership(&ty, d.ownership),
                };
                let caps = format_caps(&d.required_caps);
                let header = d
                    .signature
                    .unwrap_or_else(|| format!("{}: {}", d.name, ty));
                let md = format!(
                    "```syla\n{}\n```\n\n- **Type**: `{}`\n- **Mutability**: {}\n- **Ownership**: {}\n- **Capabilities**: {}",
                    header, ty, mutability, ownership, caps
                );
                Some(HoverInfo {
                    markdown: md,
                    range: self.span_to_primary_range(hover_span),
                })
            }
            ResolvedTarget::BuiltinFn(sig) => {
                let fn_ty = Type::Function {
                    params: sig.params.iter().map(|p| p.2.clone()).collect(),
                    ret: Box::new(sig.ret.clone()),
                };
                let sig_str = format_fn_sig_from_sema(&sig);
                let caps = sig.required_cap.into_iter().collect::<Vec<_>>();
                let param_own = if sig.params.is_empty() {
                    "no parameters".to_string()
                } else {
                    sig.params
                        .iter()
                        .map(|(n, o, t)| format!("{}: {}", n, describe_param_mode(*o, t)))
                        .collect::<Vec<_>>()
                        .join(", ")
                };
                let md = format!(
                    "```syla\n{}\n```\n\n- **Type**: `{}`\n- **Mutability / Ownership**: {} (returns `{}`)\n- **Capabilities**: {}",
                    sig_str,
                    fn_ty,
                    param_own,
                    describe_ownership(&sig.ret, OwnershipMode::Default),
                    format_caps(&caps)
                );
                Some(HoverInfo {
                    markdown: md,
                    range: self.span_to_primary_range(hover_span),
                })
            }
            ResolvedTarget::BuiltinConst { name, ty } => {
                let md = format!(
                    "```syla\nconst {}: {}\n```\n\n- **Type**: `{}`\n- **Mutability**: constant (immutable)\n- **Ownership**: {}\n- **Capabilities**: None",
                    name,
                    ty,
                    ty,
                    describe_ownership(&ty, OwnershipMode::Default)
                );
                Some(HoverInfo {
                    markdown: md,
                    range: self.span_to_primary_range(hover_span),
                })
            }
            ResolvedTarget::BuiltinMethod {
                receiver_ty,
                sig_str,
                ret_ty,
                mutates_receiver,
            } => {
                let mut_str = if mutates_receiver {
                    "requires mutable receiver (`&mut self`)"
                } else {
                    "shared receiver (`&self`)"
                };
                let md = format!(
                    "```syla\n{}\n```\n\n- **Type**: `{}` (on `{}`)\n- **Mutability**: {}\n- **Ownership**: returns `{}` ({})\n- **Capabilities**: None",
                    sig_str,
                    ret_ty,
                    receiver_ty,
                    mut_str,
                    ret_ty,
                    describe_ownership(&ret_ty, OwnershipMode::Default)
                );
                Some(HoverInfo {
                    markdown: md,
                    range: self.span_to_primary_range(hover_span),
                })
            }
            ResolvedTarget::CapabilityInfo { cap, span } => {
                let desc = capability_description(cap);
                let md = format!(
                    "```syla\ncapability {}\n```\n\n- **Capability**: `{}`\n- **Purpose**: {}",
                    cap.canonical_name(),
                    cap.canonical_name(),
                    desc
                );
                Some(HoverInfo {
                    markdown: md,
                    range: self.span_to_primary_range(span),
                })
            }
            ResolvedTarget::ModuleImport { path, target_uri, span } => {
                let resolved = target_uri
                    .map(|u| format!("`{}`", u))
                    .unwrap_or_else(|| "built-in / unresolved".to_string());
                let md = format!(
                    "```syla\nUse module {}\n```\n\n- **Module**: `{}`\n- **Resolved Target**: {}\n- **Capabilities**: None",
                    path.join("::"),
                    path.join("::"),
                    resolved
                );
                Some(HoverInfo {
                    markdown: md,
                    range: self.span_to_primary_range(span),
                })
            }
            ResolvedTarget::ExprOnly { ty, span, caps } => {
                let md = format!(
                    "```syla\n{}\n```\n\n- **Type**: `{}`\n- **Mutability**: expression value\n- **Ownership**: {}\n- **Capabilities**: {}",
                    ty,
                    ty,
                    describe_ownership(&ty, OwnershipMode::Default),
                    format_caps(&caps)
                );
                Some(HoverInfo {
                    markdown: md,
                    range: self.span_to_primary_range(span),
                })
            }
        }
    }

    fn resolve_stmt_list(&mut self, stmts: &[Stmt]) -> Option<ResolvedTarget> {
        for (i, stmt) in stmts.iter().enumerate() {
            let next_start = stmts.get(i + 1).map(|s| s.span.start).unwrap_or(usize::MAX);
            if self.cursor_pos >= stmt.span.start && self.cursor_pos < next_start
                && let Some(hit) = self.resolve_stmt(stmt, next_start) {
                    return Some(hit);
                }
            self.register_stmt_binding(stmt);
        }
        None
    }

    fn register_stmt_binding(&mut self, stmt: &Stmt) {
        match &stmt.kind {
            StmtKind::VarDecl {
                name,
                mutable,
                ty,
                value,
                style,
            } => {
                let is_reassignment = self
                    .analysis
                    .checked
                    .as_ref()
                    .is_some_and(|c| c.reassignments.contains(&(stmt.span.start, stmt.span.end)))
                    || (*style == SyntaxStyle::Conventional
                        && !*mutable
                        && ty.is_none()
                        && self.lookup_local(name).is_some());
                if is_reassignment {
                    return;
                }
                let val_ty = self
                    .expr_type(value)
                    .or_else(|| ty.as_ref().map(type_expr_to_type))
                    .unwrap_or(Type::Any);
                let final_ty = ty
                    .as_ref()
                    .map(|t| resolve_annotated_type(t, &val_ty))
                    .unwrap_or(val_ty);
                let name_span = find_decl_name_span_before(
                    &self.analysis.primary_tokens,
                    stmt.span.start,
                    value.span.start,
                    name,
                )
                .unwrap_or(stmt.span);
                let caps = collect_expr_caps(value, &self.analysis.index.fn_caps);
                let ownership = match &value.kind {
                    ExprKind::Borrow { mutable: true, .. } => OwnershipMode::BorrowMut,
                    ExprKind::Borrow { mutable: false, .. } => OwnershipMode::Borrow,
                    ExprKind::Move(_) => OwnershipMode::Owned,
                    _ => OwnershipMode::Default,
                };
                self.define_local(LocalBinding {
                    name: name.clone(),
                    kind: DeclKind::Variable,
                    uri: self.analysis.uri.clone(),
                    name_span,
                    ty: final_ty,
                    mutable: *mutable,
                    is_const: false,
                    ownership,
                    caps,
                });
            }
            StmtKind::LetPattern { pattern, ty, value } => {
                let val_ty = self
                    .expr_type(value)
                    .or_else(|| ty.as_ref().map(type_expr_to_type))
                    .unwrap_or(Type::Any);
                let final_ty = ty
                    .as_ref()
                    .map(|t| resolve_annotated_type(t, &val_ty))
                    .unwrap_or(val_ty);
                self.bind_pattern(pattern, &final_ty);
            }
            StmtKind::ConstDecl { name, ty, value } => {
                let val_ty = self
                    .expr_type(value)
                    .or_else(|| ty.as_ref().map(type_expr_to_type))
                    .unwrap_or(Type::Any);
                let final_ty = ty
                    .as_ref()
                    .map(|t| resolve_annotated_type(t, &val_ty))
                    .unwrap_or(val_ty);
                let name_span = find_decl_name_span_before(
                    &self.analysis.primary_tokens,
                    stmt.span.start,
                    value.span.start,
                    name,
                )
                .unwrap_or(stmt.span);
                self.define_local(LocalBinding {
                    name: name.clone(),
                    kind: DeclKind::Constant,
                    uri: self.analysis.uri.clone(),
                    name_span,
                    ty: final_ty,
                    mutable: false,
                    is_const: true,
                    ownership: OwnershipMode::Default,
                    caps: collect_expr_caps(value, &self.analysis.index.fn_caps),
                });
            }
            _ => {}
        }
    }

    fn resolve_stmt(&mut self, stmt: &Stmt, eff_end: usize) -> Option<ResolvedTarget> {
        let limit = eff_end.min(stmt.span.end.max(stmt.span.start + 1));
        if self.cursor_pos < stmt.span.start {
            return None;
        }
        match &stmt.kind {
            StmtKind::UseModule { path, .. } => {
                if let Some(tok) = self.cursor_tok
                    && tok.span.start >= stmt.span.start && tok.span.start < limit {
                        let key = path.join("::");
                        let last = path.last().map(|s| syla_diagnostics::trim_source_extension(s)).unwrap_or("");
                        let target_uri = self
                            .analysis
                            .index
                            .modules_by_path
                            .get(&key)
                            .or_else(|| self.analysis.index.modules_by_path.get(last))
                            .cloned();
                        return Some(ResolvedTarget::ModuleImport {
                            path: path.clone(),
                            target_uri,
                            span: tok.span,
                        });
                    }
                None
            }
            StmtKind::RequireCapability { capabilities } => {
                if let Some(tok) = self.cursor_tok
                    && let TokenKind::Ident(word) = &tok.kind
                        && capabilities.iter().any(|c| c.eq_ignore_ascii_case(word))
                            && let Some(cap) = Capability::from_name(word) {
                                return Some(ResolvedTarget::CapabilityInfo { cap, span: tok.span });
                            }
                None
            }
            StmtKind::VarDecl {
                name,
                mutable,
                ty,
                value,
                style,
            } => {
                let name_span = find_decl_name_span_before(
                    &self.analysis.primary_tokens,
                    stmt.span.start,
                    value.span.start,
                    name,
                )
                .unwrap_or(stmt.span);

                if span_contains(name_span, self.cursor_pos) {
                    let is_reassignment = self
                        .analysis
                        .checked
                        .as_ref()
                        .is_some_and(|c| c.reassignments.contains(&(stmt.span.start, stmt.span.end)))
                        || (*style == SyntaxStyle::Conventional
                            && !*mutable
                            && ty.is_none()
                            && self.lookup_local(name).is_some());
                    if is_reassignment
                        && let Some(existing) = self.lookup_local(name) {
                            return Some(ResolvedTarget::Local(existing.clone()));
                        }
                    let val_ty = self
                        .expr_type(value)
                        .or_else(|| ty.as_ref().map(type_expr_to_type))
                        .unwrap_or(Type::Any);
                    let final_ty = ty
                        .as_ref()
                        .map(|t| resolve_annotated_type(t, &val_ty))
                        .unwrap_or(val_ty);
                    return Some(ResolvedTarget::Local(LocalBinding {
                        name: name.clone(),
                        kind: DeclKind::Variable,
                        uri: self.analysis.uri.clone(),
                        name_span,
                        ty: final_ty,
                        mutable: *mutable,
                        is_const: false,
                        ownership: OwnershipMode::Default,
                        caps: collect_expr_caps(value, &self.analysis.index.fn_caps),
                    }));
                }
                if let Some(t) = ty
                    && let Some(hit) = self.resolve_type_expr(t) {
                        return Some(hit);
                    }
                self.resolve_expr(value, limit)
            }
            StmtKind::LetPattern { pattern, ty, value } => {
                let val_ty = self
                    .expr_type(value)
                    .or_else(|| ty.as_ref().map(type_expr_to_type))
                    .unwrap_or(Type::Any);
                let final_ty = ty
                    .as_ref()
                    .map(|t| resolve_annotated_type(t, &val_ty))
                    .unwrap_or(val_ty);
                if let Some(hit) = self.resolve_pattern(pattern, &final_ty) {
                    return Some(hit);
                }
                if let Some(t) = ty
                    && let Some(hit) = self.resolve_type_expr(t)
                {
                    return Some(hit);
                }
                self.resolve_expr(value, limit)
            }
            StmtKind::ConstDecl { name, ty, value } => {
                let name_span = find_decl_name_span_before(
                    &self.analysis.primary_tokens,
                    stmt.span.start,
                    value.span.start,
                    name,
                )
                .unwrap_or(stmt.span);
                if span_contains(name_span, self.cursor_pos) {
                    let val_ty = self
                        .expr_type(value)
                        .or_else(|| ty.as_ref().map(type_expr_to_type))
                        .unwrap_or(Type::Any);
                    return Some(ResolvedTarget::Local(LocalBinding {
                        name: name.clone(),
                        kind: DeclKind::Constant,
                        uri: self.analysis.uri.clone(),
                        name_span,
                        ty: val_ty,
                        mutable: false,
                        is_const: true,
                        ownership: OwnershipMode::Default,
                        caps: collect_expr_caps(value, &self.analysis.index.fn_caps),
                    }));
                }
                if let Some(t) = ty
                    && let Some(hit) = self.resolve_type_expr(t) {
                        return Some(hit);
                    }
                self.resolve_expr(value, limit)
            }
            StmtKind::Assign { target, value, .. } => {
                if let Some(hit) = self.resolve_assign_target(target) {
                    return Some(hit);
                }
                self.resolve_expr(value, limit)
            }
            StmtKind::FnDecl(f) => self.resolve_fn_decl(f, None, limit),
            StmtKind::ExternFn {
                name,
                params,
                return_type,
                ..
            } => {
                let name_span = find_decl_name_span(
                    &self.analysis.primary_tokens,
                    stmt.span,
                    name,
                    &["declare", "external", "function", "extern", "fn"],
                )
                .unwrap_or(stmt.span);
                if span_contains(name_span, self.cursor_pos)
                    && let Some(&id) = self.analysis.index.top_level_by_name.get(name) {
                        return Some(ResolvedTarget::Decl(self.analysis.index.decls[id].clone()));
                    }
                for p in params {
                    if let Some(hit) = self.resolve_param(p, None) {
                        return Some(hit);
                    }
                }
                if let Some(rt) = return_type {
                    return self.resolve_type_expr(rt);
                }
                None
            }
            StmtKind::RecordDecl { name, fields, .. } => {
                let name_span = find_decl_name_span(
                    &self.analysis.primary_tokens,
                    stmt.span,
                    name,
                    &["define", "record", "struct"],
                )
                .unwrap_or(stmt.span);
                if span_contains(name_span, self.cursor_pos)
                    && let Some(&id) = self.analysis.index.types_by_name.get(name) {
                        return Some(ResolvedTarget::Decl(self.analysis.index.decls[id].clone()));
                    }
                for f in fields {
                    let fspan =
                        find_first_ident_span(&self.analysis.primary_tokens, f.span, &f.name)
                            .unwrap_or(f.span);
                    if span_contains(fspan, self.cursor_pos)
                        && let Some(&id) = self
                            .analysis
                            .index
                            .fields_by_key
                            .get(&(name.clone(), f.name.clone()))
                        {
                            return Some(ResolvedTarget::Decl(self.analysis.index.decls[id].clone()));
                        }
                    if let Some(hit) = self.resolve_type_expr(&f.ty) {
                        return Some(hit);
                    }
                }
                None
            }
            StmtKind::ChoiceDecl { name, variants, .. } => {
                let name_span = find_decl_name_span(
                    &self.analysis.primary_tokens,
                    stmt.span,
                    name,
                    &["define", "choice", "enum"],
                )
                .unwrap_or(stmt.span);
                if span_contains(name_span, self.cursor_pos)
                    && let Some(&id) = self.analysis.index.types_by_name.get(name) {
                        return Some(ResolvedTarget::Decl(self.analysis.index.decls[id].clone()));
                    }
                for v in variants {
                    let vspan =
                        find_first_ident_span(&self.analysis.primary_tokens, v.span, &v.name)
                            .unwrap_or(v.span);
                    if span_contains(vspan, self.cursor_pos)
                        && let Some(&id) = self
                            .analysis
                            .index
                            .variants_by_key
                            .get(&(name.clone(), v.name.clone()))
                        {
                            return Some(ResolvedTarget::Decl(self.analysis.index.decls[id].clone()));
                        }
                    for pty in &v.payload {
                        if let Some(hit) = self.resolve_type_expr(pty) {
                            return Some(hit);
                        }
                    }
                }
                None
            }
            StmtKind::TraitDecl { name, methods, .. } => {
                if let Some(tspan) =
                    find_decl_name_span(&self.analysis.primary_tokens, stmt.span, name, &["define", "trait"])
                    && span_contains(tspan, self.cursor_pos)
                    && let Some(&id) = self.analysis.index.types_by_name.get(name)
                {
                    return Some(ResolvedTarget::Decl(self.analysis.index.decls[id].clone()));
                }
                for m in methods {
                    let mspan =
                        find_first_ident_span(&self.analysis.primary_tokens, m.span, &m.name)
                            .unwrap_or(m.span);
                    if span_contains(mspan, self.cursor_pos)
                        && let Some(&id) = self
                            .analysis
                            .index
                            .trait_methods_by_key
                            .get(&(name.clone(), m.name.clone()))
                    {
                        return Some(ResolvedTarget::Decl(self.analysis.index.decls[id].clone()));
                    }
                    for p in &m.params {
                        if let Some(pty) = &p.ty
                            && let Some(hit) = self.resolve_type_expr(pty)
                        {
                            return Some(hit);
                        }
                    }
                    if let Some(rt) = &m.return_type
                        && let Some(hit) = self.resolve_type_expr(rt)
                    {
                        return Some(hit);
                    }
                }
                None
            }
            StmtKind::ImplBlock { trait_name, target, methods, .. } => {
                if let Some(tr) = trait_name
                    && let Some(tspan) =
                        find_decl_name_span(&self.analysis.primary_tokens, stmt.span, tr, &["impl", "implement", "trait"])
                    && span_contains(tspan, self.cursor_pos)
                    && let Some(&id) = self.analysis.index.types_by_name.get(tr)
                {
                    return Some(ResolvedTarget::Decl(self.analysis.index.decls[id].clone()));
                }
                if let Some(tspan) =
                    find_decl_name_span(&self.analysis.primary_tokens, stmt.span, target, &["impl", "for"])
                    && span_contains(tspan, self.cursor_pos)
                        && let Some(&id) = self.analysis.index.types_by_name.get(target) {
                            return Some(ResolvedTarget::Decl(self.analysis.index.decls[id].clone()));
                        }
                for (i, m) in methods.iter().enumerate() {
                    let next_m = methods.get(i + 1).map(|nm| nm.span.start).unwrap_or(limit);
                    if self.cursor_pos >= m.span.start && self.cursor_pos < next_m
                        && let Some(hit) = self.resolve_fn_decl(m, Some(target), next_m) {
                            return Some(hit);
                        }
                }
                None
            }
            StmtKind::Yield(e) => self.resolve_expr(e, limit),
            StmtKind::Return(Some(e)) => self.resolve_expr(e, limit),
            StmtKind::Return(None) | StmtKind::Break | StmtKind::Continue => None,
            StmtKind::If {
                cond,
                then_branch,
                else_branch,
            } => {
                if let Some(hit) = self.resolve_expr(cond, limit) {
                    return Some(hit);
                }
                self.push_scope();
                let t_hit = self.resolve_stmt_list(then_branch);
                self.pop_scope();
                if t_hit.is_some() {
                    return t_hit;
                }
                if let Some(eb) = else_branch {
                    self.push_scope();
                    let e_hit = self.resolve_stmt_list(eb);
                    self.pop_scope();
                    if e_hit.is_some() {
                        return e_hit;
                    }
                }
                None
            }
            StmtKind::While { cond, body } => {
                if let Some(hit) = self.resolve_expr(cond, limit) {
                    return Some(hit);
                }
                self.push_scope();
                let hit = self.resolve_stmt_list(body);
                self.pop_scope();
                hit
            }
            StmtKind::Repeat { count, body } => {
                if let Some(hit) = self.resolve_expr(count, limit) {
                    return Some(hit);
                }
                self.push_scope();
                let hit = self.resolve_stmt_list(body);
                self.pop_scope();
                hit
            }
            StmtKind::ForEach {
                var,
                iterable,
                body,
            } => {
                if let Some(hit) = self.resolve_expr(iterable, limit) {
                    return Some(hit);
                }
                let elem_ty = match self.expr_type(iterable) {
                    Some(Type::List(inner)) | Some(Type::Set(inner)) => *inner,
                    Some(Type::Map(k, v)) => Type::Tuple(vec![*k, *v]),
                    Some(Type::String) => Type::Character,
                    _ => Type::Any,
                };
                let var_span = find_decl_name_span_before(
                    &self.analysis.primary_tokens,
                    stmt.span.start,
                    iterable.span.start,
                    var,
                )
                .unwrap_or(stmt.span);
                let binding = LocalBinding {
                    name: var.clone(),
                    kind: DeclKind::Variable,
                    uri: self.analysis.uri.clone(),
                    name_span: var_span,
                    ty: elem_ty,
                    mutable: false,
                    is_const: false,
                    ownership: OwnershipMode::Default,
                    caps: vec![],
                };
                if span_contains(var_span, self.cursor_pos) {
                    return Some(ResolvedTarget::Local(binding));
                }
                self.push_scope();
                self.define_local(binding);
                let hit = self.resolve_stmt_list(body);
                self.pop_scope();
                hit
            }
            StmtKind::ForEachPattern {
                pattern,
                iterable,
                body,
            } => {
                if let Some(hit) = self.resolve_expr(iterable, limit) {
                    return Some(hit);
                }
                let elem_ty = match self.expr_type(iterable) {
                    Some(Type::List(inner)) | Some(Type::Set(inner)) => *inner,
                    Some(Type::Map(k, v)) => Type::Tuple(vec![*k, *v]),
                    Some(Type::String) => Type::Character,
                    _ => Type::Any,
                };
                if let Some(hit) = self.resolve_pattern(pattern, &elem_ty) {
                    return Some(hit);
                }
                self.push_scope();
                self.bind_pattern(pattern, &elem_ty);
                let hit = self.resolve_stmt_list(body);
                self.pop_scope();
                hit
            }
            StmtKind::ForRange {
                var,
                start,
                end,
                body,
                ..
            } => {
                if let Some(hit) = self.resolve_expr(start, limit) {
                    return Some(hit);
                }
                if let Some(hit) = self.resolve_expr(end, limit) {
                    return Some(hit);
                }
                let var_span = find_decl_name_span_before(
                    &self.analysis.primary_tokens,
                    stmt.span.start,
                    start.span.start,
                    var,
                )
                .unwrap_or(stmt.span);
                let binding = LocalBinding {
                    name: var.clone(),
                    kind: DeclKind::Variable,
                    uri: self.analysis.uri.clone(),
                    name_span: var_span,
                    ty: Type::Integer,
                    mutable: false,
                    is_const: false,
                    ownership: OwnershipMode::Default,
                    caps: vec![],
                };
                if span_contains(var_span, self.cursor_pos) {
                    return Some(ResolvedTarget::Local(binding));
                }
                self.push_scope();
                self.define_local(binding);
                let hit = self.resolve_stmt_list(body);
                self.pop_scope();
                hit
            }
            StmtKind::TestBlock { body, .. } => {
                self.push_scope();
                let hit = self.resolve_stmt_list(body);
                self.pop_scope();
                hit
            }
            StmtKind::Assert { cond, expected, .. } => {
                if let Some(hit) = self.resolve_expr(cond, limit) {
                    return Some(hit);
                }
                if let Some(exp) = expected {
                    return self.resolve_expr(exp, limit);
                }
                None
            }
            StmtKind::GrammarRule { target_expr, .. } => self.resolve_expr(target_expr, limit),
            StmtKind::Expr(e) => self.resolve_expr(e, limit),
            StmtKind::EditionDecl(_) | StmtKind::ModuleDecl(_) | StmtKind::UseExtension { .. } => None,
        }
    }

    fn resolve_fn_decl(
        &mut self,
        f: &FnDecl,
        owner: Option<&str>,
        limit: usize,
    ) -> Option<ResolvedTarget> {
        let name_span = find_decl_name_span(
            &self.analysis.primary_tokens,
            f.span,
            &f.name,
            &["define", "function", "to", "fn"],
        )
        .unwrap_or(f.span);
        if span_contains(name_span, self.cursor_pos) {
            if let Some(own) = owner {
                if let Some(&id) = self
                    .analysis
                    .index
                    .methods_by_key
                    .get(&(own.to_string(), f.name.clone()))
                {
                    return Some(ResolvedTarget::Decl(self.analysis.index.decls[id].clone()));
                }
            } else if let Some(&id) = self.analysis.index.top_level_by_name.get(&f.name) {
                return Some(ResolvedTarget::Decl(self.analysis.index.decls[id].clone()));
            }
        }

        let sema_sig = self
            .analysis
            .checked
            .as_ref()
            .and_then(|c| c.functions.get(&f.name));

        self.push_scope();
        for (i, p) in f.params.iter().enumerate() {
            let p_ty = sema_sig
                .and_then(|s| s.params.get(i))
                .map(|(_, o, t)| wrap_param_ownership(*o, t.clone()))
                .unwrap_or_else(|| {
                    let base = if p.name == "self" && p.ty.is_none() {
                        owner
                            .map(|o| Type::Record {
                                name: o.to_string(),
                                type_args: vec![],
                            })
                            .unwrap_or(Type::Any)
                    } else {
                        p.ty.as_ref().map(type_expr_to_type).unwrap_or(Type::Any)
                    };
                    wrap_param_ownership(p.ownership, base)
                });
            let p_span = find_first_ident_span(&self.analysis.primary_tokens, p.span, &p.name)
                .unwrap_or(p.span);
            let binding = LocalBinding {
                name: p.name.clone(),
                kind: DeclKind::Parameter,
                uri: self.analysis.uri.clone(),
                name_span: p_span,
                ty: p_ty,
                mutable: matches!(p.ownership, OwnershipMode::BorrowMut),
                is_const: false,
                ownership: p.ownership,
                caps: vec![],
            };
            if span_contains(p_span, self.cursor_pos) {
                self.pop_scope();
                return Some(ResolvedTarget::Local(binding));
            }
            if let Some(ref pty_expr) = p.ty
                && let Some(hit) = self.resolve_type_expr(pty_expr) {
                    self.pop_scope();
                    return Some(hit);
                }
            self.define_local(binding);
        }

        if let Some(ref rt) = f.return_type
            && let Some(hit) = self.resolve_type_expr(rt) {
                self.pop_scope();
                return Some(hit);
            }

        let hit = if self.cursor_pos < limit {
            self.resolve_stmt_list(&f.body)
        } else {
            None
        };
        self.pop_scope();
        hit
    }

    fn resolve_param(&self, p: &Param, owner: Option<&str>) -> Option<ResolvedTarget> {
        let p_span =
            find_first_ident_span(&self.analysis.primary_tokens, p.span, &p.name).unwrap_or(p.span);
        if span_contains(p_span, self.cursor_pos) {
            let base = if p.name == "self" && p.ty.is_none() {
                owner
                    .map(|o| Type::Record {
                        name: o.to_string(),
                        type_args: vec![],
                    })
                    .unwrap_or(Type::Any)
            } else {
                p.ty.as_ref().map(type_expr_to_type).unwrap_or(Type::Any)
            };
            return Some(ResolvedTarget::Local(LocalBinding {
                name: p.name.clone(),
                kind: DeclKind::Parameter,
                uri: self.analysis.uri.clone(),
                name_span: p_span,
                ty: wrap_param_ownership(p.ownership, base),
                mutable: matches!(p.ownership, OwnershipMode::BorrowMut),
                is_const: false,
                ownership: p.ownership,
                caps: vec![],
            }));
        }
        if let Some(ref ty) = p.ty {
            return self.resolve_type_expr(ty);
        }
        None
    }

    fn resolve_type_expr(&self, ty: &TypeExpr) -> Option<ResolvedTarget> {
        match ty {
            TypeExpr::Named {
                name,
                generics,
                span,
            } => {
                for g in generics {
                    if let Some(hit) = self.resolve_type_expr(g) {
                        return Some(hit);
                    }
                }
                if let Some(name_span) =
                    find_first_ident_span(&self.analysis.primary_tokens, *span, name)
                    && span_contains(name_span, self.cursor_pos) {
                        if let Some(&id) = self.analysis.index.types_by_name.get(name) {
                            return Some(ResolvedTarget::Decl(
                                self.analysis.index.decls[id].clone(),
                            ));
                        }
                        return Some(ResolvedTarget::ExprOnly {
                            ty: type_expr_to_type(ty),
                            span: name_span,
                            caps: vec![],
                        });
                    }
                None
            }
            TypeExpr::Reference { inner, .. } => self.resolve_type_expr(inner),
            TypeExpr::Tuple { elements, .. } => {
                elements.iter().find_map(|e| self.resolve_type_expr(e))
            }
            TypeExpr::Function { params, ret, .. } => params
                .iter()
                .find_map(|p| self.resolve_type_expr(p))
                .or_else(|| self.resolve_type_expr(ret)),
            TypeExpr::Unit(_) => None,
        }
    }

    fn resolve_assign_target(&mut self, target: &AssignTarget) -> Option<ResolvedTarget> {
        match target {
            AssignTarget::Ident(name, span) => {
                if span_contains(*span, self.cursor_pos) {
                    return self.resolve_symbol_name(name, *span);
                }
                None
            }
            AssignTarget::Field {
                object,
                field,
                span,
            } => {
                if let Some(field_tok) =
                    find_last_ident_span(&self.analysis.primary_tokens, *span, field)
                    && span_contains(field_tok, self.cursor_pos) {
                        return self.resolve_field_access(object, field, field_tok);
                    }
                self.resolve_expr(object, span.end)
            }
            AssignTarget::Index {
                object,
                index,
                span,
            } => self
                .resolve_expr(index, span.end)
                .or_else(|| self.resolve_expr(object, span.end)),
        }
    }

    fn resolve_expr(&mut self, expr: &Expr, limit: usize) -> Option<ResolvedTarget> {
        if self.cursor_pos < expr.span.start || self.cursor_pos >= limit.min(expr.span.end.max(expr.span.start + 1)) {
            return None;
        }
        match &expr.kind {
            ExprKind::Literal(_) => {
                if let Some(tok) = self.cursor_tok
                    && span_contains(tok.span, self.cursor_pos) && tok.span.start >= expr.span.start {
                        let ty = self.expr_type(expr)?;
                        return Some(ResolvedTarget::ExprOnly {
                            ty,
                            span: tok.span,
                            caps: vec![],
                        });
                    }
                None
            }
            ExprKind::Ident(name) => {
                if span_contains(expr.span, self.cursor_pos) {
                    self.resolve_symbol_name(name, expr.span)
                } else {
                    None
                }
            }
            ExprKind::Path(segments) => {
                let exact_end = find_path_end(&self.analysis.primary_tokens, expr.span.start, segments.len())
                    .unwrap_or(expr.span.end);
                let path_span = Span::new(expr.span.file_id, expr.span.start, exact_end);
                if !span_contains(path_span, self.cursor_pos) {
                    return None;
                }
                self.resolve_path(segments, path_span)
            }
            ExprKind::Binary { left, right, .. } => self
                .resolve_expr(left, limit)
                .or_else(|| self.resolve_expr(right, limit))
                .or_else(|| self.fallback_expr_target(expr)),
            ExprKind::Unary { expr: inner, .. }
            | ExprKind::Borrow { expr: inner, .. }
            | ExprKind::Move(inner)
            | ExprKind::Clone(inner)
            | ExprKind::Try(inner)
            | ExprKind::Await(inner) => self
                .resolve_expr(inner, limit)
                .or_else(|| self.fallback_expr_target(expr)),
            ExprKind::Cast {
                expr: inner,
                target_type,
            } => self
                .resolve_expr(inner, limit)
                .or_else(|| self.resolve_type_expr(target_type))
                .or_else(|| self.fallback_expr_target(expr)),
            ExprKind::IfExpr {
                cond,
                then_expr,
                else_expr,
            } => self
                .resolve_expr(cond, limit)
                .or_else(|| self.resolve_expr(then_expr, limit))
                .or_else(|| self.resolve_expr(else_expr, limit))
                .or_else(|| self.fallback_expr_target(expr)),
            ExprKind::Call { callee, args } => {
                for a in args {
                    if let Some(hit) = self.resolve_expr(a, limit) {
                        return Some(hit);
                    }
                }
                if let Some(hit) = self.resolve_expr(callee, limit) {
                    return Some(hit);
                }
                self.fallback_expr_target(expr)
            }
            ExprKind::MethodCall {
                receiver,
                method,
                args,
            } => {
                for a in args {
                    if let Some(hit) = self.resolve_expr(a, limit) {
                        return Some(hit);
                    }
                }
                let method_search_end = args.first().map(|a| a.span.start).unwrap_or(expr.span.end);
                if let Some(mtok) = find_method_ident_span(
                    &self.analysis.primary_tokens,
                    expr.span.start..method_search_end.max(expr.span.start),
                    method,
                )
                    && span_contains(mtok, self.cursor_pos) {
                        return self.resolve_method_call(receiver, method, mtok);
                    }
                if let Some(hit) = self.resolve_expr(receiver, limit) {
                    return Some(hit);
                }
                self.fallback_expr_target(expr)
            }
            ExprKind::FieldAccess { object, field } => {
                if let Some(ftok) = find_last_ident_span(&self.analysis.primary_tokens, expr.span, field)
                    && span_contains(ftok, self.cursor_pos) {
                        return self.resolve_field_access(object, field, ftok);
                    }
                if let Some(hit) = self.resolve_expr(object, limit) {
                    return Some(hit);
                }
                self.fallback_expr_target(expr)
            }
            ExprKind::Index { object, index } => self
                .resolve_expr(index, limit)
                .or_else(|| self.resolve_expr(object, limit))
                .or_else(|| self.fallback_expr_target(expr)),
            ExprKind::List(xs) | ExprKind::Tuple(xs) => {
                for x in xs {
                    if let Some(hit) = self.resolve_expr(x, limit) {
                        return Some(hit);
                    }
                }
                self.fallback_expr_target(expr)
            }
            ExprKind::Map(pairs) => {
                for (k, v) in pairs {
                    if let Some(hit) = self.resolve_expr(k, limit) {
                        return Some(hit);
                    }
                    if let Some(hit) = self.resolve_expr(v, limit) {
                        return Some(hit);
                    }
                }
                self.fallback_expr_target(expr)
            }
            ExprKind::RecordLit { name, fields } => {
                let bare_rec = name.rsplit("::").next().unwrap_or(name);
                for (fname, fval) in fields {
                    if let Some(hit) = self.resolve_expr(fval, limit) {
                        return Some(hit);
                    }
                    if let Some(fspan) = find_field_key_span(
                        &self.analysis.primary_tokens,
                        expr.span.start,
                        fval.span.start,
                        fname,
                    )
                        && span_contains(fspan, self.cursor_pos)
                            && let Some(&id) = self
                                .analysis
                                .index
                                .fields_by_key
                                .get(&(name.clone(), fname.clone()))
                                .or_else(|| {
                                    self.analysis
                                        .index
                                        .fields_by_key
                                        .get(&(bare_rec.to_string(), fname.clone()))
                                })
                            {
                                return Some(ResolvedTarget::Decl(
                                    self.analysis.index.decls[id].clone(),
                                ));
                            }
                }
                if let Some(rspan) =
                    find_first_ident_span(&self.analysis.primary_tokens, expr.span, bare_rec)
                    && span_contains(rspan, self.cursor_pos)
                        && let Some(&id) = self
                            .analysis
                            .index
                            .types_by_name
                            .get(name)
                            .or_else(|| self.analysis.index.types_by_name.get(bare_rec))
                        {
                            return Some(ResolvedTarget::Decl(
                                self.analysis.index.decls[id].clone(),
                            ));
                        }
                self.fallback_expr_target(expr)
            }
            ExprKind::Range { start, end, .. } => self
                .resolve_expr(start, limit)
                .or_else(|| self.resolve_expr(end, limit))
                .or_else(|| self.fallback_expr_target(expr)),
            ExprKind::Lambda {
                params,
                return_type,
                body,
            } => {
                self.push_scope();
                for p in params {
                    let p_span =
                        find_first_ident_span(&self.analysis.primary_tokens, p.span, &p.name)
                            .unwrap_or(p.span);
                    let p_ty = p.ty.as_ref().map(type_expr_to_type).unwrap_or(Type::Any);
                    let binding = LocalBinding {
                        name: p.name.clone(),
                        kind: DeclKind::Parameter,
                        uri: self.analysis.uri.clone(),
                        name_span: p_span,
                        ty: p_ty,
                        mutable: false,
                        is_const: false,
                        ownership: p.ownership,
                        caps: vec![],
                    };
                    if span_contains(p_span, self.cursor_pos) {
                        self.pop_scope();
                        return Some(ResolvedTarget::Local(binding));
                    }
                    if let Some(ref ty) = p.ty
                        && let Some(hit) = self.resolve_type_expr(ty) {
                            self.pop_scope();
                            return Some(hit);
                        }
                    self.define_local(binding);
                }
                if let Some(rt) = return_type
                    && let Some(hit) = self.resolve_type_expr(rt) {
                        self.pop_scope();
                        return Some(hit);
                    }
                let hit = self
                    .resolve_expr(body, limit)
                    .or_else(|| self.fallback_expr_target(expr));
                self.pop_scope();
                hit
            }
            ExprKind::Match { scrutinee, arms } => {
                if let Some(hit) = self.resolve_expr(scrutinee, limit) {
                    return Some(hit);
                }
                let scr_ty = self.expr_type(scrutinee).unwrap_or(Type::Any);
                for arm in arms {
                    if self.cursor_pos >= arm.span.start && self.cursor_pos <= arm.span.end.max(arm.body.span.end) {
                        self.push_scope();
                        if let Some(hit) = self.resolve_pattern(&arm.pattern, &scr_ty) {
                            self.pop_scope();
                            return Some(hit);
                        }
                        self.bind_pattern(&arm.pattern, &scr_ty);
                        if let Some(g) = &arm.guard
                            && let Some(hit) = self.resolve_expr(g, limit)
                        {
                            self.pop_scope();
                            return Some(hit);
                        }
                        let hit = self.resolve_expr(&arm.body, limit);
                        self.pop_scope();
                        if hit.is_some() {
                            return hit;
                        }
                    }
                }
                self.fallback_expr_target(expr)
            }
            ExprKind::Block { stmts, tail } => {
                self.push_scope();
                let mut hit = self.resolve_stmt_list(stmts);
                if hit.is_none()
                    && let Some(t) = tail {
                        hit = self.resolve_expr(t, limit);
                    }
                self.pop_scope();
                hit.or_else(|| self.fallback_expr_target(expr))
            }
            ExprKind::Spawn(stmts) => {
                self.push_scope();
                let hit = self.resolve_stmt_list(stmts);
                self.pop_scope();
                hit.or_else(|| self.fallback_expr_target(expr))
            }
        }
    }

    fn resolve_pattern(&self, pat: &Pattern, scrutinee_ty: &Type) -> Option<ResolvedTarget> {
        match pat {
            Pattern::Wildcard(_) | Pattern::Literal(_, _) => None,
            Pattern::Ident(name, span) => {
                if span_contains(*span, self.cursor_pos) {
                    return Some(ResolvedTarget::Local(LocalBinding {
                        name: name.clone(),
                        kind: DeclKind::Variable,
                        uri: self.analysis.uri.clone(),
                        name_span: *span,
                        ty: scrutinee_ty.clone(),
                        mutable: false,
                        is_const: false,
                        ownership: OwnershipMode::Default,
                        caps: vec![],
                    }));
                }
                None
            }
            Pattern::Tuple(elems, _) => {
                let elem_tys = match scrutinee_ty {
                    Type::Tuple(ts) => ts.clone(),
                    _ => Vec::new(),
                };
                for (i, sub) in elems.iter().enumerate() {
                    let sub_ty = elem_tys.get(i).cloned().unwrap_or(Type::Any);
                    if let Some(hit) = self.resolve_pattern(sub, &sub_ty) {
                        return Some(hit);
                    }
                }
                None
            }
            Pattern::Record { name, fields, span } => {
                let field_tys: HashMap<String, Type> = self
                    .analysis
                    .checked
                    .as_ref()
                    .and_then(|c| c.records.get(name))
                    .map(|r| r.fields.iter().cloned().collect())
                    .unwrap_or_default();
                for (fname, fpat) in fields {
                    let fty = field_tys.get(fname).cloned().unwrap_or(Type::Any);
                    if let Some(hit) = self.resolve_pattern(fpat, &fty) {
                        return Some(hit);
                    }
                }
                if span_contains(*span, self.cursor_pos)
                    && let Some(&id) = self.analysis.index.types_by_name.get(name)
                {
                    return Some(ResolvedTarget::Decl(self.analysis.index.decls[id].clone()));
                }
                None
            }
            Pattern::Variant {
                path,
                bindings,
                span,
            } => {
                let var_name = path.last().cloned().unwrap_or_default();
                let choice_name = if path.len() >= 3 {
                    path[path.len() - 2].clone()
                } else if path.len() == 2 {
                    path[0].clone()
                } else {
                    match scrutinee_ty {
                        Type::Choice { name, .. } => name.clone(),
                        Type::Option(_) => "Option".to_string(),
                        Type::Result(_, _) => "Result".to_string(),
                        _ => String::new(),
                    }
                };
                let qual_choice = if path.len() >= 3 {
                    format!("{}::{}", path[0], path[1])
                } else {
                    choice_name.clone()
                };
                let payloads = self
                    .analysis
                    .checked
                    .as_ref()
                    .and_then(|c| c.choices.get(&choice_name))
                    .and_then(|cd| cd.variants.iter().find(|v| v.name == var_name))
                    .map(|v| v.payload.clone())
                    .unwrap_or_default();

                for (i, b) in bindings.iter().enumerate() {
                    let b_ty = payloads.get(i).cloned().unwrap_or(Type::Any);
                    if let Some(hit) = self.resolve_pattern(b, &b_ty) {
                        return Some(hit);
                    }
                }
                if span_contains(*span, self.cursor_pos) {
                    if let Some(&id) = self
                        .analysis
                        .index
                        .variants_by_key
                        .get(&(qual_choice.clone(), var_name.clone()))
                        .or_else(|| {
                            self.analysis
                                .index
                                .variants_by_key
                                .get(&(choice_name.clone(), var_name.clone()))
                        })
                    {
                        return Some(ResolvedTarget::Decl(self.analysis.index.decls[id].clone()));
                    }
                    if path.len() >= 2
                        && let Some(&id) = self
                            .analysis
                            .index
                            .types_by_name
                            .get(&qual_choice)
                            .or_else(|| self.analysis.index.types_by_name.get(&choice_name))
                    {
                        return Some(ResolvedTarget::Decl(
                            self.analysis.index.decls[id].clone(),
                        ));
                    }
                }
                None
            }
        }
    }

    fn bind_pattern(&mut self, pat: &Pattern, scrutinee_ty: &Type) {
        match pat {
            Pattern::Ident(name, span) => {
                self.define_local(LocalBinding {
                    name: name.clone(),
                    kind: DeclKind::Variable,
                    uri: self.analysis.uri.clone(),
                    name_span: *span,
                    ty: scrutinee_ty.clone(),
                    mutable: false,
                    is_const: false,
                    ownership: OwnershipMode::Default,
                    caps: vec![],
                });
            }
            Pattern::Tuple(elems, _) => {
                let elem_tys = match scrutinee_ty {
                    Type::Tuple(ts) => ts.clone(),
                    _ => Vec::new(),
                };
                for (i, sub) in elems.iter().enumerate() {
                    let sub_ty = elem_tys.get(i).cloned().unwrap_or(Type::Any);
                    self.bind_pattern(sub, &sub_ty);
                }
            }
            Pattern::Record { name, fields, .. } => {
                let field_tys: HashMap<String, Type> = self
                    .analysis
                    .checked
                    .as_ref()
                    .and_then(|c| c.records.get(name))
                    .map(|r| r.fields.iter().cloned().collect())
                    .unwrap_or_default();
                for (fname, fpat) in fields {
                    let fty = field_tys.get(fname).cloned().unwrap_or(Type::Any);
                    self.bind_pattern(fpat, &fty);
                }
            }
            Pattern::Variant { path, bindings, .. } => {
                let var_name = path.last().cloned().unwrap_or_default();
                let choice_name = if path.len() >= 2 {
                    path[0].clone()
                } else {
                    match scrutinee_ty {
                        Type::Choice { name, .. } => name.clone(),
                        Type::Option(_) => "Option".to_string(),
                        Type::Result(_, _) => "Result".to_string(),
                        _ => String::new(),
                    }
                };
                let payloads = self
                    .analysis
                    .checked
                    .as_ref()
                    .and_then(|c| c.choices.get(&choice_name))
                    .and_then(|cd| cd.variants.iter().find(|v| v.name == var_name))
                    .map(|v| v.payload.clone())
                    .unwrap_or_default();
                for (i, b) in bindings.iter().enumerate() {
                    let b_ty = payloads.get(i).cloned().unwrap_or(Type::Any);
                    self.bind_pattern(b, &b_ty);
                }
            }
            _ => {}
        }
    }

    fn resolve_symbol_name(&self, name: &str, span: Span) -> Option<ResolvedTarget> {
        if let Some(b) = self.lookup_local(name) {
            return Some(ResolvedTarget::Local(b.clone()));
        }
        if let Some(&id) = self.analysis.index.top_level_by_name.get(name) {
            return Some(ResolvedTarget::Decl(self.analysis.index.decls[id].clone()));
        }
        if let Some(&id) = self.analysis.index.types_by_name.get(name) {
            return Some(ResolvedTarget::Decl(self.analysis.index.decls[id].clone()));
        }
        if let Some(sig) = self.analysis.checked.as_ref().and_then(|c| c.functions.get(name))
            && sig.is_builtin {
                return Some(ResolvedTarget::BuiltinFn(sig.clone()));
            }
        if let Some(sig) = lookup_builtin_fn_sig(name) {
            return Some(ResolvedTarget::BuiltinFn(sig));
        }
        if let Some(ty) = lookup_builtin_const_ty(name) {
            return Some(ResolvedTarget::BuiltinConst {
                name: name.to_string(),
                ty,
            });
        }
        if let Some(checked) = self.analysis.checked.as_ref()
            && let Some(ty) = checked.expr_types.get(&(span.start, span.end)) {
                return Some(ResolvedTarget::ExprOnly {
                    ty: ty.clone(),
                    span,
                    caps: vec![],
                });
            }
        None
    }

    fn resolve_path(&self, segments: &[String], span: Span) -> Option<ResolvedTarget> {
        let joined = segments.join("::");
        if let Some(&id) = self.analysis.index.top_level_by_name.get(&joined) {
            return Some(ResolvedTarget::Decl(self.analysis.index.decls[id].clone()));
        }
        if let Some(&id) = self.analysis.index.types_by_name.get(&joined) {
            return Some(ResolvedTarget::Decl(self.analysis.index.decls[id].clone()));
        }
        if segments.len() == 3 {
            let qual_choice = format!("{}::{}", segments[0], segments[1]);
            if let Some(tok) = self.cursor_tok
                && matches!(&tok.kind, TokenKind::Ident(s) if s == &segments[1])
                && let Some(&id) = self.analysis.index.types_by_name.get(&qual_choice)
            {
                return Some(ResolvedTarget::Decl(self.analysis.index.decls[id].clone()));
            }
            if let Some(&id) = self
                .analysis
                .index
                .variants_by_key
                .get(&(qual_choice, segments[2].clone()))
                .or_else(|| {
                    self.analysis
                        .index
                        .variants_by_key
                        .get(&(segments[1].clone(), segments[2].clone()))
                })
            {
                return Some(ResolvedTarget::Decl(self.analysis.index.decls[id].clone()));
            }
        }
        if segments.len() == 2 {
            // Check if cursor is on the Choice name segment (`Shape` in `Shape::Circle`)
            if let Some(tok) = self.cursor_tok
                && matches!(&tok.kind, TokenKind::Ident(s) if s == &segments[0])
                    && let Some(&id) = self.analysis.index.types_by_name.get(&segments[0]) {
                        return Some(ResolvedTarget::Decl(self.analysis.index.decls[id].clone()));
                    }
            if let Some(&id) = self
                .analysis
                .index
                .variants_by_key
                .get(&(segments[0].clone(), segments[1].clone()))
            {
                return Some(ResolvedTarget::Decl(self.analysis.index.decls[id].clone()));
            }
            if let Some(&id) = self.analysis.index.top_level_by_name.get(&segments[1])
                && self.analysis.index.modules_by_path.contains_key(&segments[0]) {
                    return Some(ResolvedTarget::Decl(self.analysis.index.decls[id].clone()));
                }
        }
        if let Some(sig) = self
            .analysis
            .checked
            .as_ref()
            .and_then(|c| c.functions.get(&joined))
            && sig.is_builtin {
                return Some(ResolvedTarget::BuiltinFn(sig.clone()));
            }
        if let Some(sig) = lookup_builtin_fn_sig(&joined) {
            return Some(ResolvedTarget::BuiltinFn(sig));
        }
        if let Some(ty) = lookup_builtin_const_ty(&joined) {
            return Some(ResolvedTarget::BuiltinConst { name: joined, ty });
        }
        self.fallback_expr_target_span(span)
    }

    fn resolve_field_access(
        &self,
        object: &Expr,
        field: &str,
        span: Span,
    ) -> Option<ResolvedTarget> {
        let obj_ty = self.expr_type(object)?;
        let inner = deref_type(&obj_ty);
        match inner {
            Type::Record { name, .. } => {
                if let Some(&id) = self
                    .analysis
                    .index
                    .fields_by_key
                    .get(&(name.clone(), field.to_string()))
                {
                    return Some(ResolvedTarget::Decl(self.analysis.index.decls[id].clone()));
                }
                if let Some(rec) = self
                    .analysis
                    .checked
                    .as_ref()
                    .and_then(|c| c.records.get(&name))
                    && let Some((_, fty)) = rec.fields.iter().find(|(n, _)| n == field) {
                        return Some(ResolvedTarget::ExprOnly {
                            ty: fty.clone(),
                            span,
                            caps: vec![],
                        });
                    }
                None
            }
            Type::Tuple(elems) => {
                if let Ok(idx) = field.parse::<usize>()
                    && let Some(t) = elems.get(idx) {
                        return Some(ResolvedTarget::ExprOnly {
                            ty: t.clone(),
                            span,
                            caps: vec![],
                        });
                    }
                None
            }
            _ => None,
        }
    }

    fn resolve_method_call(
        &self,
        receiver: &Expr,
        method: &str,
        _span: Span,
    ) -> Option<ResolvedTarget> {
        let recv_ty = self.expr_type(receiver)?;
        let inner = deref_type(&recv_ty);
        if let Type::Record { ref name, .. } | Type::Choice { ref name, .. } = inner
            && let Some(&id) = self
                .analysis
                .index
                .methods_by_key
                .get(&(name.clone(), method.to_string()))
            {
                return Some(ResolvedTarget::Decl(self.analysis.index.decls[id].clone()));
            }
        lookup_builtin_method(&inner, method)
    }

    fn fallback_expr_target(&self, expr: &Expr) -> Option<ResolvedTarget> {
        let ty = self.expr_type(expr)?;
        let caps = collect_expr_caps(expr, &self.analysis.index.fn_caps);
        let span = self
            .cursor_tok
            .map(|t| t.span)
            .filter(|s| s.start >= expr.span.start)
            .unwrap_or(expr.span);
        Some(ResolvedTarget::ExprOnly { ty, span, caps })
    }

    fn fallback_expr_target_span(&self, span: Span) -> Option<ResolvedTarget> {
        let ty = self
            .analysis
            .checked
            .as_ref()
            .and_then(|c| c.expr_types.get(&(span.start, span.end)).cloned())?;
        Some(ResolvedTarget::ExprOnly {
            ty,
            span,
            caps: vec![],
        })
    }
}

// ---- Token & Span Search Helpers ----

fn span_contains(span: Span, pos: usize) -> bool {
    pos >= span.start && pos < span.end.max(span.start + 1)
}

pub(crate) fn find_token_at_offset(tokens: &[Token], offset: usize) -> Option<&Token> {
    if let Some(tok) = tokens.iter().find(|t| {
        !matches!(t.kind, TokenKind::Newline | TokenKind::Eof)
            && offset >= t.span.start
            && offset < t.span.end
    }) {
        return Some(tok);
    }
    // Allow cursor right at the end of an identifier token (common editor cursor behavior)
    if offset > 0
        && let Some(tok) = tokens.iter().find(|t| {
            matches!(t.kind, TokenKind::Ident(_)) && t.span.end == offset
        }) {
            return Some(tok);
        }
    None
}

fn find_first_ident_span(tokens: &[Token], range: Span, name: &str) -> Option<Span> {
    tokens
        .iter()
        .find(|t| {
            t.span.start >= range.start
                && t.span.end <= range.end.max(range.start + name.len() + 64)
                && matches!(&t.kind, TokenKind::Ident(s) if s == name)
        })
        .map(|t| t.span)
}

fn find_last_ident_span(tokens: &[Token], range: Span, name: &str) -> Option<Span> {
    tokens
        .iter()
        .rev()
        .find(|t| {
            t.span.start >= range.start
                && t.span.start < range.end
                && matches!(&t.kind, TokenKind::Ident(s) if s == name)
        })
        .map(|t| t.span)
}

fn find_decl_name_span(
    tokens: &[Token],
    range: Span,
    name: &str,
    skip_words: &[&str],
) -> Option<Span> {
    let mut skipped_lead = false;
    for t in tokens {
        if t.span.start < range.start || t.span.start >= range.end {
            continue;
        }
        if let TokenKind::Ident(s) = &t.kind {
            if !skipped_lead && skip_words.iter().any(|w| s.eq_ignore_ascii_case(w)) {
                continue;
            }
            skipped_lead = true;
            if s == name {
                return Some(t.span);
            }
        }
    }
    None
}

fn find_decl_name_span_before(
    tokens: &[Token],
    start: usize,
    before: usize,
    name: &str,
) -> Option<Span> {
    tokens
        .iter()
        .rev()
        .find(|t| {
            t.span.start >= start
                && t.span.end <= before
                && matches!(&t.kind, TokenKind::Ident(s) if s == name)
        })
        .map(|t| t.span)
}

fn find_field_key_span(
    tokens: &[Token],
    lit_start: usize,
    val_start: usize,
    fname: &str,
) -> Option<Span> {
    tokens
        .iter()
        .rev()
        .find(|t| {
            t.span.start >= lit_start
                && t.span.end <= val_start
                && matches!(&t.kind, TokenKind::Ident(s) if s == fname)
        })
        .map(|t| t.span)
}

fn find_method_ident_span(
    tokens: &[Token],
    search_range: std::ops::Range<usize>,
    method: &str,
) -> Option<Span> {
    for idx in (0..tokens.len()).rev() {
        let t = &tokens[idx];
        if t.span.start < search_range.start || t.span.start >= search_range.end {
            continue;
        }
        // `spawn` is a keyword literal in the lexer, so a method named `spawn`
        // arrives as `KwSpawn` rather than `Ident`. Accept it explicitly.
        let is_method_name = match &t.kind {
            TokenKind::Ident(s) => s == method,
            TokenKind::KwSpawn => method == "spawn",
            _ => false,
        };
        if is_method_name {
            let prev_is_dot = idx > 0 && matches!(tokens[idx - 1].kind, TokenKind::Dot);
            let next_is_lparen = tokens
                .get(idx + 1)
                .is_some_and(|nt| matches!(nt.kind, TokenKind::LParen));
            if prev_is_dot && next_is_lparen {
                return Some(t.span);
            }
        }
    }
    None
}

fn find_path_end(tokens: &[Token], start: usize, seg_count: usize) -> Option<usize> {
    if seg_count == 0 {
        return None;
    }
    let mut non_nl = 0usize;
    let target_tokens = seg_count * 2 - 1;
    for t in tokens {
        if t.span.start < start || matches!(t.kind, TokenKind::Newline) {
            continue;
        }
        non_nl += 1;
        if non_nl == target_tokens {
            return Some(t.span.end);
        }
    }
    None
}

// ---- Formatting & Capability Helpers ----

fn deref_type(ty: &Type) -> Type {
    match ty {
        Type::Reference { inner, .. } => deref_type(inner),
        other => other.clone(),
    }
}

fn wrap_param_ownership(mode: OwnershipMode, ty: Type) -> Type {
    match mode {
        OwnershipMode::Borrow => Type::Reference {
            mutable: false,
            inner: Box::new(ty),
        },
        OwnershipMode::BorrowMut => Type::Reference {
            mutable: true,
            inner: Box::new(ty),
        },
        OwnershipMode::Default | OwnershipMode::Owned => ty,
    }
}

fn resolve_annotated_type(ann: &TypeExpr, fallback: &Type) -> Type {
    let t = type_expr_to_type(ann);
    match (&t, fallback) {
        (Type::Record { .. }, _) | (Type::Choice { .. }, _) => t,
        _ => {
            if matches!(fallback, Type::Error | Type::Any | Type::TypeVar(_)) {
                t
            } else if type_has_erased_param(fallback) && !type_has_erased_param(&t) {
                // The value's type was inferred with an erased parameter slot
                // (for example `Channel<Any>` from `Channel::bounded`). The
                // explicit annotation is strictly more precise, so keep it.
                t
            } else {
                fallback.clone()
            }
        }
    }
}

/// True when a type mentions `Any` or an unresolved variable inside a container,
/// which means an explicit annotation can refine it.
fn type_has_erased_param(ty: &Type) -> bool {
    match ty {
        Type::Any | Type::TypeVar(_) => true,
        Type::List(inner) | Type::Set(inner) | Type::Option(inner) | Type::Task(inner)
        | Type::Channel(inner) => type_has_erased_param(inner),
        Type::Map(k, v) => type_has_erased_param(k) || type_has_erased_param(v),
        Type::Result(ok, err) => type_has_erased_param(ok) || type_has_erased_param(err),
        Type::Tuple(elems) => elems.iter().any(type_has_erased_param),
        Type::Reference { inner, .. } => type_has_erased_param(inner),
        _ => false,
    }
}

pub(crate) fn type_expr_to_type(ty: &TypeExpr) -> Type {
    match ty {
        TypeExpr::Unit(_) => Type::Unit,
        TypeExpr::Reference { mutable, inner, .. } => Type::Reference {
            mutable: *mutable,
            inner: Box::new(type_expr_to_type(inner)),
        },
        TypeExpr::Tuple { elements, .. } => {
            Type::Tuple(elements.iter().map(type_expr_to_type).collect())
        }
        TypeExpr::Function { params, ret, .. } => Type::Function {
            params: params.iter().map(type_expr_to_type).collect(),
            ret: Box::new(type_expr_to_type(ret)),
        },
        TypeExpr::Named { name, generics, .. } => match name.as_str() {
            "Integer" => Type::Integer,
            "Float" => Type::Float,
            "Boolean" => Type::Boolean,
            "Character" => Type::Character,
            "String" | "Text" => Type::String,
            "Bytes" => Type::Bytes,
            "Handle" => Type::Handle,
            "Unit" => Type::Unit,
            "Any" => Type::Any,
            "List" => Type::List(Box::new(
                generics.first().map(type_expr_to_type).unwrap_or(Type::Any),
            )),
            "Map" => Type::Map(
                Box::new(generics.first().map(type_expr_to_type).unwrap_or(Type::Any)),
                Box::new(generics.get(1).map(type_expr_to_type).unwrap_or(Type::Any)),
            ),
            "Set" => Type::Set(Box::new(
                generics.first().map(type_expr_to_type).unwrap_or(Type::Any),
            )),
            "Option" => Type::Option(Box::new(
                generics.first().map(type_expr_to_type).unwrap_or(Type::Any),
            )),
            "Result" => Type::Result(
                Box::new(generics.first().map(type_expr_to_type).unwrap_or(Type::Any)),
                Box::new(generics.get(1).map(type_expr_to_type).unwrap_or(Type::String)),
            ),
            "Task" => Type::Task(Box::new(
                generics.first().map(type_expr_to_type).unwrap_or(Type::Any),
            )),
            "Channel" => Type::Channel(Box::new(
                generics.first().map(type_expr_to_type).unwrap_or(Type::Any),
            )),
            "Signal" => Type::Signal(Box::new(
                generics.first().map(type_expr_to_type).unwrap_or(Type::Any),
            )),
            "TaskScope" => Type::TaskScope,
            "CancellationToken" => Type::CancellationToken,
            other => Type::Record {
                name: other.to_string(),
                type_args: generics.iter().map(type_expr_to_type).collect(),
            },
        },
    }
}

fn describe_ownership(ty: &Type, mode: OwnershipMode) -> String {
    match mode {
        OwnershipMode::Borrow => format!("Shared borrow (`&`, Copy handle to `{}`)", ty),
        OwnershipMode::BorrowMut => "Exclusive mutable borrow (`&mut`, non-Copy)".to_string(),
        OwnershipMode::Owned => "Owned (`move` semantics)".to_string(),
        OwnershipMode::Default => match ty {
            Type::Reference { mutable: false, .. } => "Shared borrow (`&`, Copy handle)".into(),
            Type::Reference { mutable: true, .. } => {
                "Exclusive mutable borrow (`&mut`, non-Copy)".into()
            }
            _ if ty.is_copy() => "Copy (trivial bitwise copy)".into(),
            _ => "Move (owned heap/composite value)".into(),
        },
    }
}

fn describe_ret_ownership(ty: &Type) -> String {
    match ty {
        Type::Function { ret, .. } => describe_ownership(ret, OwnershipMode::Default),
        other => describe_ownership(other, OwnershipMode::Default),
    }
}

fn describe_param_mode(mode: OwnershipMode, ty: &Type) -> String {
    match mode {
        OwnershipMode::Borrow => "shared borrow (`&`)".into(),
        OwnershipMode::BorrowMut => "mutable borrow (`&mut`)".into(),
        OwnershipMode::Owned => "owned (`move`)".into(),
        OwnershipMode::Default => {
            if ty.is_copy() {
                "Copy".into()
            } else {
                "Move (owned)".into()
            }
        }
    }
}

fn format_caps(caps: &[Capability]) -> String {
    if caps.is_empty() {
        "None".to_string()
    } else {
        let mut names: Vec<&'static str> = caps.iter().map(|c| c.canonical_name()).collect();
        names.sort_unstable();
        names.dedup();
        names.join(", ")
    }
}

fn capability_description(cap: Capability) -> &'static str {
    match cap {
        Capability::Console => "Console output (`Yield` / `Print`). Granted by default.",
        Capability::FileRead => "Read access to files on disk (`fs::read_file`, `fs::exists`).",
        Capability::FileWrite => "Write/delete access to files on disk (`fs::write_file`, `fs::remove_file`).",
        Capability::Network => "Network requests (`net::http_get`).",
        Capability::SystemEnv => "Access to environment variables and CLI arguments (`sys::env`, `sys::args`).",
        Capability::Process => "Spawning external OS processes (`sys::exec`).",
        Capability::Time => "Wall-clock time and sleeping (`time::now_millis`, `time::sleep_ms`).",
        Capability::Concurrency => "Concurrent tasks and channels (`spawn`, `Channel::new`).",
        Capability::Ffi => "Foreign Function Interface (`extern \"C\" fn ...`).",
        Capability::PythonHost => "Arbitrary host Python execution (`py::eval_json`, `py::call`). Full host-code access, not a sandbox; separate from `Process`.",
    }
}

fn format_fn_sig_from_ast(f: &FnDecl, sema_sig: Option<&FnSig>) -> String {
    if let Some(sig) = sema_sig {
        return format_fn_sig_from_sema(sig);
    }
    let ps = format_ast_params(&f.params, f.return_type.as_ref());
    format!("fn {}({})", f.name, ps)
}

fn format_method_sig_from_ast(owner: &str, m: &FnDecl) -> String {
    let ps: Vec<String> = m
        .params
        .iter()
        .map(|p| {
            let own = match p.ownership {
                OwnershipMode::Borrow => "&",
                OwnershipMode::BorrowMut => "&mut ",
                OwnershipMode::Owned => "own ",
                OwnershipMode::Default => "",
            };
            match &p.ty {
                Some(t) => format!("{}: {}{}", p.name, own, type_expr_to_type(t)),
                None if p.name == "self" => format!("self: {}{}", own, owner),
                None => format!("{}: {}Any", p.name, own),
            }
        })
        .collect();
    let ret = m
        .return_type
        .as_ref()
        .map(type_expr_to_type)
        .unwrap_or(Type::Unit);
    format!("fn {}.{}({}) -> {}", owner, m.name, ps.join(", "), ret)
}

fn format_ast_params(params: &[Param], ret: Option<&TypeExpr>) -> String {
    let ps: Vec<String> = params
        .iter()
        .map(|p| {
            let own = match p.ownership {
                OwnershipMode::Borrow => "&",
                OwnershipMode::BorrowMut => "&mut ",
                OwnershipMode::Owned => "own ",
                OwnershipMode::Default => "",
            };
            match &p.ty {
                Some(t) => format!("{}: {}{}", p.name, own, type_expr_to_type(t)),
                None => format!("{}: {}Any", p.name, own),
            }
        })
        .collect();
    let ret_s = ret.map(type_expr_to_type).unwrap_or(Type::Unit);
    format!("{}) -> {}", ps.join(", "), ret_s)
}

fn format_fn_sig_from_sema(sig: &FnSig) -> String {
    let ps: Vec<String> = sig
        .params
        .iter()
        .map(|(n, o, t)| {
            let own = match o {
                OwnershipMode::Borrow => "&",
                OwnershipMode::BorrowMut => "&mut ",
                OwnershipMode::Owned => "own ",
                OwnershipMode::Default => "",
            };
            format!("{}: {}{}", n, own, t)
        })
        .collect();
    format!("fn {}({}) -> {}", sig.name, ps.join(", "), sig.ret)
}

fn format_record_sig(
    name: &str,
    type_params: &[String],
    fields: &[RecordField],
    def: Option<&RecordDef>,
) -> String {
    let tp = if type_params.is_empty() {
        String::new()
    } else {
        format!("<{}>", type_params.join(", "))
    };
    let fs: Vec<String> = if let Some(d) = def {
        d.fields.iter().map(|(n, t)| format!("{}: {}", n, t)).collect()
    } else {
        fields
            .iter()
            .map(|f| format!("{}: {}", f.name, type_expr_to_type(&f.ty)))
            .collect()
    };
    format!("record {}{} {{ {} }}", name, tp, fs.join(", "))
}

fn format_choice_sig(
    name: &str,
    type_params: &[String],
    variants: &[ChoiceVariant],
    def: Option<&ChoiceDef>,
) -> String {
    let tp = if type_params.is_empty() {
        String::new()
    } else {
        format!("<{}>", type_params.join(", "))
    };
    let vs: Vec<String> = if let Some(d) = def {
        d.variants
            .iter()
            .map(|v| {
                if v.payload.is_empty() {
                    v.name.clone()
                } else {
                    let ps: Vec<String> = v.payload.iter().map(|t| t.to_string()).collect();
                    format!("{}({})", v.name, ps.join(", "))
                }
            })
            .collect()
    } else {
        variants
            .iter()
            .map(|v| {
                if v.payload.is_empty() {
                    v.name.clone()
                } else {
                    let ps: Vec<String> = v
                        .payload
                        .iter()
                        .map(|t| type_expr_to_type(t).to_string())
                        .collect();
                    format!("{}({})", v.name, ps.join(", "))
                }
            })
            .collect()
    };
    format!("choice {}{} {{ {} }}", name, tp, vs.join(", "))
}

// ---- Transitive Capability Analysis ----

fn compute_transitive_caps(stmts: &[Stmt]) -> HashMap<String, Vec<Capability>> {
    let mut direct_caps: HashMap<String, HashSet<Capability>> = HashMap::new();
    let mut call_graph: HashMap<String, HashSet<String>> = HashMap::new();

    for stmt in stmts {
        match &stmt.kind {
            StmtKind::FnDecl(f) => {
                let mut caps = HashSet::new();
                let mut callees = HashSet::new();
                scan_stmts_caps(&f.body, &mut caps, &mut callees);
                direct_caps.insert(f.name.clone(), caps);
                call_graph.insert(f.name.clone(), callees);
            }
            StmtKind::ImplBlock { target, methods, .. } => {
                for m in methods {
                    let key = format!("{}::{}", target, m.name);
                    let mut caps = HashSet::new();
                    let mut callees = HashSet::new();
                    scan_stmts_caps(&m.body, &mut caps, &mut callees);
                    direct_caps.insert(key.clone(), caps);
                    call_graph.insert(key, callees);
                }
            }
            StmtKind::ExternFn { name, .. } => {
                direct_caps.insert(name.clone(), HashSet::from([Capability::Ffi]));
            }
            _ => {}
        }
    }

    // Fixed-point propagation across call edges
    let mut changed = true;
    while changed {
        changed = false;
        let keys: Vec<String> = call_graph.keys().cloned().collect();
        for caller in keys {
            let callees = call_graph.get(&caller).cloned().unwrap_or_default();
            for callee in callees {
                if let Some(callee_caps) = direct_caps.get(&callee).cloned() {
                    let entry = direct_caps.entry(caller.clone()).or_default();
                    for c in callee_caps {
                        if entry.insert(c) {
                            changed = true;
                        }
                    }
                }
            }
        }
    }

    direct_caps
        .into_iter()
        .map(|(k, set)| {
            let mut v: Vec<Capability> = set.into_iter().collect();
            v.sort();
            (k, v)
        })
        .collect()
}

fn scan_stmts_caps(
    stmts: &[Stmt],
    caps: &mut HashSet<Capability>,
    callees: &mut HashSet<String>,
) {
    for s in stmts {
        match &s.kind {
            StmtKind::VarDecl { value, .. }
            | StmtKind::LetPattern { value, .. }
            | StmtKind::ConstDecl { value, .. }
            | StmtKind::Yield(value)
            | StmtKind::Expr(value) => scan_expr_caps(value, caps, callees),
            StmtKind::Assign { target, value, .. } => {
                match target {
                    AssignTarget::Field { object, .. } => scan_expr_caps(object, caps, callees),
                    AssignTarget::Index { object, index, .. } => {
                        scan_expr_caps(object, caps, callees);
                        scan_expr_caps(index, caps, callees);
                    }
                    AssignTarget::Ident(_, _) => {}
                }
                scan_expr_caps(value, caps, callees);
            }
            StmtKind::Return(Some(e)) | StmtKind::Assert { cond: e, .. } => {
                scan_expr_caps(e, caps, callees);
            }
            StmtKind::If {
                cond,
                then_branch,
                else_branch,
            } => {
                scan_expr_caps(cond, caps, callees);
                scan_stmts_caps(then_branch, caps, callees);
                if let Some(eb) = else_branch {
                    scan_stmts_caps(eb, caps, callees);
                }
            }
            StmtKind::While { cond, body } => {
                scan_expr_caps(cond, caps, callees);
                scan_stmts_caps(body, caps, callees);
            }
            StmtKind::Repeat { count, body } => {
                scan_expr_caps(count, caps, callees);
                scan_stmts_caps(body, caps, callees);
            }
            StmtKind::ForEach { iterable, body, .. }
            | StmtKind::ForEachPattern { iterable, body, .. } => {
                scan_expr_caps(iterable, caps, callees);
                scan_stmts_caps(body, caps, callees);
            }
            StmtKind::ForRange {
                start, end, body, ..
            } => {
                scan_expr_caps(start, caps, callees);
                scan_expr_caps(end, caps, callees);
                scan_stmts_caps(body, caps, callees);
            }
            StmtKind::TestBlock { body, .. } => scan_stmts_caps(body, caps, callees),
            _ => {}
        }
    }
}

fn scan_expr_caps(
    expr: &Expr,
    caps: &mut HashSet<Capability>,
    callees: &mut HashSet<String>,
) {
    match &expr.kind {
        ExprKind::Call { callee, args } => {
            let cname = match &callee.kind {
                ExprKind::Ident(n) => Some(n.clone()),
                ExprKind::Path(p) => Some(p.join("::")),
                _ => None,
            };
            if let Some(name) = cname {
                if let Some(cap) = builtin_required_cap(&name) {
                    caps.insert(cap);
                }
                callees.insert(name);
            } else {
                scan_expr_caps(callee, caps, callees);
            }
            for a in args {
                scan_expr_caps(a, caps, callees);
            }
        }
        ExprKind::Binary { left, right, .. } | ExprKind::Range { start: left, end: right, .. } => {
            scan_expr_caps(left, caps, callees);
            scan_expr_caps(right, caps, callees);
        }
        ExprKind::Unary { expr: inner, .. }
        | ExprKind::Borrow { expr: inner, .. }
        | ExprKind::Move(inner)
        | ExprKind::Clone(inner)
        | ExprKind::Try(inner)
        | ExprKind::Await(inner)
        | ExprKind::Cast { expr: inner, .. } => scan_expr_caps(inner, caps, callees),
        ExprKind::IfExpr {
            cond,
            then_expr,
            else_expr,
        } => {
            scan_expr_caps(cond, caps, callees);
            scan_expr_caps(then_expr, caps, callees);
            scan_expr_caps(else_expr, caps, callees);
        }
        ExprKind::MethodCall { receiver, args, .. } => {
            scan_expr_caps(receiver, caps, callees);
            for a in args {
                scan_expr_caps(a, caps, callees);
            }
        }
        ExprKind::FieldAccess { object, .. } => scan_expr_caps(object, caps, callees),
        ExprKind::Index { object, index } => {
            scan_expr_caps(object, caps, callees);
            scan_expr_caps(index, caps, callees);
        }
        ExprKind::List(xs) | ExprKind::Tuple(xs) => {
            for x in xs {
                scan_expr_caps(x, caps, callees);
            }
        }
        ExprKind::Map(ps) => {
            for (k, v) in ps {
                scan_expr_caps(k, caps, callees);
                scan_expr_caps(v, caps, callees);
            }
        }
        ExprKind::RecordLit { fields, .. } => {
            for (_, v) in fields {
                scan_expr_caps(v, caps, callees);
            }
        }
        ExprKind::Lambda { body, .. } => scan_expr_caps(body, caps, callees),
        ExprKind::Match { scrutinee, arms } => {
            scan_expr_caps(scrutinee, caps, callees);
            for a in arms {
                if let Some(g) = &a.guard {
                    scan_expr_caps(g, caps, callees);
                }
                scan_expr_caps(&a.body, caps, callees);
            }
        }
        ExprKind::Block { stmts, tail } => {
            scan_stmts_caps(stmts, caps, callees);
            if let Some(t) = tail {
                scan_expr_caps(t, caps, callees);
            }
        }
        ExprKind::Spawn(stmts) => {
            scan_stmts_caps(stmts, caps, callees);
        }
        _ => {}
    }
}

fn collect_expr_caps(expr: &Expr, fn_caps: &HashMap<String, Vec<Capability>>) -> Vec<Capability> {
    let mut caps = HashSet::new();
    let mut callees = HashSet::new();
    scan_expr_caps(expr, &mut caps, &mut callees);
    for c in callees {
        if let Some(fc) = fn_caps.get(&c) {
            for cap in fc {
                caps.insert(*cap);
            }
        }
    }
    let mut out: Vec<Capability> = caps.into_iter().collect();
    out.sort();
    out
}

fn builtin_required_cap(name: &str) -> Option<Capability> {
    syla_sema::lookup_builtin_function(name).and_then(|sig| sig.required_cap)
}

fn lookup_builtin_const_ty(name: &str) -> Option<Type> {
    match name {
        "math::PI" | "math::E" => Some(Type::Float),
        "None" | "Option::None" => Some(Type::Option(Box::new(Type::Any))),
        _ => None,
    }
}

fn lookup_builtin_fn_sig(name: &str) -> Option<FnSig> {
    syla_sema::lookup_builtin_function(name).cloned()
}

fn lookup_builtin_method(receiver_ty: &Type, method: &str) -> Option<ResolvedTarget> {
    let mk = |sig_str: String, ret_ty: Type, mutates_receiver: bool| {
        Some(ResolvedTarget::BuiltinMethod {
            receiver_ty: receiver_ty.clone(),
            sig_str,
            ret_ty,
            mutates_receiver,
        })
    };
    match receiver_ty {
        Type::String => match method {
            "len" => mk("fn String.len(&self) -> Integer".into(), Type::Integer, false),
            "uppercase" | "upper" | "lowercase" | "lower" | "trim" => {
                mk(format!("fn String.{}(&self) -> String", method), Type::String, false)
            }
            "contains" | "starts_with" | "ends_with" => mk(
                format!("fn String.{}(&self, pat: &String) -> Boolean", method),
                Type::Boolean,
                false,
            ),
            "split" => mk(
                "fn String.split(&self, sep: &String) -> List<String>".into(),
                Type::List(Box::new(Type::String)),
                false,
            ),
            "replace" => mk(
                "fn String.replace(&self, from: &String, to: &String) -> String".into(),
                Type::String,
                false,
            ),
            "lines" => mk(
                "fn String.lines(&self) -> List<String>".into(),
                Type::List(Box::new(Type::String)),
                false,
            ),
            "repeat" => mk(
                "fn String.repeat(&self, count: Integer) -> String".into(),
                Type::String,
                false,
            ),
            "pad_left" | "pad_right" => mk(
                format!("fn String.{}(&self, width: Integer, pad: &String) -> String", method),
                Type::String,
                false,
            ),
            "index_of" => mk(
                "fn String.index_of(&self, sub: &String) -> Option<Integer>".into(),
                Type::Option(Box::new(Type::Integer)),
                false,
            ),
            _ => None,
        },
        Type::Bytes => match method {
            "len" => mk("fn Bytes.len(&self) -> Integer".into(), Type::Integer, false),
            "is_empty" => mk("fn Bytes.is_empty(&self) -> Boolean".into(), Type::Boolean, false),
            "get" => mk("fn Bytes.get(&self, index: Integer) -> Option<Integer>".into(), Type::Option(Box::new(Type::Integer)), false),
            "slice" => mk("fn Bytes.slice(&self, start: Integer, end: Integer) -> Result<Bytes, String>".into(), Type::Result(Box::new(Type::Bytes), Box::new(Type::String)), false),
            "concat" => mk("fn Bytes.concat(&self, other: Bytes) -> Bytes".into(), Type::Bytes, false),
            "to_text" => mk("fn Bytes.to_text(&self) -> Result<String, String>".into(), Type::Result(Box::new(Type::String), Box::new(Type::String)), false),
            "hex" => mk("fn Bytes.hex(&self) -> String".into(), Type::String, false),
            _ => None,
        },
        Type::List(elem) => match method {
            "len" => mk("fn List.len(&self) -> Integer".into(), Type::Integer, false),
            "is_empty" => mk("fn List.is_empty(&self) -> Boolean".into(), Type::Boolean, false),
            "push" => mk(format!("fn List.push(&mut self, item: {}) -> Unit", elem), Type::Unit, true),
            "pop" => mk(format!("fn List.pop(&mut self) -> Option<{}>", elem), Type::Option(elem.clone()), true),
            "contains" => mk(format!("fn List.contains(&self, item: &{}) -> Boolean", elem), Type::Boolean, false),
            "reverse" | "sort" => mk(format!("fn List.{}(&self) -> List<{}>", method, elem), Type::List(elem.clone()), false),
            "join" => mk("fn List.join(&self, sep: &String) -> String".into(), Type::String, false),
            "map" => mk("fn List.map(&self, f: fn(T) -> U) -> List<U>".into(), Type::List(Box::new(Type::Any)), false),
            "filter" => mk(format!("fn List.filter(&self, f: fn(&{}) -> Boolean) -> List<{}>", elem, elem), Type::List(elem.clone()), false),
            _ => None,
        },
        Type::Map(k, v) => match method {
            "len" => mk("fn Map.len(&self) -> Integer".into(), Type::Integer, false),
            "is_empty" => mk("fn Map.is_empty(&self) -> Boolean".into(), Type::Boolean, false),
            "contains_key" => mk(format!("fn Map.contains_key(&self, key: &{}) -> Boolean", k), Type::Boolean, false),
            "get" => mk(format!("fn Map.get(&self, key: &{}) -> Option<{}>", k, v), Type::Option(v.clone()), false),
            "insert" => mk(format!("fn Map.insert(&mut self, key: {}, value: {}) -> Unit", k, v), Type::Unit, true),
            "remove" => mk(format!("fn Map.remove(&mut self, key: &{}) -> Option<{}>", k, v), Type::Option(v.clone()), true),
            "keys" => mk(format!("fn Map.keys(&self) -> List<{}>", k), Type::List(k.clone()), false),
            "values" => mk(format!("fn Map.values(&self) -> List<{}>", v), Type::List(v.clone()), false),
            "entries" => mk(
                format!("fn Map.entries(&self) -> List<({}, {})>", k, v),
                Type::List(Box::new(Type::Tuple(vec![(**k).clone(), (**v).clone()]))),
                false,
            ),
            _ => None,
        },
        Type::Set(elem) => {
            match method {
                "insert" => mk(format!("fn Set.insert(&mut self, item: {}) -> Boolean", elem), Type::Boolean, true),
                "contains" => mk(format!("fn Set.contains(&self, item: &{}) -> Boolean", elem), Type::Boolean, false),
                "remove" => mk(format!("fn Set.remove(&mut self, item: &{}) -> Boolean", elem), Type::Boolean, true),
                "len" => mk("fn Set.len(&self) -> Integer".into(), Type::Integer, false),
                "is_empty" => mk("fn Set.is_empty(&self) -> Boolean".into(), Type::Boolean, false),
                "to_list" => mk(format!("fn Set.to_list(&self) -> List<{}>", elem), Type::List(elem.clone()), false),
                _ => None,
            }
        }
        // Rendered from the authoritative table shared with `syla_sema`, so an
        // editor can never offer (or describe) a method the compiler rejects.
        Type::Channel(elem) => match syla_types::channel_method(method) {
            Some(spec) => {
                let result_ty = match spec.result {
                    syla_types::BuiltinMethodResult::Unit => Type::Unit,
                    syla_types::BuiltinMethodResult::Boolean => Type::Boolean,
                    syla_types::BuiltinMethodResult::Integer => Type::Integer,
                    syla_types::BuiltinMethodResult::OptionInteger => {
                        Type::Option(Box::new(Type::Integer))
                    }
                    syla_types::BuiltinMethodResult::Element => (**elem).clone(),
                    syla_types::BuiltinMethodResult::ResultUnitString => {
                        Type::Result(Box::new(Type::Unit), Box::new(Type::String))
                    }
                    syla_types::BuiltinMethodResult::ResultElementString => {
                        Type::Result(elem.clone(), Box::new(Type::String))
                    }
                    syla_types::BuiltinMethodResult::ResultOptionElementString => Type::Result(
                        Box::new(Type::Option(elem.clone())),
                        Box::new(Type::String),
                    ),
                    syla_types::BuiltinMethodResult::BytesResult => Type::Bytes,
                    syla_types::BuiltinMethodResult::ResultBytesString => {
                        Type::Result(Box::new(Type::Bytes), Box::new(Type::String))
                    }
                    syla_types::BuiltinMethodResult::ResultStringString => {
                        Type::Result(Box::new(Type::String), Box::new(Type::String))
                    }
                    syla_types::BuiltinMethodResult::StringResult => Type::String,
                };
                mk(
                    syla_types::channel_method_signature(spec, elem),
                    result_ty,
                    false,
                )
            }
            None => None,
        },
        Type::TaskScope => match method {
            "spawn" => mk("fn TaskScope.spawn(&self, worker: fn() -> T) -> Task<T>".into(), Type::Task(Box::new(Type::Any)), false),
            "cancel" => mk("fn TaskScope.cancel(&self) -> Boolean".into(), Type::Boolean, false),
            "is_cancelled" => mk("fn TaskScope.is_cancelled(&self) -> Boolean".into(), Type::Boolean, false),
            "token" => mk("fn TaskScope.token(&self) -> CancellationToken".into(), Type::CancellationToken, false),
            "active_tasks" => mk("fn TaskScope.active_tasks(&self) -> Integer".into(), Type::Integer, false),
            _ => None,
        },
        Type::CancellationToken => match method {
            "cancel" => mk("fn CancellationToken.cancel(&self) -> Boolean".into(), Type::Boolean, false),
            "is_cancelled" => mk("fn CancellationToken.is_cancelled(&self) -> Boolean".into(), Type::Boolean, false),
            "check" => mk("fn CancellationToken.check(&self) -> Result<Unit, String>".into(), Type::Result(Box::new(Type::Unit), Box::new(Type::String)), false),
            "child" => mk("fn CancellationToken.child(&self) -> CancellationToken".into(), Type::CancellationToken, false),
            "run" => mk("fn CancellationToken.run(&self, body: fn() -> T) -> T".into(), Type::Any, false),
            _ => None,
        },
        Type::Option(inner) => match method {
            "is_some" | "is_none" => mk(format!("fn Option.{}(&self) -> Boolean", method), Type::Boolean, false),
            "unwrap" => mk(format!("fn Option.unwrap(&self) -> {}", inner), (**inner).clone(), false),
            "unwrap_or" => mk(format!("fn Option.unwrap_or(&self, default: {}) -> {}", inner, inner), (**inner).clone(), false),
            "map" => mk(format!("fn Option.map(&self, f: fn({}) -> U) -> Option<U>", inner), Type::Option(Box::new(Type::Any)), false),
            "and_then" => mk(format!("fn Option.and_then(&self, f: fn({}) -> Option<U>) -> Option<U>", inner), Type::Option(Box::new(Type::Any)), false),
            _ => None,
        },
        Type::Result(ok, err) => match method {
            "is_ok" | "is_err" => mk(format!("fn Result.{}(&self) -> Boolean", method), Type::Boolean, false),
            "unwrap" => mk(format!("fn Result.unwrap(&self) -> {}", ok), (**ok).clone(), false),
            "unwrap_or" => mk(format!("fn Result.unwrap_or(&self, default: {}) -> {}", ok, ok), (**ok).clone(), false),
            "map" => mk(format!("fn Result.map(&self, f: fn({}) -> U) -> Result<U, {}>", ok, err), Type::Result(Box::new(Type::Any), err.clone()), false),
            "map_err" => mk(format!("fn Result.map_err(&self, f: fn({}) -> E2) -> Result<{}, E2>", err, ok), Type::Result(ok.clone(), Box::new(Type::Any)), false),
            "and_then" => mk(format!("fn Result.and_then(&self, f: fn({}) -> Result<U, {}>) -> Result<U, {}>", ok, err, err), Type::Result(Box::new(Type::Any), err.clone()), false),
            _ => None,
        },
        _ => None,
    }
}
