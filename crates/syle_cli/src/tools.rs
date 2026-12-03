//! Stage 3B developer ecosystem tools for Syle CLI:
//! - `syle doc <path>`: Markdown API & capability documentation generator.
//! - `syle graph <file.syl>`: Mermaid module-import and capability dependency graph.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};

use syle_ast::{Expr, ExprKind, FnDecl, OwnershipMode, Program, Stmt, StmtKind, TypeExpr};
use syle_diagnostics::SourceMap;
use syle_lexer::tokenize;
use syle_parser::parse;
use syle_types::Capability;

use crate::manifest::SyleManifest;

pub fn cmd_doc(args: &[String]) -> i32 {
    let mut target: Option<String> = None;
    let mut out_file: Option<String> = None;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "-o" | "--out" => {
                if i + 1 >= args.len() {
                    eprintln!("Missing output path after `{}`", args[i]);
                    return 1;
                }
                out_file = Some(args[i + 1].clone());
                i += 2;
            }
            "--help" | "-h" => {
                println!("Usage: syle doc [<file_or_dir>] [-o <out.md>]");
                return 0;
            }
            other => {
                target = Some(other.to_string());
                i += 1;
            }
        }
    }

    let md = match generate_docs(target.as_deref()) {
        Ok(m) => m,
        Err(e) => {
            eprintln!("{}", e);
            return 1;
        }
    };

    if let Some(out) = out_file {
        if let Err(e) = fs::write(&out, &md) {
            eprintln!("Failed to write `{}`: {}", out, e);
            return 1;
        }
    } else {
        print!("{}", md);
    }
    0
}

pub fn cmd_graph(args: &[String]) -> i32 {
    let mut target: Option<String> = None;
    let mut out_file: Option<String> = None;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "-o" | "--out" => {
                if i + 1 >= args.len() {
                    eprintln!("Missing output path after `{}`", args[i]);
                    return 1;
                }
                out_file = Some(args[i + 1].clone());
                i += 2;
            }
            "--help" | "-h" => {
                println!("Usage: syle graph [<file.syl>] [-o <out.mmd>]");
                return 0;
            }
            other => {
                target = Some(other.to_string());
                i += 1;
            }
        }
    }

    let mermaid = match generate_mermaid_graph(target.as_deref()) {
        Ok(g) => g,
        Err(e) => {
            eprintln!("{}", e);
            return 1;
        }
    };

    if let Some(out) = out_file {
        if let Err(e) = fs::write(&out, &mermaid) {
            eprintln!("Failed to write `{}`: {}", out, e);
            return 1;
        }
    } else {
        print!("{}", mermaid);
    }
    0
}

fn collect_syl_files_sorted(dir: &Path, out: &mut Vec<PathBuf>) {
    if let Ok(entries) = fs::read_dir(dir) {
        let mut paths: Vec<PathBuf> = entries.filter_map(|e| e.ok().map(|x| x.path())).collect();
        paths.sort();
        for p in paths {
            if p.is_dir() {
                if p.file_name().and_then(|n| n.to_str()) == Some("target") {
                    continue;
                }
                collect_syl_files_sorted(&p, out);
            } else if p.extension().and_then(|e| e.to_str()) == Some("syl") {
                out.push(p);
            }
        }
    }
}

fn resolve_doc_targets(target: Option<&str>) -> Result<(Vec<PathBuf>, Option<SyleManifest>), String> {
    let cwd = std::env::current_dir().map_err(|e| format!("Cannot read CWD: {}", e))?;
    match target {
        Some(raw) => {
            let p = Path::new(raw);
            let manifest = SyleManifest::discover(p)?;
            if p.is_file() {
                Ok((vec![p.to_path_buf()], manifest))
            } else if p.is_dir() {
                let mut files = Vec::new();
                collect_syl_files_sorted(p, &mut files);
                if files.is_empty() {
                    return Err(format!("No `.syl` files found in `{}`", p.display()));
                }
                Ok((files, manifest))
            } else {
                Err(format!("Path `{}` does not exist.", raw))
            }
        }
        None => {
            if let Some(m) = SyleManifest::discover(&cwd)? {
                let mut files = Vec::new();
                collect_syl_files_sorted(&m.root_dir, &mut files);
                if files.is_empty() {
                    let entry = m.entry_path();
                    if entry.is_file() {
                        files.push(entry);
                    }
                }
                Ok((files, Some(m)))
            } else {
                Err("Usage: syle doc <file_or_dir> [-o <out.md>]".to_string())
            }
        }
    }
}

