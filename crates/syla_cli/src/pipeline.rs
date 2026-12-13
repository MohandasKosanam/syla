//! Unified SYLA compilation pipeline, local module resolution, and source formatter.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use crate::cache::{
    self, BuildCache, CacheCompileReport, CachedIrArtifact, compute_policy_hash, emit_ir_trace,
    emit_summary_trace, load_or_parse_module, sha256_hex,
};
use crate::manifest::SylaManifest;
use crate::pkg;
use crate::timing::{PhaseTimings, Timer};
use syla_ast::*;
use syla_diagnostics::{Diagnostic, DiagnosticBag, FileId, SourceMap};
use syla_ir::{IrModule, lower};
use syla_lexer::{Token, tokenize_with_comments};
use syla_opt::{OptLevel, optimize};
use syla_parser::parse_with_comments;
use syla_safety::verify;
use syla_sema::analyze;
use syla_types::Capability;

pub struct CompilationUnit {
    pub source_map: SourceMap,
    pub tokens: Vec<Token>,
    pub program: Program,
    pub ir: Option<IrModule>,
    pub diagnostics: DiagnosticBag,
    /// Per-phase wall-clock durations for this compilation. Always recorded;
    /// reported only when `SYLA_TIMINGS` is set (see `crate::timing`).
    pub timings: PhaseTimings,
    /// Per-module incremental cache hit/miss telemetry for this compilation.
    #[allow(dead_code)]
    pub cache_report: CacheCompileReport,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FormatStyle {
    Preserve,
    English,
    Conventional,
}

pub fn compile_source(name: &str, source: &str, opt: OptLevel) -> CompilationUnit {
    compile_with_base(name, source, None, None, None, opt)
}

pub fn compile_source_in_dir(
    name: &str,
    source: &str,
    base_dir: Option<&Path>,
    opt: OptLevel,
) -> CompilationUnit {
    compile_with_base(name, source, base_dir, None, None, opt)
}

pub fn compile_file(path: &Path, opt: OptLevel) -> Result<CompilationUnit, String> {
    let manifest = SylaManifest::discover(path)?;
    compile_file_with_manifest(path, opt, manifest.as_ref())
}

pub fn compile_file_with_manifest(
    path: &Path,
    opt: OptLevel,
    manifest: Option<&SylaManifest>,
) -> Result<CompilationUnit, String> {
    let content = std::fs::read_to_string(path)
        .map_err(|e| format!("Failed to read `{}`: {}", path.display(), e))?;
    let base_dir = Some(
        path.parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."))
            .to_path_buf(),
    );
    let cache = if BuildCache::disabled_by_env() {
        None
    } else {
        BuildCache::for_entry(path, manifest)
    };
    Ok(compile_with_base(
        &path.display().to_string(),
        &content,
        base_dir.as_deref(),
        manifest,
        cache.as_ref(),
        opt,
    ))
}

fn remap_span_file_id(span: &mut syla_diagnostics::Span, fid: FileId) {
    span.file_id = fid;
}

fn remap_tokens_file_id(tokens: &mut [Token], fid: FileId) {
    for t in tokens {
        remap_span_file_id(&mut t.span, fid);
    }
}

fn remap_comments_file_id(comments: &mut [syla_lexer::Comment], fid: FileId) {
    for c in comments {
        remap_span_file_id(&mut c.span, fid);
    }
}

fn remap_diags_file_id(diags: &mut [Diagnostic], fid: FileId) {
    for d in diags {
        remap_span_file_id(&mut d.span, fid);
        for lbl in &mut d.labels {
            remap_span_file_id(&mut lbl.span, fid);
        }
    }
}

fn normalize_module_key(cache: Option<&BuildCache>, path: &Path, fallback_name: &str) -> String {
    if let Some(c) = cache
        && let Ok(canon) = std::fs::canonicalize(path)
    {
        return canon
            .strip_prefix(c.root())
            .map(|p| p.to_string_lossy().replace('\\', "/"))
            .unwrap_or_else(|_| canon.to_string_lossy().replace('\\', "/"));
    }
    fallback_name.replace('\\', "/")
}

fn compile_with_base(
    name: &str,
    source: &str,
    base_dir: Option<&Path>,
    manifest: Option<&SylaManifest>,
    cache: Option<&BuildCache>,
    opt: OptLevel,
) -> CompilationUnit {
    let total_timer = Timer::start();
    let mut timings = PhaseTimings::default();
    let mut cache_report = CacheCompileReport {
        enabled: cache.is_some(),
        ..Default::default()
    };
    let mut sm = SourceMap::new();
    let mut bag = DiagnosticBag::new();
    let fid = sm.add_file(name, source);
    if syla_diagnostics::is_legacy_source_path(Path::new(name)) {
        bag.push(
            Diagnostic::warning(
                "W0001",
                "Deprecated `.syl` source file extension",
                format!(
                    "File `{}` uses legacy extension `.syl`; `.syla` is canonical.",
                    name
                ),
                syla_diagnostics::Span::new(fid, 0, 0),
            )
            .with_help("Rename the file extension from `.syl` to `.syla`."),
        );
    }
    let root_key = normalize_module_key(cache, Path::new(name), name);
    let root_sha = sha256_hex(source.as_bytes());

    let lex_timer = Timer::start();
    let (mut toks, mut lex_diags, mut comments) = if cache.is_some() {
        let (cached_mod, hit) =
            load_or_parse_module(cache, &root_key, &root_sha, source, true, true);
        if hit {
            cache_report.parsed_hits += 1;
            cache_report.hit_modules.push(root_key.clone());
        } else {
            cache_report.parsed_misses += 1;
            cache_report.missed_modules.push(root_key.clone());
        }
        (
            cached_mod.tokens,
            cached_mod.lex_diagnostics,
            cached_mod.comments,
        )
    } else {
        tokenize_with_comments(fid, source)
    };
    remap_tokens_file_id(&mut toks, fid);
    remap_comments_file_id(&mut comments, fid);
    remap_diags_file_id(&mut lex_diags, fid);
    timings.lex = lex_timer.stop();
    bag.extend(lex_diags);
    let parse_timer = Timer::start();
    let parsed = parse_with_comments(&toks, comments);
    timings.parse = parse_timer.stop();
    bag.extend(parsed.diagnostics);

    let modules_timer = Timer::start();
    let mut program = parsed.program;
    let mut dep_search_paths = Vec::new();
    let mut dep_roots = BTreeMap::new();
    let mut dep_entries = BTreeMap::new();
    if let Some(m) = manifest
        && !m.dependencies.is_empty() {
            match pkg::resolve_and_audit(m) {
                Ok((graph, violations)) => {
                    dep_search_paths = graph.search_paths;
                    dep_roots = graph.package_roots;
                    dep_entries = graph.package_entries;
                    for v in violations {
                        bag.push(
                            Diagnostic::error(
                                "E0403",
                                "Transitive dependency capability violation",
                                format!(
                                    "Dependency package `{}` requires capability `{}`: {}",
                                    v.package_name,
                                    v.capability.canonical_name(),
                                    v.reason
                                ),
                                syla_diagnostics::Span::dummy(),
                            )
                            .with_help(format!(
                                "Grant `{}` in root `{}` `[capabilities].allow` or remove dependency `{}`.",
                                v.capability.canonical_name(),
                                m.manifest_path.display(),
                                v.package_name
                            )),
                        );
                    }
                }
                Err(e) => {
                    bag.push(Diagnostic::error(
                        "E0120",
                        "Package dependency resolution failed",
                        e,
                        syla_diagnostics::Span::dummy(),
                    ));
                }
            }
        }

    let root_mod_name = program.module_name.clone().unwrap_or_else(|| {
        Path::new(name)
            .file_stem()
            .and_then(|s| s.to_str())
            .filter(|s| !s.is_empty())
            .unwrap_or("main")
            .to_string()
    });
    program.file_modules.insert(fid.0, root_mod_name.clone());

    if let Some(dir) = base_dir {
        let mut load_state = ModuleLoadState::default();
        if let Ok(abs) = std::fs::canonicalize(Path::new(name))
            .or_else(|_| std::fs::canonicalize(dir.join(name)))
        {
            load_state.loaded.insert(abs.clone(), (fid.0, root_mod_name));
            load_state.active_stack.push(abs);
        }
        let mut search_paths = Vec::new();
        if let Some(m) = manifest {
            search_paths.extend(m.module_paths.iter().cloned());
            search_paths.push(m.root_dir.clone());
        }
        search_paths.extend(dep_search_paths);
        let mut mod_ctx = ModuleSearchCtx {
            search_paths: &search_paths,
            dep_roots: &dep_roots,
            dep_entries: &dep_entries,
            cache,
            cache_report: &mut cache_report,
        };
        resolve_local_modules(
            &mut program,
            dir,
            &mut mod_ctx,
            &mut sm,
            &mut bag,
            &mut load_state,
        );
    }

    if let Some(m) = manifest {
        enforce_manifest_edition(&mut program, m, &mut bag);
    }
    timings.modules = modules_timer.stop();

    if bag.has_errors() {
        timings.total = total_timer.stop();
        if cache.is_some() {
            emit_summary_trace(&cache_report);
        }
        return CompilationUnit {
            source_map: sm,
            tokens: toks,
            program,
            ir: None,
            diagnostics: bag,
            timings,
            cache_report,
        };
    }

    let ir_cache_keys = if let Some(c) = cache {
        cache::resolve_transitive_dep_graph(Path::new(name), manifest, Some(c), false, false)
            .ok()
            .map(|graph| {
                let edition = program
                    .edition
                    .as_deref()
                    .or_else(|| manifest.map(|m| m.package.edition.as_str()))
                    .unwrap_or("2026")
                    .to_string();
                let policy_hash = compute_policy_hash(c.root(), manifest);
                let slot = BuildCache::ir_slot_key(&graph.entry_key, opt);
                (c, slot, graph.entry_key, graph.transitive_hash, edition, policy_hash)
            })
    } else {
        None
    };

    if let Some((c, ref slot, ref entry_key, ref trans_hash, ref edition, ref policy_hash)) =
        ir_cache_keys
        && let Some(cached_ir) =
            c.load_ir_artifact(slot, entry_key, trans_hash, edition, policy_hash, opt)
    {
        cache_report.ir_hits += 1;
        emit_ir_trace(true, entry_key, &format!("hash={}", &trans_hash[..12]));
        emit_summary_trace(&cache_report);
        bag.extend(cached_ir.warnings);
        timings.total = total_timer.stop();
        return CompilationUnit {
            source_map: sm,
            tokens: toks,
            program,
            ir: Some(cached_ir.ir),
            diagnostics: bag,
            timings,
            cache_report,
        };
    }

    if let Some((_, _, ref entry_key, ref trans_hash, _, _)) = ir_cache_keys {
        cache_report.ir_misses += 1;
        emit_ir_trace(false, entry_key, &format!("hash={}", &trans_hash[..12]));
    }

    let sema_timer = Timer::start();
    let checked = analyze(&program);
    timings.sema = sema_timer.stop();
    let pre_sema_diag_count = bag.items().len();
    bag.extend(checked.diagnostics.clone());
    if let Some(m) = manifest {
        enforce_manifest_capabilities(&checked.program, m, &mut bag);
    }
    if bag.has_errors() {
        timings.total = total_timer.stop();
        if cache.is_some() {
            emit_summary_trace(&cache_report);
        }
        return CompilationUnit {
            source_map: sm,
            tokens: toks,
            program,
            ir: None,
            diagnostics: bag,
            timings,
            cache_report,
        };
    }

    let safety_timer = Timer::start();
    let safety = verify(&checked);
    timings.safety = safety_timer.stop();
    bag.extend(safety.diagnostics);
    if bag.has_errors() {
        timings.total = total_timer.stop();
        if cache.is_some() {
            emit_summary_trace(&cache_report);
        }
        return CompilationUnit {
            source_map: sm,
            tokens: toks,
            program,
            ir: None,
            diagnostics: bag,
            timings,
            cache_report,
        };
    }

    let lower_timer = Timer::start();
    let mut ir = lower(&checked);
    timings.lower = lower_timer.stop();
    let optimize_timer = Timer::start();
    optimize(&mut ir, opt);
    timings.optimize = optimize_timer.stop();

    // Structural IR verification (SYLA-006): every backend reads this module, so a
    // malformed one is a compiler defect rather than a program error. Verify what
    // optimization produced, before any backend or emitter can consume it.
    if let Err(violations) = syla_ir::verify::verify(&ir) {
        for violation in violations {
            bag.push(
                Diagnostic::error(
                    "E0900",
                    "Internal compiler error",
                    format!("lowered IR is malformed: {}", violation),
                    syla_diagnostics::Span {
                        file_id: fid,
                        start: 0,
                        end: 0,
                    },
                )
                .with_note(
                    "This is a compiler defect, not a problem with your program. Please report it with the program and the compiler version (`syla --version`).",
                ),
            );
        }
        timings.total = total_timer.stop();
        if cache.is_some() {
            emit_summary_trace(&cache_report);
        }
        return CompilationUnit {
            source_map: sm,
            tokens: toks,
            program,
            ir: None,
            diagnostics: bag,
            timings,
            cache_report,
        };
    }

    if let Some((c, ref slot, ref entry_key, ref trans_hash, ref edition, ref policy_hash)) =
        ir_cache_keys
    {
        let post_warnings = bag.items()[pre_sema_diag_count..].to_vec();
        let artifact = CachedIrArtifact {
            entry_key: entry_key.clone(),
            transitive_hash: trans_hash.clone(),
            edition: edition.clone(),
            policy_hash: policy_hash.clone(),
            opt_level: opt,
            warnings: post_warnings,
            ir: ir.clone(),
        };
        let _ = c.store_ir_artifact(slot, &artifact);
    }

    if cache.is_some() {
        emit_summary_trace(&cache_report);
    }
    timings.total = total_timer.stop();

    CompilationUnit {
        source_map: sm,
        tokens: toks,
        program,
        ir: Some(ir),
        diagnostics: bag,
        timings,
        cache_report,
    }
}

fn enforce_manifest_edition(
    program: &mut Program,
    manifest: &SylaManifest,
    bag: &mut DiagnosticBag,
) {
    if program.edition.is_none() {
        program.edition = Some(manifest.package.edition.clone());
    }
    for stmt in &program.statements {
        if let StmtKind::EditionDecl(ed) = &stmt.kind
            && ed != &manifest.package.edition {
                bag.push(
                    Diagnostic::error(
                        "E0160",
                        "Edition mismatch",
                        format!(
                            "Source declares `Edition {}`, which mismatches `edition = {:?}` in `{}`.",
                            ed,
                            manifest.package.edition,
                            manifest.manifest_path.display()
                        ),
                        stmt.span,
                    )
                    .with_help(format!(
                        "Change the source declaration to `Edition {}.` or update `syla.toml`.",
                        manifest.package.edition
                    )),
                );
            }
    }
}

fn enforce_manifest_capabilities(
    program: &Program,
    manifest: &SylaManifest,
    bag: &mut DiagnosticBag,
) {
    for stmt in &program.statements {
        enforce_stmt_capabilities(stmt, manifest, bag);
    }
}

fn enforce_stmt_capabilities(stmt: &Stmt, manifest: &SylaManifest, bag: &mut DiagnosticBag) {
    match &stmt.kind {
        StmtKind::RequireCapability { capabilities } => {
            for cap_name in capabilities {
                if let Some(cap) = Capability::from_name(cap_name)
                    && let Err((code, title, msg)) = manifest.check_capability(cap, true) {
                        bag.push(Diagnostic::error(code, title, msg, stmt.span));
                    }
            }
        }
        StmtKind::ExternFn { .. } => {
            if let Err((code, title, msg)) = manifest.check_capability(Capability::Ffi, true) {
                bag.push(Diagnostic::error(code, title, msg, stmt.span));
            }
        }
        StmtKind::Yield(expr) => {
            if manifest.capabilities.deny.contains(&Capability::Console)
                && let Err((code, title, msg)) = manifest.check_capability(Capability::Console, true) {
                    bag.push(Diagnostic::error(code, title, msg, stmt.span));
                }
            enforce_expr_capabilities(expr, manifest, bag);
        }
        StmtKind::ConstDecl { value, .. }
        | StmtKind::VarDecl { value, .. }
        | StmtKind::LetPattern { value, .. }
        | StmtKind::Assign { value, .. }
        | StmtKind::Expr(value)
        | StmtKind::Return(Some(value))
        | StmtKind::Assert { cond: value, .. } => {
            enforce_expr_capabilities(value, manifest, bag);
        }
        StmtKind::FnDecl(f) => {
            for s in &f.body {
                enforce_stmt_capabilities(s, manifest, bag);
            }
        }
        StmtKind::ImplBlock { methods, .. } => {
            for m in methods {
                for s in &m.body {
                    enforce_stmt_capabilities(s, manifest, bag);
                }
            }
        }
        StmtKind::If {
            cond,
            then_branch,
            else_branch,
        } => {
            enforce_expr_capabilities(cond, manifest, bag);
            for s in then_branch {
                enforce_stmt_capabilities(s, manifest, bag);
            }
            if let Some(eb) = else_branch {
                for s in eb {
                    enforce_stmt_capabilities(s, manifest, bag);
                }
            }
        }
        StmtKind::While { cond, body } => {
            enforce_expr_capabilities(cond, manifest, bag);
            for s in body {
                enforce_stmt_capabilities(s, manifest, bag);
            }
        }
        StmtKind::Repeat { count, body } => {
            enforce_expr_capabilities(count, manifest, bag);
            for s in body {
                enforce_stmt_capabilities(s, manifest, bag);
            }
        }
        StmtKind::ForEach { iterable, body, .. }
        | StmtKind::ForEachPattern { iterable, body, .. } => {
            enforce_expr_capabilities(iterable, manifest, bag);
            for s in body {
                enforce_stmt_capabilities(s, manifest, bag);
            }
        }
        StmtKind::ForRange {
            start, end, body, ..
        } => {
            enforce_expr_capabilities(start, manifest, bag);
            enforce_expr_capabilities(end, manifest, bag);
            for s in body {
                enforce_stmt_capabilities(s, manifest, bag);
            }
        }
        StmtKind::TestBlock { body, .. } => {
            for s in body {
                enforce_stmt_capabilities(s, manifest, bag);
            }
        }
        _ => {}
    }
}

fn enforce_expr_capabilities(expr: &Expr, manifest: &SylaManifest, bag: &mut DiagnosticBag) {
    match &expr.kind {
        ExprKind::Spawn(stmts) => {
            if let Err((code, title, msg)) = manifest.check_capability(Capability::Concurrency, true) {
                bag.push(Diagnostic::error(code, title, msg, expr.span));
            }
            for s in stmts {
                enforce_stmt_capabilities(s, manifest, bag);
            }
        }
        ExprKind::Call { callee, args } => {
            let is_channel = match &callee.kind {
                ExprKind::Ident(n) => n == "channel",
                ExprKind::Path(p) => {
                    matches!(
                        p.join("::").as_str(),
                        "Channel::new"
                            | "Channel::bounded"
                            | "TaskScope::run"
                            | "TaskScope::run_limited"
                            | "CancellationToken::new"
                            | "Concurrency::active_tasks"
                            | "Concurrency::max_tasks"
                            | "Concurrency::max_channel_capacity"
                    )
                }
                _ => false,
            };
            if is_channel
                && let Err((code, title, msg)) = manifest.check_capability(Capability::Concurrency, true) {
                    bag.push(Diagnostic::error(code, title, msg, expr.span));
                }
            enforce_expr_capabilities(callee, manifest, bag);
            for a in args {
                enforce_expr_capabilities(a, manifest, bag);
            }
        }
        ExprKind::Binary { left, right, .. } => {
            enforce_expr_capabilities(left, manifest, bag);
            enforce_expr_capabilities(right, manifest, bag);
        }
        ExprKind::Unary { expr: e, .. }
        | ExprKind::Borrow { expr: e, .. }
        | ExprKind::Move(e)
        | ExprKind::Clone(e)
        | ExprKind::Try(e)
        | ExprKind::Await(e)
        | ExprKind::Cast { expr: e, .. }
        | ExprKind::Lambda { body: e, .. } => enforce_expr_capabilities(e, manifest, bag),
        ExprKind::IfExpr {
            cond,
            then_expr,
            else_expr,
        } => {
            enforce_expr_capabilities(cond, manifest, bag);
            enforce_expr_capabilities(then_expr, manifest, bag);
            enforce_expr_capabilities(else_expr, manifest, bag);
        }
        ExprKind::MethodCall { receiver, args, .. } => {
            enforce_expr_capabilities(receiver, manifest, bag);
            for a in args {
                enforce_expr_capabilities(a, manifest, bag);
            }
        }
        ExprKind::FieldAccess { object, .. } => enforce_expr_capabilities(object, manifest, bag),
        ExprKind::Index { object, index } => {
            enforce_expr_capabilities(object, manifest, bag);
            enforce_expr_capabilities(index, manifest, bag);
        }
        ExprKind::List(xs) | ExprKind::Tuple(xs) => {
            for x in xs {
                enforce_expr_capabilities(x, manifest, bag);
            }
        }
        ExprKind::Map(ps) => {
            for (k, v) in ps {
                enforce_expr_capabilities(k, manifest, bag);
                enforce_expr_capabilities(v, manifest, bag);
            }
        }
        ExprKind::RecordLit { fields, .. } => {
            for (_, v) in fields {
                enforce_expr_capabilities(v, manifest, bag);
            }
        }
        ExprKind::Range { start, end, .. } => {
            enforce_expr_capabilities(start, manifest, bag);
            enforce_expr_capabilities(end, manifest, bag);
        }
        ExprKind::Match { scrutinee, arms } => {
            enforce_expr_capabilities(scrutinee, manifest, bag);
            for arm in arms {
                if let Some(g) = &arm.guard {
                    enforce_expr_capabilities(g, manifest, bag);
                }
                enforce_expr_capabilities(&arm.body, manifest, bag);
            }
        }
        ExprKind::Block { stmts, tail } => {
            for s in stmts {
                enforce_stmt_capabilities(s, manifest, bag);
            }
            if let Some(t) = tail {
                enforce_expr_capabilities(t, manifest, bag);
            }
        }
        _ => {}
    }
}

struct ModuleSearchCtx<'a> {
    search_paths: &'a [PathBuf],
    dep_roots: &'a BTreeMap<String, PathBuf>,
    dep_entries: &'a BTreeMap<String, PathBuf>,
    cache: Option<&'a BuildCache>,
    cache_report: &'a mut CacheCompileReport,
}