pub fn generate_docs(target: Option<&str>) -> Result<String, String> {
    let (files, manifest) = resolve_doc_targets(target)?;
    let mut out = String::new();

    if let Some(ref m) = manifest {
        let _ = writeln!(out, "# Syle API Documentation — `{}`", m.package.name);
        let _ = writeln!(out);
        let _ = writeln!(
            out,
            "- **Version**: `{}` | **Edition**: `{}` | **Entry**: `{}`",
            m.package.version, m.package.edition, m.package.entry
        );
        if let Some(ref allow) = m.capabilities.allow {
            let names: Vec<&str> = allow.iter().map(|c| c.canonical_name()).collect();
            let _ = writeln!(out, "- **Manifest Allowed Capabilities**: `{}`", names.join(", "));
        }
        if !m.capabilities.deny.is_empty() {
            let names: Vec<&str> = m.capabilities.deny.iter().map(|c| c.canonical_name()).collect();
            let _ = writeln!(out, "- **Manifest Denied Capabilities**: `{}`", names.join(", "));
        }
        let _ = writeln!(out);
    } else {
        let _ = writeln!(out, "# Syle API Documentation");
        let _ = writeln!(out);
    }

    for path in &files {
        let src = fs::read_to_string(path)
            .map_err(|e| format!("Failed to read `{}`: {}", path.display(), e))?;
        let mut sm = SourceMap::new();
        let fid = sm.add_file(path.display().to_string(), &src);
        let (toks, _) = tokenize(fid, &src);
        let parsed = parse(&toks);

        let title = path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("module.syl");
        let _ = writeln!(out, "## Module `{}`", title);
        let _ = writeln!(out);

        let mut req_caps = BTreeSet::new();
        let mut imports = Vec::new();
        let mut records = Vec::new();
        let mut choices = Vec::new();
        let mut functions = Vec::new();
        let mut methods = Vec::new();
        let mut constants = Vec::new();

        for stmt in &parsed.program.statements {
            let doc = extract_leading_doc(&src, stmt.span.start);
            match &stmt.kind {
                StmtKind::RequireCapability { capabilities } => {
                    for c in capabilities {
                        let cname = Capability::from_name(c)
                            .map(|cap| cap.canonical_name().to_string())
                            .unwrap_or_else(|| c.clone());
                        req_caps.insert(cname);
                    }
                }
                StmtKind::UseModule { path, alias } => {
                    let mod_path = path.join("::");
                    if let Some(al) = alias {
                        imports.push(format!("`{}` as `{}`", mod_path, al));
                    } else {
                        imports.push(format!("`{}`", mod_path));
                    }
                }
                StmtKind::RecordDecl {
                    name,
                    type_params,
                    fields,
                } => {
                    records.push((name, type_params, fields, doc));
                }
                StmtKind::ChoiceDecl {
                    name,
                    type_params,
                    variants,
                } => {
                    choices.push((name, type_params, variants, doc));
                }
                StmtKind::FnDecl(f) => {
                    functions.push((f, doc));
                }
                StmtKind::ExternFn {
                    abi,
                    name,
                    params,
                    return_type,
                    ..
                } => {
                    req_caps.insert("Ffi".to_string());
                    constants.push((
                        format!("extern \"{}\" fn {}", abi, format_sig_parts(name, &[], params, return_type.as_ref())),
                        doc,
                    ));
                }
                StmtKind::ImplBlock { target, methods: ms } => {
                    for m in ms {
                        let mdoc = extract_leading_doc(&src, m.span.start);
                        methods.push((target.as_str(), m, mdoc));
                    }
                }
                StmtKind::ConstDecl { name, ty, .. } => {
                    let tstr = ty
                        .as_ref()
                        .map(format_type_expr)
                        .unwrap_or_else(|| "inferred".to_string());
                    constants.push((format!("constant `{}: {}`", name, tstr), doc));
                }
                _ => {}
            }
        }

        // Also include inferred capabilities used inside expressions/statements
        for cap in infer_program_capabilities(&parsed.program) {
            req_caps.insert(cap.canonical_name().to_string());
        }

        if req_caps.is_empty() {
            let _ = writeln!(out, "- **Capabilities**: `Console` (pure)");
        } else {
            let caps_list: Vec<String> = req_caps.into_iter().collect();
            let _ = writeln!(out, "- **Required Capabilities**: `{}`", caps_list.join("`, `"));
        }
        if !imports.is_empty() {
            let _ = writeln!(out, "- **Imports**: {}", imports.join(", "));
        }
        let _ = writeln!(out);

        if !records.is_empty() {
            let _ = writeln!(out, "### Records");
            for (name, tps, fields, doc) in records {
                let tp = if tps.is_empty() {
                    String::new()
                } else {
                    format!("<{}>", tps.join(", "))
                };
                let _ = writeln!(out, "- `record {}{}`", name, tp);
                if let Some(d) = doc {
                    let _ = writeln!(out, "  {}", d);
                }
                for rf in fields {
                    let _ = writeln!(out, "  - `{}`: `{}`", rf.name, format_type_expr(&rf.ty));
                }
            }
            let _ = writeln!(out);
        }

        if !choices.is_empty() {
            let _ = writeln!(out, "### Choices");
            for (name, tps, variants, doc) in choices {
                let tp = if tps.is_empty() {
                    String::new()
                } else {
                    format!("<{}>", tps.join(", "))
                };
                let _ = writeln!(out, "- `choice {}{}`", name, tp);
                if let Some(d) = doc {
                    let _ = writeln!(out, "  {}", d);
                }
                for v in variants {
                    if v.payload.is_empty() {
                        let _ = writeln!(out, "  - `{}`", v.name);
                    } else {
                        let ps: Vec<String> = v.payload.iter().map(format_type_expr).collect();
                        let _ = writeln!(out, "  - `{}({})`", v.name, ps.join(", "));
                    }
                }
            }
            let _ = writeln!(out);
        }

        if !functions.is_empty() || !methods.is_empty() {
            let _ = writeln!(out, "### Functions & Methods");
            for (f, doc) in functions {
                let sig = format_fn_sig(None, f);
                let _ = writeln!(out, "- `{}`", sig);
                if let Some(d) = doc {
                    let _ = writeln!(out, "  {}", d);
                }
            }
            for (rec, m, doc) in methods {
                let sig = format_fn_sig(Some(rec), m);
                let _ = writeln!(out, "- `{}`", sig);
                if let Some(d) = doc {
                    let _ = writeln!(out, "  {}", d);
                }
            }
            let _ = writeln!(out);
        }

        if !constants.is_empty() {
            let _ = writeln!(out, "### Constants & Externals");
            for (sig, doc) in constants {
                let _ = writeln!(out, "- {}", sig);
                if let Some(d) = doc {
                    let _ = writeln!(out, "  {}", d);
                }
            }
            let _ = writeln!(out);
        }
    }

    Ok(out)
}

fn extract_leading_doc(src: &str, decl_start: usize) -> Option<String> {
    let prefix = &src[..decl_start.min(src.len())];
    let lines: Vec<&str> = prefix.lines().collect();
    if lines.is_empty() {
        return None;
    }
    let mut doc_lines = Vec::new();
    let mut i = lines.len();
    // If declaration starts mid-line (after whitespace on its own line), ignore current partial line
    if !prefix.ends_with('\n') && !lines[i - 1].trim().is_empty() {
        i -= 1;
    }
    while i > 0 {
        i -= 1;
        let trimmed = lines[i].trim();
        if let Some(rest) = trimmed.strip_prefix("///") {
            doc_lines.push(rest.trim().to_string());
        } else if let Some(rest) = trimmed.strip_prefix("//") {
            doc_lines.push(rest.trim().to_string());
        } else if trimmed.is_empty() && doc_lines.is_empty() {
            continue;
        } else {
            break;
        }
    }
    if doc_lines.is_empty() {
        None
    } else {
        doc_lines.reverse();
        Some(doc_lines.join(" "))
    }
}

fn format_ownership(mode: OwnershipMode) -> &'static str {
    match mode {
        OwnershipMode::Default => "",
        OwnershipMode::Borrow => "&",
        OwnershipMode::BorrowMut => "&mut ",
        OwnershipMode::Owned => "own ",
    }
}