#[derive(Default)]
struct ModuleLoadState {
    loaded: HashMap<PathBuf, (u32, String)>,
    active_stack: Vec<PathBuf>,
}

fn push_import_edges(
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

fn format_cycle_chain(stack: &[PathBuf], repeating: &Path) -> String {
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

fn resolve_local_modules(
    program: &mut Program,
    base_dir: &Path,
    ctx: &mut ModuleSearchCtx<'_>,
    sm: &mut SourceMap,
    bag: &mut DiagnosticBag,
    state: &mut ModuleLoadState,
) {
    let search_paths = ctx.search_paths;
    let dep_roots = ctx.dep_roots;
    let dep_entries = ctx.dep_entries;
    let mut merged = Vec::new();
    let mut imported_file_modules = BTreeMap::new();
    let mut imported_edges = Vec::new();
    let existing = std::mem::take(&mut program.statements);
    for stmt in existing {
        if let StmtKind::UseModule { ref path, ref alias } = stmt.kind
            && !path.is_empty() && path[0] != "std" && !is_builtin_std_module(&path[0]) {
                let rel_path = syla_diagnostics::build_module_rel_path(path);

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

                let mut resolved_cand: Option<(PathBuf, bool)> = None;
                let mut ambig_err: Option<String> = None;

                match syla_diagnostics::resolve_module_in_dir(base_dir, path) {
                    Ok(Some(res)) => resolved_cand = Some(res),
                    Ok(None) => {}
                    Err(e) => ambig_err = Some(e),
                }
                if ambig_err.is_none()
                    && resolved_cand.is_none()
                    && path.len() == 1
                    && let Some(entry) = dep_entries.get(&path[0])
                    && entry.exists()
                {
                    let is_leg = syla_diagnostics::is_legacy_source_path(entry);
                    resolved_cand = Some((entry.clone(), is_leg));
                }
                if ambig_err.is_none()
                    && resolved_cand.is_none()
                    && path.len() > 1
                    && let Some(dep_root) = dep_roots.get(&path[0])
                {
                    let src_root = dep_root.join("src");
                    match syla_diagnostics::resolve_module_in_dir(&src_root, &path[1..]) {
                        Ok(Some(res)) => resolved_cand = Some(res),
                        Ok(None) => match syla_diagnostics::resolve_module_in_dir(dep_root, &path[1..]) {
                            Ok(Some(res)) => resolved_cand = Some(res),
                            Ok(None) => {}
                            Err(e) => ambig_err = Some(e),
                        },
                        Err(e) => ambig_err = Some(e),
                    }
                }
                if ambig_err.is_none() && resolved_cand.is_none() {
                    for sp in search_paths {
                        match syla_diagnostics::resolve_module_in_dir(sp, path) {
                            Ok(Some(res)) => {
                                resolved_cand = Some(res);
                                break;
                            }
                            Ok(None) => {}
                            Err(e) => {
                                ambig_err = Some(e);
                                break;
                            }
                        }
                    }
                }

                if let Some(err_msg) = ambig_err {
                    bag.push(
                        Diagnostic::error(
                            "E0120",
                            "Ambiguous module file extension",
                            err_msg,
                            stmt.span,
                        )
                        .with_help("Keep only the canonical `.syla` module file and remove or rename legacy `.syl`."),
                    );
                    merged.push(stmt);
                    continue;
                }

                let candidate = if let Some((cand, is_legacy)) = resolved_cand {
                    if is_legacy {
                        bag.push(
                            Diagnostic::warning(
                                "W0001",
                                "Deprecated `.syl` module file extension",
                                format!(
                                    "Module `{}` resolved to legacy `.syl` file `{}`; `.syla` is canonical.",
                                    path.join("::"),
                                    cand.display()
                                ),
                                stmt.span,
                            )
                            .with_help("Rename the module file extension from `.syl` to `.syla`."),
                        );
                    }
                    cand
                } else {
                    base_dir.join(&rel_path)
                };

                if candidate.exists() {
                    // Module paths are logical names: they must resolve inside the project
                    // directory, a configured search path, or a dependency root. The check runs
                    // on the canonicalized path, so neither `..` nor a symlink can escape.
                    if !module_path_is_permitted(&candidate, base_dir, search_paths, dep_roots) {
                        bag.push(
                            Diagnostic::error(
                                "E0122",
                                "Module path escapes the permitted root",
                                format!(
                                    "Module `{}` resolves to `{}`, which is outside the project directory, `[paths].module_paths`, and dependency roots.",
                                    path.join("::"),
                                    candidate.display()
                                ),
                                stmt.span,
                            )
                            .with_help("Move the module inside the permitted roots, or add its directory to `[paths].module_paths` in `syla.toml`."),
                        );
                        merged.push(stmt);
                        continue;
                    }
                    if let Ok(canon) = std::fs::canonicalize(&candidate) {
                        if state.active_stack.contains(&canon) {
                            let chain = format_cycle_chain(&state.active_stack, &canon);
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
                            push_import_edges(
                                &mut imported_edges,
                                stmt.span.file_id.0,
                                path,
                                alias,
                                target_fid,
                                target_mod_name,
                            );
                        } else {
                            match std::fs::read_to_string(&canon) {
                                Ok(mod_src) => {
                                    let fid = sm.add_file(canon.display().to_string(), &mod_src);
                                    let mod_key = normalize_module_key(
                                        ctx.cache,
                                        &canon,
                                        &canon.display().to_string(),
                                    );
                                    let mod_sha = sha256_hex(mod_src.as_bytes());
                                    let (mut toks, mut ldiags, mut mod_comments) = if ctx.cache.is_some() {
                                        let (cached_mod, hit) = load_or_parse_module(
                                            ctx.cache,
                                            &mod_key,
                                            &mod_sha,
                                            &mod_src,
                                            true,
                                            true,
                                        );
                                        if hit {
                                            ctx.cache_report.parsed_hits += 1;
                                            ctx.cache_report.hit_modules.push(mod_key);
                                        } else {
                                            ctx.cache_report.parsed_misses += 1;
                                            ctx.cache_report.missed_modules.push(mod_key);
                                        }
                                        (
                                            cached_mod.tokens,
                                            cached_mod.lex_diagnostics,
                                            cached_mod.comments,
                                        )
                                    } else {
                                        tokenize_with_comments(fid, &mod_src)
                                    };
                                    remap_tokens_file_id(&mut toks, fid);
                                    remap_comments_file_id(&mut mod_comments, fid);
                                    remap_diags_file_id(&mut ldiags, fid);
                                    bag.extend(ldiags);
                                    let mut parsed = parse_with_comments(&toks, mod_comments);
                                    bag.extend(parsed.diagnostics);
                                    let mod_name = parsed.program.module_name.clone().unwrap_or_else(|| {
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
                                    resolve_local_modules(
                                        &mut parsed.program,
                                        sub_dir,
                                        ctx,
                                        sm,
                                        bag,
                                        state,
                                    );
                                    state.active_stack.pop();
                                    imported_file_modules.extend(parsed.program.file_modules);
                                    imported_edges.extend(parsed.program.module_imports);
                                    push_import_edges(
                                        &mut imported_edges,
                                        stmt.span.file_id.0,
                                        path,
                                        alias,
                                        fid.0,
                                        &mod_name,
                                    );
                                    merged.extend(parsed.program.statements);
                                }
                                Err(e) => {
                                    bag.push(Diagnostic::error(
                                        "E0120",
                                        "Module load error",
                                        format!("Failed to load module `{}`: {}", candidate.display(), e),
                                        stmt.span,
                                    ));
                                }
                            }
                        }
                    }
                    merged.push(stmt);
                    continue;
                } else {
                    bag.push(
                        Diagnostic::error(
                            "E0121",
                            "Module not found",
                            format!("Could not find local module `{}` at `{}`.", path.join("::"), candidate.display()),
                            stmt.span,
                        )
                        .with_help("Verify the module path, `[paths].module_paths` in `syla.toml`, or use built-in modules like `std::math`, `std::text`, `std::fs`, `std::json`."),
                    );
                }
            }
        merged.push(stmt);
    }
    program.statements = merged;
    program.file_modules.extend(imported_file_modules);
    program.module_imports.extend(imported_edges);
}

/// True when `candidate` (an existing module file) canonicalizes to a path inside the
/// project directory, a configured `[paths].module_paths` entry, or a dependency root.
///
/// Canonicalization resolves `..` and symlinks first, so a module cannot reach outside the
/// permitted roots through either. Fails closed if canonicalization cannot verify confinement.
fn module_path_is_permitted(
    candidate: &Path,
    base_dir: &Path,
    search_paths: &[PathBuf],
    dep_roots: &BTreeMap<String, PathBuf>,
) -> bool {
    let mut roots: Vec<&Path> = vec![base_dir];
    roots.extend(search_paths.iter().map(PathBuf::as_path));
    roots.extend(dep_roots.values().map(PathBuf::as_path));
    syla_diagnostics::module_path_is_confined(candidate, &roots)
}

pub(crate) fn is_builtin_std_module(name: &str) -> bool {
    matches!(
        name,
        "math" | "text" | "collections" | "fs" | "json" | "time" | "sys" | "net" | "concurrency" | "py" | "path" | "reactive"
    )
}

/// Formats a parsed SYLA program cleanly in the requested syntax style.
pub fn format_program(program: &Program, style: FormatStyle) -> String {
    // Canonical formatting is delegated to the precedence-aware formatter shared
    // with the language server. The conversion styles below are a separate,
    // deliberately simpler rewrite of the same AST.
    if style == FormatStyle::Preserve {
        return syla_lsp::formatter::format_program_preserving_comments(program);
    }
    let mut out = String::new();
    for stmt in &program.statements {
        format_stmt(stmt, 0, style, &mut out);
    }
    out
}

fn format_param(param: &Param) -> String {
    let ownership = match param.ownership {
        OwnershipMode::Default => "",
        OwnershipMode::Owned => "own ",
        OwnershipMode::Borrow => "borrow ",
        OwnershipMode::BorrowMut => "mutably borrow ",
    };
    match &param.ty {
        Some(t) => format!("{}{}: {}", ownership, param.name, format_type(t)),
        None => format!("{}{}", ownership, param.name),
    }
}

fn format_stmt(stmt: &Stmt, indent: usize, style: FormatStyle, out: &mut String) {
    let vis_prefix = match stmt.visibility {
        Visibility::Default => "",
        Visibility::Public => "public ",
        Visibility::Private => "private ",
    };
    if !vis_prefix.is_empty() {
        let pad = "    ".repeat(indent);
        let mut inner = String::new();
        format_stmt_unprefixed(stmt, indent, style, &mut inner);
        out.push_str(&pad);
        out.push_str(vis_prefix);
        out.push_str(inner.strip_prefix(&pad).unwrap_or(&inner));
    } else {
        format_stmt_unprefixed(stmt, indent, style, out);
    }
}

fn format_stmt_unprefixed(stmt: &Stmt, indent: usize, style: FormatStyle, out: &mut String) {
    let pad = "    ".repeat(indent);
    match &stmt.kind {
        StmtKind::EditionDecl(y) => out.push_str(&format!("{}Edition {}.\n", pad, y)),
        StmtKind::ModuleDecl(m) => out.push_str(&format!("{}Module {}.\n", pad, m)),
        StmtKind::UseModule { path, alias } => {
            if let Some(a) = alias {
                out.push_str(&format!("{}Use module {} as {}.\n", pad, path.join("::"), a));
            } else {
                out.push_str(&format!("{}Use module {}.\n", pad, path.join("::")));
            }
        }
        StmtKind::RequireCapability { capabilities } => {
            out.push_str(&format!("{}Require capability {}.\n", pad, capabilities.join(", ")));
        }
        StmtKind::UseExtension { name, version } => {
            if let Some(v) = version {
                out.push_str(&format!("{}Use extension {:?} version {:?}.\n", pad, name, v));
            } else {
                out.push_str(&format!("{}Use extension {:?}.\n", pad, name));
            }
        }
        StmtKind::ConstDecl { name, value, .. } => {
            out.push_str(&format!("{}Define constant {} as {}.\n", pad, name, format_expr(value, style)));
        }
        StmtKind::VarDecl { name, mutable, ty, value, style: orig } => {
            let eff = match style {
                FormatStyle::Preserve => *orig,
                FormatStyle::English => SyntaxStyle::English,
                FormatStyle::Conventional => SyntaxStyle::Conventional,
            };
            let val_s = format_expr(value, style);
            match eff {
                SyntaxStyle::English => {
                    let mut_kw = if *mutable { "mutable " } else { "" };
                    if let Some(t) = ty {
                        out.push_str(&format!("{}Let {}{}: {} be {}.\n", pad, mut_kw, name, format_type(t), val_s));
                    } else {
                        out.push_str(&format!("{}Let {}{} be {}.\n", pad, mut_kw, name, val_s));
                    }
                }
                SyntaxStyle::Conventional | SyntaxStyle::Mathematical => {
                    let mut_kw = if *mutable { "mutable " } else { "" };
                    if let Some(t) = ty {
                        out.push_str(&format!("{}let {}{}: {} = {}.\n", pad, mut_kw, name, format_type(t), val_s));
                    } else {
                        out.push_str(&format!("{}{}{} = {}.\n", pad, mut_kw, name, val_s));
                    }
                }
            }
        }
        StmtKind::LetPattern { pattern, ty, value } => {
            let ty_s = ty
                .as_ref()
                .map(|t| format!(": {}", format_type(t)))
                .unwrap_or_default();
            let val_s = format_expr(value, style);
            if style == FormatStyle::English {
                out.push_str(&format!("{}Let {}{} be {}.\n", pad, format_pat(pattern), ty_s, val_s));
            } else {
                out.push_str(&format!("{}let {}{} = {}.\n", pad, format_pat(pattern), ty_s, val_s));
            }
        }
        StmtKind::Assign { target, op, value } => {
            let t = format_target(target, style);
            let v = format_expr(value, style);
            if let Some(bop) = op {
                out.push_str(&format!("{}{} {}= {}.\n", pad, t, bop.symbol(), v));
            } else if style == FormatStyle::English {
                out.push_str(&format!("{}Set {} to {}.\n", pad, t, v));
            } else {
                out.push_str(&format!("{}{} = {}.\n", pad, t, v));
            }
        }
        StmtKind::Yield(e) => {
            out.push_str(&format!("{}Yield {}.\n", pad, format_expr(e, style)));
        }
        StmtKind::Return(Some(e)) => {
            out.push_str(&format!("{}Return {}.\n", pad, format_expr(e, style)));
        }
        StmtKind::Return(None) => out.push_str(&format!("{}Return.\n", pad)),
        StmtKind::Break => out.push_str(&format!("{}Break.\n", pad)),
        StmtKind::Continue => out.push_str(&format!("{}Continue.\n", pad)),
        StmtKind::If { cond, then_branch, else_branch } => {
            out.push_str(&format!("{}If {} then:\n", pad, format_expr(cond, style)));
            for s in then_branch {
                format_stmt(s, indent + 1, style, out);
            }
            if let Some(eb) = else_branch {
                out.push_str(&format!("{}Else:\n", pad));
                for s in eb {
                    format_stmt(s, indent + 1, style, out);
                }
            }
            out.push_str(&format!("{}End.\n", pad));
        }
        StmtKind::While { cond, body } => {
            out.push_str(&format!("{}While {} do:\n", pad, format_expr(cond, style)));
            for s in body {
                format_stmt(s, indent + 1, style, out);
            }
            out.push_str(&format!("{}End.\n", pad));
        }
        StmtKind::Repeat { count, body } => {
            out.push_str(&format!("{}Repeat {} times:\n", pad, format_expr(count, style)));
            for s in body {
                format_stmt(s, indent + 1, style, out);
            }
            out.push_str(&format!("{}End.\n", pad));
        }
        StmtKind::ForEach { var, iterable, body } => {
            out.push_str(&format!("{}For each {} in {} do:\n", pad, var, format_expr(iterable, style)));
            for s in body {
                format_stmt(s, indent + 1, style, out);
            }
            out.push_str(&format!("{}End.\n", pad));
        }
        StmtKind::ForEachPattern { pattern, iterable, body } => {
            out.push_str(&format!("{}For each {} in {} do:\n", pad, format_pat(pattern), format_expr(iterable, style)));
            for s in body {
                format_stmt(s, indent + 1, style, out);
            }
            out.push_str(&format!("{}End.\n", pad));
        }
        StmtKind::ForRange { var, start, end, inclusive, body } => {
            let inc = if *inclusive { " inclusive" } else { "" };
            out.push_str(&format!(
                "{}For {} from {} to {}{} do:\n",
                pad,
                var,
                format_expr(start, style),
                format_expr(end, style),
                inc
            ));
            for s in body {
                format_stmt(s, indent + 1, style, out);
            }
            out.push_str(&format!("{}End.\n", pad));
        }
        StmtKind::FnDecl(f) => {
            let params: Vec<String> = f.params.iter().map(format_param).collect();
            let ret = f
                .return_type
                .as_ref()
                .map(|t| format!(" returning {}", format_type(t)))
                .unwrap_or_default();
            out.push_str(&format!(
                "{}Define function {}({}){}:\n",
                pad,
                f.name,
                params.join(", "),
                ret
            ));
            for s in &f.body {
                format_stmt(s, indent + 1, style, out);
            }
            out.push_str(&format!("{}End.\n", pad));
        }
        StmtKind::RecordDecl { name, fields, .. } => {
            let fs: Vec<String> = fields
                .iter()
                .map(|f| format!("{}: {}", f.name, format_type(&f.ty)))
                .collect();
            out.push_str(&format!("{}Define record {} with {} End.\n", pad, name, fs.join(", ")));
        }
        StmtKind::ChoiceDecl { name, variants, .. } => {
            let vs: Vec<String> = variants
                .iter()
                .map(|v| {
                    if v.payload.is_empty() {
                        v.name.clone()
                    } else {
                        let ps: Vec<String> = v.payload.iter().map(format_type).collect();
                        format!("{}({})", v.name, ps.join(", "))
                    }
                })
                .collect();
            out.push_str(&format!("{}Define choice {} with {} End.\n", pad, name, vs.join(", ")));
        }
        StmtKind::TestBlock { name, body } => {
            out.push_str(&format!("{}Test {:?}:\n", pad, name));
            for s in body {
                format_stmt(s, indent + 1, style, out);
            }
            out.push_str(&format!("{}End.\n", pad));
        }
        StmtKind::Assert { cond, .. } => {
            out.push_str(&format!("{}Assert {}.\n", pad, format_expr(cond, style)));
        }
        StmtKind::Expr(e) => {
            out.push_str(&format!("{}{}.\n", pad, format_expr(e, style)));
        }
        _ => {}
    }
}

fn format_target(target: &AssignTarget, style: FormatStyle) -> String {
    match target {
        AssignTarget::Ident(n, _) => n.clone(),
        AssignTarget::Field { object, field, .. } => format!("{}.{}", format_expr(object, style), field),
        AssignTarget::Index { object, index, .. } => {
            format!("{}[{}]", format_expr(object, style), format_expr(index, style))
        }
    }
}

fn format_type(ty: &TypeExpr) -> String {
    match ty {
        TypeExpr::Unit(_) => "Unit".into(),
        TypeExpr::Named { name, generics, .. } => {
            if generics.is_empty() {
                name.clone()
            } else {
                let gs: Vec<String> = generics.iter().map(format_type).collect();
                format!("{}<{}>", name, gs.join(", "))
            }
        }
        TypeExpr::Reference { mutable, inner, .. } => {
            if *mutable {
                format!("&mut {}", format_type(inner))
            } else {
                format!("&{}", format_type(inner))
            }
        }
        TypeExpr::Tuple { elements, .. } => {
            let es: Vec<String> = elements.iter().map(format_type).collect();
            format!("({})", es.join(", "))
        }
        TypeExpr::Function { params, ret, .. } => {
            let ps: Vec<String> = params.iter().map(format_type).collect();
            format!("({}) -> {}", ps.join(", "), format_type(ret))
        }
    }
}

fn format_expr(expr: &Expr, style: FormatStyle) -> String {
    match &expr.kind {
        ExprKind::Literal(lit) => match lit {
            Literal::Int(v) => v.to_string(),
            Literal::Float(v) => format!("{}", v),
            Literal::String(s) => format!("{:?}", s),
            Literal::Char(c) => format!("{:?}", c),
            Literal::Bool(b) => b.to_string(),
            Literal::Nothing => "nothing".into(),
        },
        ExprKind::Ident(n) => n.clone(),
        ExprKind::Path(p) => p.join("::"),
        ExprKind::Binary { op, left, right } => {
            let op_str = if style == FormatStyle::English {
                match op {
                    BinaryOp::Add => "plus",
                    BinaryOp::Sub => "minus",
                    BinaryOp::Mul => "multiplied by",
                    BinaryOp::Div => "divided by",
                    BinaryOp::Eq => "equals",
                    BinaryOp::Gt => "is greater than",
                    BinaryOp::Lt => "is less than",
                    _ => op.symbol(),
                }
            } else {
                op.symbol()
            };
            format!("{} {} {}", format_expr(left, style), op_str, format_expr(right, style))
        }
        ExprKind::Unary { op, expr: inner } => match op {
            UnaryOp::Neg => format!("-{}", format_expr(inner, style)),
            UnaryOp::Not => format!("not {}", format_expr(inner, style)),
        },
        ExprKind::IfExpr { cond, then_expr, else_expr } => format!(
            "if {} then {} else {}",
            format_expr(cond, style),
            format_expr(then_expr, style),
            format_expr(else_expr, style)
        ),
        ExprKind::Call { callee, args } => {
            let as_: Vec<String> = args.iter().map(|a| format_expr(a, style)).collect();
            format!("{}({})", format_expr(callee, style), as_.join(", "))
        }
        ExprKind::MethodCall { receiver, method, args } => {
            let as_: Vec<String> = args.iter().map(|a| format_expr(a, style)).collect();
            format!("{}.{}({})", format_expr(receiver, style), method, as_.join(", "))
        }
        ExprKind::FieldAccess { object, field } => format!("{}.{}", format_expr(object, style), field),
        ExprKind::Index { object, index } => format!("{}[{}]", format_expr(object, style), format_expr(index, style)),
        ExprKind::List(xs) => {
            let items: Vec<String> = xs.iter().map(|x| format_expr(x, style)).collect();
            format!("[{}]", items.join(", "))
        }
        ExprKind::Tuple(xs) => {
            let items: Vec<String> = xs.iter().map(|x| format_expr(x, style)).collect();
            format!("({})", items.join(", "))
        }
        ExprKind::Borrow { expr: e, mutable } => {
            if *mutable {
                format!("Mutably borrow {}", format_expr(e, style))
            } else {
                format!("Borrow {}", format_expr(e, style))
            }
        }
        ExprKind::Clone(e) => format!("Clone {}", format_expr(e, style)),
        ExprKind::Move(e) => format!("Move {}", format_expr(e, style)),
        ExprKind::Cast { expr: e, target_type } => format!("{} as {}", format_expr(e, style), format_type(target_type)),
        ExprKind::Map(pairs) => {
            let items: Vec<String> = pairs
                .iter()
                .map(|(k, v)| format!("{}: {}", format_expr(k, style), format_expr(v, style)))
                .collect();
            format!("{{{}}}", items.join(", "))
        }
        ExprKind::RecordLit { name, fields } => {
            let items: Vec<String> = fields
                .iter()
                .map(|(n, v)| format!("{}: {}", n, format_expr(v, style)))
                .collect();
            format!("{} {{ {} }}", name, items.join(", "))
        }
        ExprKind::Range {
            start,
            end,
            inclusive,
        } => {
            let sep = if *inclusive { "..=" } else { ".." };
            format!("{}{}{}", format_expr(start, style), sep, format_expr(end, style))
        }
        ExprKind::Lambda {
            params,
            return_type,
            body,
        } => {
            let ps: Vec<String> = params.iter().map(format_param).collect();
            let ret = match return_type {
                Some(t) => format!(" -> {}", format_type(t)),
                None => String::new(),
            };
            format!("|{}|{} {}", ps.join(", "), ret, format_expr(body, style))
        }
        ExprKind::Match { scrutinee, arms } => {
            let rendered: Vec<String> = arms
                .iter()
                .map(|arm| {
                    let guard = match &arm.guard {
                        Some(g) => format!(" if {}", format_expr(g, style)),
                        None => String::new(),
                    };
                    format!(
                        "{}{} => {}",
                        format_pat(&arm.pattern),
                        guard,
                        format_expr(&arm.body, style)
                    )
                })
                .collect();
            format!(
                "match {} {{ {} }}",
                format_expr(scrutinee, style),
                rendered.join(", ")
            )
        }
        ExprKind::Block { stmts, tail } => {
            let mut out = String::from("{ ");
            for stmt in stmts {
                format_stmt(stmt, 1, style, &mut out);
            }
            if let Some(tail) = tail {
                out.push_str(&format!("{}{}.", "    ", format_expr(tail, style)));
            }
            out.push_str(" }");
            out
        }
        ExprKind::Try(e) => format!("{}?", format_expr(e, style)),
        ExprKind::Spawn(stmts) => {
            let mut out = String::from("spawn { ");
            for stmt in stmts {
                format_stmt(stmt, 1, style, &mut out);
            }
            out.push_str(" }");
            out
        }
        ExprKind::Await(e) => format!("await {}", format_expr(e, style)),
    }
}

fn format_pat(pat: &Pattern) -> String {
    match pat {
        Pattern::Wildcard(_) => "_".into(),
        Pattern::Ident(n, _) => n.clone(),
        Pattern::Tuple(es, _) => {
            let parts: Vec<String> = es.iter().map(format_pat).collect();
            format!("({})", parts.join(", "))
        }
        Pattern::Record { name, fields, .. } => {
            let parts: Vec<String> = fields
                .iter()
                .map(|(k, v)| match v {
                    Pattern::Ident(n, _) if n == k => k.clone(),
                    _ => format!("{}: {}", k, format_pat(v)),
                })
                .collect();
            format!("{} {{ {} }}", name, parts.join(", "))
        }
        Pattern::Variant { path, bindings, .. } => {
            if bindings.is_empty() {
                path.join("::")
            } else {
                let parts: Vec<String> = bindings.iter().map(format_pat).collect();
                format!("{}({})", path.join("::"), parts.join(", "))
            }
        }
        Pattern::Literal(l, _) => format!("{:?}", l),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::manifest::SylaManifest;

    #[test]
    fn manifest_enforces_edition_capabilities_and_module_paths() {
        let base = std::env::temp_dir().join(format!(
            "syla_pipeline_manifest_test_{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        let src_dir = base.join("src");
        let lib_dir = base.join("lib");
        std::fs::create_dir_all(&src_dir).unwrap();
        std::fs::create_dir_all(&lib_dir).unwrap();

        std::fs::write(
            base.join("syla.toml"),
            "[package]\nname = \"proj\"\nversion = \"0.1.0\"\nedition = \"2026\"\nentry = \"src/main.syla\"\n\n[paths]\nmodule_paths = [\"src\", \"lib\"]\n\n[capabilities]\nallow = [\"Console\", \"FileRead\"]\ndeny = [\"Network\"]\n",
        )
        .unwrap();

        std::fs::write(
            lib_dir.join("helper.syla"),
            "Edition 2026.\nfn triple(n: Integer) -> Integer {\n    return n * 3.\n}\n",
        )
        .unwrap();

        // Valid program resolving module across `[paths].module_paths` with allowed FileRead
        let ok_main = src_dir.join("main.syla");
        std::fs::write(
            &ok_main,
            "Edition 2026.\nRequire capability FileRead.\nUse module helper.\nYield triple(7).\n",
        )
        .unwrap();
        let unit = compile_file(&ok_main, OptLevel::Standard).unwrap();
        assert!(!unit.diagnostics.has_errors(), "{}", unit.diagnostics.render_all_human(&unit.source_map));

        // Edition mismatch
        let bad_ed = src_dir.join("bad_ed.syla");
        std::fs::write(&bad_ed, "Edition 2025.\nYield 1.\n").unwrap();
        let unit_ed = compile_file(&bad_ed, OptLevel::Standard).unwrap();
        assert!(unit_ed.diagnostics.items().iter().any(|d| d.code == "E0160"));

        // Capability not in allowlist
        let bad_allow = src_dir.join("bad_allow.syla");
        std::fs::write(&bad_allow, "Edition 2026.\nRequire capability FileWrite.\nYield 1.\n").unwrap();
        let unit_allow = compile_file(&bad_allow, OptLevel::Standard).unwrap();
        assert!(unit_allow.diagnostics.items().iter().any(|d| d.code == "E0401"));

        // Capability in denylist
        let bad_deny = src_dir.join("bad_deny.syla");
        std::fs::write(&bad_deny, "Edition 2026.\nRequire capability Network.\nYield 1.\n").unwrap();
        let unit_deny = compile_file(&bad_deny, OptLevel::Standard).unwrap();
        assert!(unit_deny.diagnostics.items().iter().any(|d| d.code == "E0403"));

        // Manifest discover works from deep child
        let m = SylaManifest::discover(&ok_main).unwrap().unwrap();
        assert_eq!(m.package.name, "proj");

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn end_to_end_set_map_text_combinators_vm_exec() {
        let src = "\
Edition 2026.
Let mutable s: Set<Integer> be Set::new().
s.insert(30).
s.insert(10).
s.insert(20).
let dup = s.insert(10).
Yield dup.
Yield s.contains(20).
Yield s.remove(10).
Yield s.to_list().

Let mutable s2 be collections::set_new().
s2.insert(20).
s2.insert(40).
Yield collections::union(s, s2).to_list().
Yield collections::intersection(s, s2).to_list().

Let mutable m be {\"b\": 2, \"a\": 1}.
Yield m.entries().
Yield m.remove(\"a\").unwrap().
Yield m.is_empty().

Yield text::pad_left(\"7\", 3, \"0\").
Yield text::pad_right(\"7\", 3, \"0\").
Yield \"ha\".repeat(2).
Yield \"x\\ny\".lines().
Yield text::index_of(\"héllo\", \"l\").unwrap_or(-1).

let opt = Some(\"abc\").map(|x| x.len()).and_then(|n| Some(n * 10)).
Yield opt.unwrap().
let r: Result<Integer, Integer> = Err(404).
Yield r.map(|x| x + 1).map_err(|e| \"E\" + to_string(e)).unwrap_or(-1).
";
        let unit = compile_source("stdlib_e2e.syla", src, OptLevel::Standard);
        assert!(
            !unit.diagnostics.has_errors(),
            "{}",
            unit.diagnostics.render_all_human(&unit.source_map)
        );
        let ir = unit.ir.unwrap();
        let res = syla_vm::execute(&ir, syla_stdlib::RuntimePolicy::default(), false).unwrap();
        assert_eq!(
            res.yielded,
            vec![
                "false",
                "true",
                "true",
                "[20, 30]",
                "[20, 30, 40]",
                "[20]",
                "[(\"a\", 1), (\"b\", 2)]",
                "1",
                "false",
                "007",
                "700",
                "haha",
                "[\"x\", \"y\"]",
                "2",
                "30",
                "-1",
            ]
        );
    }

    #[test]
    fn incremental_per_module_cache_hits_misses_and_invalidation() {
        let base = std::env::temp_dir().join(format!(
            "syla_pipeline_inc_cache_unit_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        std::fs::create_dir_all(&base).unwrap();
        std::fs::write(
            base.join("syla.toml"),
            "[package]\nname = \"inc_unit\"\nversion = \"0.1.0\"\nedition = \"2026\"\nentry = \"a.syla\"\n\n[paths]\nmodule_paths = [\".\"]\n\n[capabilities]\nallow = [\"Console\"]\ndeny = []\n",
        )
        .unwrap();
        std::fs::write(
            base.join("d.syla"),
            "Edition 2026.\npublic fn val_d() -> Integer { return 10. }\n",
        )
        .unwrap();
        std::fs::write(
            base.join("b.syla"),
            "Edition 2026.\nUse module d.\npublic fn val_b() -> Integer { return val_d() + 5. }\n",
        )
        .unwrap();
        std::fs::write(
            base.join("c.syla"),
            "Edition 2026.\npublic fn val_c() -> Integer { return 100. }\n",
        )
        .unwrap();
        std::fs::write(
            base.join("a.syla"),
            "Edition 2026.\nUse module b.\nUse module c.\nYield val_b() + val_c().\n",
        )
        .unwrap();
        std::fs::write(
            base.join("sibling.syla"),
            "Edition 2026.\nYield 999.\n",
        )
        .unwrap();

        let a_path = base.join("a.syla");
        let sib_path = base.join("sibling.syla");

        // 1. Cold compile of A -> 4 parsed misses (a, b, d, c), 1 IR miss
        let u1 = compile_file(&a_path, OptLevel::Standard).unwrap();
        assert!(!u1.diagnostics.has_errors());
        assert_eq!(u1.cache_report.parsed_hits, 0);
        assert_eq!(u1.cache_report.parsed_misses, 4);
        assert_eq!(u1.cache_report.ir_hits, 0);
        assert_eq!(u1.cache_report.ir_misses, 1);

        // Cold compile of independent sibling -> 1 parsed miss, 1 IR miss
        let s1 = compile_file(&sib_path, OptLevel::Standard).unwrap();
        assert_eq!(s1.cache_report.parsed_misses, 1);
        assert_eq!(s1.cache_report.ir_misses, 1);

        // 2. Warm compile of A -> 4 parsed hits, 1 IR hit
        let u2 = compile_file(&a_path, OptLevel::Standard).unwrap();
        assert!(!u2.diagnostics.has_errors());
        assert_eq!(u2.cache_report.parsed_hits, 4);
        assert_eq!(u2.cache_report.parsed_misses, 0);
        assert_eq!(u2.cache_report.ir_hits, 1);
        assert_eq!(u2.cache_report.ir_misses, 0);
        let ds = cache::detailed_stats(&base);
        assert_eq!(ds.parsed_entries, 5);
        assert_eq!(ds.ir_entries, 2);

        // 3. Edit transitive leaf D -> D misses parsed (1), A/B/C hit parsed (3), A misses IR (1)
        std::fs::write(
            base.join("d.syla"),
            "Edition 2026.\npublic fn val_d() -> Integer { return 25. }\n",
        )
        .unwrap();
        let u3 = compile_file(&a_path, OptLevel::Standard).unwrap();
        assert!(!u3.diagnostics.has_errors());
        assert_eq!(u3.cache_report.parsed_hits, 3);
        assert_eq!(u3.cache_report.parsed_misses, 1);
        assert_eq!(u3.cache_report.missed_modules, vec!["d.syla".to_string()]);
        assert_eq!(u3.cache_report.ir_hits, 0);
        assert_eq!(u3.cache_report.ir_misses, 1);
        let res3 = syla_vm::execute(u3.ir.as_ref().unwrap(), Default::default(), false).unwrap();
        assert_eq!(res3.yielded, vec!["130"]);

        // Sibling remains a full parsed + IR hit!
        let s2 = compile_file(&sib_path, OptLevel::Standard).unwrap();
        assert_eq!(s2.cache_report.parsed_hits, 1);
        assert_eq!(s2.cache_report.parsed_misses, 0);
        assert_eq!(s2.cache_report.ir_hits, 1);
        assert_eq!(s2.cache_report.ir_misses, 0);

        let _ = std::fs::remove_dir_all(&base);
    }
}