fn format_type_expr(ty: &TypeExpr) -> String {
    match ty {
        TypeExpr::Unit(_) => "Unit".to_string(),
        TypeExpr::Named { name, generics, .. } => {
            if generics.is_empty() {
                name.clone()
            } else {
                let gs: Vec<String> = generics.iter().map(format_type_expr).collect();
                format!("{}<{}>", name, gs.join(", "))
            }
        }
        TypeExpr::Tuple { elements, .. } => {
            let es: Vec<String> = elements.iter().map(format_type_expr).collect();
            format!("({})", es.join(", "))
        }
        TypeExpr::Reference { mutable, inner, .. } => {
            if *mutable {
                format!("&mut {}", format_type_expr(inner))
            } else {
                format!("&{}", format_type_expr(inner))
            }
        }
        TypeExpr::Function { params, ret, .. } => {
            let ps: Vec<String> = params.iter().map(format_type_expr).collect();
            format!("fn({}) -> {}", ps.join(", "), format_type_expr(ret))
        }
    }
}

fn format_fn_sig(owner: Option<&str>, f: &FnDecl) -> String {
    let full_name = match owner {
        Some(o) => format!("{}::{}", o, f.name),
        None => f.name.clone(),
    };
    format_sig_parts(&full_name, &f.type_params, &f.params, f.return_type.as_ref())
}

fn format_sig_parts(
    name: &str,
    type_params: &[String],
    params: &[syle_ast::Param],
    ret: Option<&TypeExpr>,
) -> String {
    let tp = if type_params.is_empty() {
        String::new()
    } else {
        format!("<{}>", type_params.join(", "))
    };
    let ps: Vec<String> = params
        .iter()
        .map(|p| {
            let own = format_ownership(p.ownership);
            match &p.ty {
                Some(t) => format!("{}{}: {}", own, p.name, format_type_expr(t)),
                None => format!("{}{}", own, p.name),
            }
        })
        .collect();
    let r = ret
        .map(format_type_expr)
        .unwrap_or_else(|| "Unit".to_string());
    format!("fn {}{}({}) -> {}", name, tp, ps.join(", "), r)
}

// ---- `syle graph`: Mermaid dependency & capability graph ----

pub(crate) fn render_mermaid_for_program(label: &str, program: &Program) -> String {
    let mut std_mods = BTreeSet::new();
    for stmt in &program.statements {
        if let StmtKind::UseModule { path, .. } = &stmt.kind
            && !path.is_empty()
                && (path[0] == "std"
                    || matches!(
                        path[0].as_str(),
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
                    ))
            {
                let std_name = path.last().cloned().unwrap_or_else(|| path[0].clone());
                std_mods.insert(std_name);
            }
    }
    let caps = infer_program_capabilities(program);
    let mut out = String::from("flowchart LR\n");
    let _ = writeln!(out, "    m0[\"{}\"]", label);
    for cap in &caps {
        let cname = cap.canonical_name();
        let _ = writeln!(out, "    cap_{}((\"cap: {}\"))", cname, cname);
    }
    for std_mod in &std_mods {
        let _ = writeln!(
            out,
            "    m0 -.->|\"std::{}\"| std_{}([\"std::{}\"])",
            std_mod, std_mod, std_mod
        );
    }
    for cap in &caps {
        let cname = cap.canonical_name();
        let _ = writeln!(out, "    m0 ==>|\"requires\"| cap_{}", cname);
    }
    out
}

pub fn generate_mermaid_graph(target: Option<&str>) -> Result<String, String> {
    let cwd = std::env::current_dir().map_err(|e| format!("Cannot read CWD: {}", e))?;
    let entry_path = match target {
        Some(raw) => PathBuf::from(raw),
        None => {
            if let Some(m) = SyleManifest::discover(&cwd)? {
                m.entry_path()
            } else {
                return Err("Usage: syle graph <file.syl> [-o <out.mmd>]".to_string());
            }
        }
    };
    if !entry_path.exists() {
        return Err(format!("File `{}` does not exist.", entry_path.display()));
    }

    let manifest = SyleManifest::discover(&entry_path)?;
    let mut search_dirs: Vec<PathBuf> = Vec::new();
    if let Some(p) = entry_path.parent() {
        search_dirs.push(p.to_path_buf());
    }
    if let Some(ref m) = manifest {
        search_dirs.extend(m.module_paths.iter().cloned());
        search_dirs.push(m.root_dir.clone());
    }

    let mut visited_files: HashSet<PathBuf> = HashSet::new();
    let mut mod_nodes: Vec<(String, String)> = Vec::new();
    let mut import_edges: Vec<(String, String, String)> = Vec::new();
    let mut std_edges: Vec<(String, String)> = Vec::new();
    let mut cap_edges: Vec<(String, Capability)> = Vec::new();
    let mut all_caps: BTreeSet<Capability> = BTreeSet::new();
    let mut node_ids: HashMap<String, String> = HashMap::new();

    collect_graph_recursive(
        &entry_path,
        &search_dirs,
        &mut visited_files,
        &mut node_ids,
        &mut mod_nodes,
        &mut import_edges,
        &mut std_edges,
        &mut cap_edges,
        &mut all_caps,
    )?;

    let mut out = String::from("flowchart LR\n");
    for (nid, label) in &mod_nodes {
        let _ = writeln!(out, "    {}[\"{}\"]", nid, label);
    }
    for cap in &all_caps {
        let cname = cap.canonical_name();
        let _ = writeln!(out, "    cap_{}((\"cap: {}\"))", cname, cname);
    }
    for (from, to, edge_label) in &import_edges {
        let _ = writeln!(out, "    {} -->|\"{}\"| {}", from, edge_label, to);
    }
    for (from, std_mod) in &std_edges {
        let _ = writeln!(out, "    {} -.->|\"std::{}\"| std_{}([\"std::{}\"])", from, std_mod, std_mod, std_mod);
    }
    for (from, cap) in &cap_edges {
        let cname = cap.canonical_name();
        let _ = writeln!(out, "    {} ==>|\"requires\"| cap_{}", from, cname);
    }

    Ok(out)
}

#[allow(clippy::too_many_arguments)]
fn collect_graph_recursive(
    file_path: &Path,
    search_dirs: &[PathBuf],
    visited: &mut HashSet<PathBuf>,
    node_ids: &mut HashMap<String, String>,
    mod_nodes: &mut Vec<(String, String)>,
    import_edges: &mut Vec<(String, String, String)>,
    std_edges: &mut Vec<(String, String)>,
    cap_edges: &mut Vec<(String, Capability)>,
    all_caps: &mut BTreeSet<Capability>,
) -> Result<String, String> {
    let canon = fs::canonicalize(file_path).unwrap_or_else(|_| file_path.to_path_buf());
    let label = file_path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("module.syl")
        .to_string();

    let key = canon.display().to_string();
    let nid = if let Some(existing) = node_ids.get(&key) {
        existing.clone()
    } else {
        let id = format!("mod_{}", mod_nodes.len());
        node_ids.insert(key, id.clone());
        mod_nodes.push((id.clone(), label));
        id
    };

    if !visited.insert(canon.clone()) {
        return Ok(nid);
    }

    let src = fs::read_to_string(file_path)
        .map_err(|e| format!("Failed to read `{}`: {}", file_path.display(), e))?;
    let mut sm = SourceMap::new();
    let fid = sm.add_file(file_path.display().to_string(), &src);
    let (toks, _) = tokenize(fid, &src);
    let parsed = parse(&toks);

    let file_caps = infer_program_capabilities(&parsed.program);
    for cap in file_caps {
        all_caps.insert(cap);
        cap_edges.push((nid.clone(), cap));
    }

    let base_dir = file_path.parent().unwrap_or_else(|| Path::new("."));
    let mut child_dirs = vec![base_dir.to_path_buf()];
    for sd in search_dirs {
        if !child_dirs.contains(sd) {
            child_dirs.push(sd.clone());
        }
    }

    for stmt in &parsed.program.statements {
        if let StmtKind::UseModule { path, .. } = &stmt.kind {
            if path.is_empty() {
                continue;
            }
            if path[0] == "std"
                || matches!(
                    path[0].as_str(),
                    "math" | "text" | "collections" | "fs" | "json" | "time" | "sys" | "net" | "concurrency" | "py"
                )
            {
                let std_name = path.last().cloned().unwrap_or_else(|| path[0].clone());
                std_edges.push((nid.clone(), std_name));
                continue;
            }
            let mut rel = PathBuf::new();
            for seg in path {
                rel.push(seg);
            }
            rel.set_extension("syl");
            let mut found = None;
            for dir in &child_dirs {
                let cand = dir.join(&rel);
                if cand.is_file() {
                    found = Some(cand);
                    break;
                }
            }
            if let Some(target_file) = found {
                let target_id = collect_graph_recursive(
                    &target_file,
                    &child_dirs,
                    visited,
                    node_ids,
                    mod_nodes,
                    import_edges,
                    std_edges,
                    cap_edges,
                    all_caps,
                )?;
                import_edges.push((nid.clone(), target_id, format!("Use {}", path.join("::"))));
            }
        }
    }

    Ok(nid)
}

pub(crate) fn infer_program_capabilities(program: &Program) -> BTreeSet<Capability> {
    let mut caps = BTreeSet::new();
    for stmt in &program.statements {
        collect_stmt_caps(stmt, &mut caps);
    }
    caps
}

fn collect_stmt_caps(stmt: &Stmt, caps: &mut BTreeSet<Capability>) {
    match &stmt.kind {
        StmtKind::RequireCapability { capabilities } => {
            for c in capabilities {
                if let Some(cap) = Capability::from_name(c) {
                    caps.insert(cap);
                }
            }
        }
        StmtKind::ExternFn { .. } => {
            caps.insert(Capability::Ffi);
        }
        StmtKind::ConstDecl { value, .. }
        | StmtKind::VarDecl { value, .. }
        | StmtKind::Assign { value, .. }
        | StmtKind::Yield(value)
        | StmtKind::Expr(value)
        | StmtKind::Assert { cond: value, .. } => collect_expr_caps(value, caps),
        StmtKind::Return(Some(v)) => collect_expr_caps(v, caps),
        StmtKind::FnDecl(f) => {
            for s in &f.body {
                collect_stmt_caps(s, caps);
            }
        }
        StmtKind::ImplBlock { methods, .. } => {
            for m in methods {
                for s in &m.body {
                    collect_stmt_caps(s, caps);
                }
            }
        }
        StmtKind::If {
            cond,
            then_branch,
            else_branch,
        } => {
            collect_expr_caps(cond, caps);
            for s in then_branch {
                collect_stmt_caps(s, caps);
            }
            if let Some(eb) = else_branch {
                for s in eb {
                    collect_stmt_caps(s, caps);
                }
            }
        }
        StmtKind::While { cond, body } => {
            collect_expr_caps(cond, caps);
            for s in body {
                collect_stmt_caps(s, caps);
            }
        }
        StmtKind::Repeat { count, body } => {
            collect_expr_caps(count, caps);
            for s in body {
                collect_stmt_caps(s, caps);
            }
        }
        StmtKind::ForEach { iterable, body, .. } => {
            collect_expr_caps(iterable, caps);
            for s in body {
                collect_stmt_caps(s, caps);
            }
        }
        StmtKind::ForRange {
            start, end, body, ..
        } => {
            collect_expr_caps(start, caps);
            collect_expr_caps(end, caps);
            for s in body {
                collect_stmt_caps(s, caps);
            }
        }
        StmtKind::TestBlock { body, .. } => {
            for s in body {
                collect_stmt_caps(s, caps);
            }
        }
        _ => {}
    }
}

fn collect_expr_caps(expr: &Expr, caps: &mut BTreeSet<Capability>) {
    match &expr.kind {
        ExprKind::Call { callee, args } => {
            let full_name = match &callee.kind {
                ExprKind::Path(p) => Some(p.join("::")),
                ExprKind::Ident(n) => Some(n.clone()),
                _ => None,
            };
            if let Some(ref name) = full_name {
                match name.as_str() {
                    "fs::read_file" | "fs::exists" => {
                        caps.insert(Capability::FileRead);
                    }
                    "fs::write_file" | "fs::remove_file" => {
                        caps.insert(Capability::FileWrite);
                    }
                    "net::http_get" => {
                        caps.insert(Capability::Network);
                    }
                    "time::now_millis" | "time::sleep_ms" => {
                        caps.insert(Capability::Time);
                    }
                    "sys::env" | "sys::args" => {
                        caps.insert(Capability::SystemEnv);
                    }
                    "sys::exec" | "py::eval_json" | "py::call" => {
                        caps.insert(Capability::Process);
                    }
                    "channel" | "Channel::new" => {
                        caps.insert(Capability::Concurrency);
                    }
                    _ => {}
                }
            }
            collect_expr_caps(callee, caps);
            for a in args {
                collect_expr_caps(a, caps);
            }
        }
        ExprKind::Spawn(_) => {
            caps.insert(Capability::Concurrency);
        }
        ExprKind::Binary { left, right, .. } => {
            collect_expr_caps(left, caps);
            collect_expr_caps(right, caps);
        }
        ExprKind::Unary { expr: e, .. }
        | ExprKind::Borrow { expr: e, .. }
        | ExprKind::Clone(e)
        | ExprKind::Try(e)
        | ExprKind::Await(e)
        | ExprKind::Cast { expr: e, .. }
        | ExprKind::Lambda { body: e, .. }
        | ExprKind::FieldAccess { object: e, .. } => collect_expr_caps(e, caps),
        ExprKind::MethodCall { receiver, args, .. } => {
            collect_expr_caps(receiver, caps);
            for a in args {
                collect_expr_caps(a, caps);
            }
        }
        ExprKind::List(xs) | ExprKind::Tuple(xs) => {
            for x in xs {
                collect_expr_caps(x, caps);
            }
        }
        ExprKind::Map(ps) => {
            for (k, v) in ps {
                collect_expr_caps(k, caps);
                collect_expr_caps(v, caps);
            }
        }
        ExprKind::RecordLit { fields, .. } => {
            for (_, v) in fields {
                collect_expr_caps(v, caps);
            }
        }
        ExprKind::IfExpr {
            cond,
            then_expr,
            else_expr,
        } => {
            collect_expr_caps(cond, caps);
            collect_expr_caps(then_expr, caps);
            collect_expr_caps(else_expr, caps);
        }
        ExprKind::Match { scrutinee, arms } => {
            collect_expr_caps(scrutinee, caps);
            for arm in arms {
                collect_expr_caps(&arm.body, caps);
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generates_markdown_docs_and_mermaid_graph() {
        let tmp = std::env::temp_dir().join(format!("syle_tools_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        fs::create_dir_all(&tmp).unwrap();

        fs::write(
            tmp.join("helper.syl"),
            "Edition 2026.\n/// Adds two numbers.\nDefine function add_two(a: Integer, b: Integer) returning Integer:\n    Return a + b.\nEnd.\n",
        )
        .unwrap();
        let main_p = tmp.join("app.syl");
        fs::write(
            &main_p,
            "Edition 2026.\nRequire capability FileRead, Concurrency.\nUse module helper.\n/// Point record.\nDefine record Point with x: Float, y: Float End.\nLet p be Point { x: 1.0, y: 2.0 }.\nYield add_two(1, 2).\n",
        )
        .unwrap();

        let md = generate_docs(Some(tmp.to_str().unwrap())).unwrap();
        assert!(md.contains("## Module `helper.syl`"));
        assert!(md.contains("Adds two numbers."));
        assert!(md.contains("`fn add_two(a: Integer, b: Integer) -> Integer`"));
        assert!(md.contains("`record Point`"));
        assert!(md.contains("`FileRead`"));

        let mmd = generate_mermaid_graph(Some(main_p.to_str().unwrap())).unwrap();
        assert!(mmd.starts_with("flowchart LR\n"));
        assert!(mmd.contains("app.syl"));
        assert!(mmd.contains("helper.syl"));
        assert!(mmd.contains("Use helper"));
        assert!(mmd.contains("cap_FileRead"));
        assert!(mmd.contains("cap_Concurrency"));

        let _ = fs::remove_dir_all(&tmp);
    }
}
