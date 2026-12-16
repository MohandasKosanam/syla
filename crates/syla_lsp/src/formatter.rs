//! Canonical, precedence-preserving AST formatter for SYLA source code.

use syla_ast::*;

/// Formats a parsed SYLA program using canonical 4-space indentation.
fn type_expr_name(ty: &TypeExpr) -> String {
    match ty {
        TypeExpr::Named { name, generics, .. } => {
            if generics.is_empty() {
                name.clone()
            } else {
                let gs: Vec<String> = generics.iter().map(type_expr_name).collect();
                format!("{}<{}>", name, gs.join(", "))
            }
        }
        TypeExpr::Reference { mutable, inner, .. } => {
            if *mutable {
                format!("&mut {}", type_expr_name(inner))
            } else {
                format!("&{}", type_expr_name(inner))
            }
        }
        TypeExpr::Tuple { elements, .. } => {
            let es: Vec<String> = elements.iter().map(type_expr_name).collect();
            format!("({})", es.join(", "))
        }
        TypeExpr::Function { params, ret, .. } => {
            let ps: Vec<String> = params.iter().map(type_expr_name).collect();
            format!("fn({}) -> {}", ps.join(", "), type_expr_name(ret))
        }
        TypeExpr::Unit(_) => "Unit".to_string(),
    }
}

pub fn format_program(program: &Program) -> String {
    format_program_with_indent(program, "    ")
}

/// Formats a parsed program while preserving every source comment verbatim.
///
/// The canonical layout is produced from the AST, then comments are re-inserted
/// by anchoring each one to the innermost statement whose source span contains
/// it (or to the following statement when it sits between statements). A comment
/// on its own source line becomes its own formatted line at that statement's
/// indentation; a trailing comment is appended to the line where its statement
/// ends. Comments inside a single expression are therefore placed adjacent to the
/// enclosing statement rather than exactly between operands: their text, order and
/// meaning are preserved, while layout is canonicalized.
///
/// If the formatted layout cannot be re-parsed (which would indicate an internal
/// formatter defect), the comments are appended at the end instead of being lost.
pub fn format_program_preserving_comments(program: &Program) -> String {
    format_program_with_indent_preserving_comments(program, "    ")
}

/// Comment-preserving formatting with a caller-specified indentation unit.
pub fn format_program_with_indent_preserving_comments(
    program: &Program,
    indent_unit: &str,
) -> String {
    let base = format_program_with_indent(program, indent_unit);
    if program.comments.is_empty() {
        return base;
    }

    let file_id = program.comments[0].span.file_id;
    let (tokens, lex_diags, _) = syla_lexer::tokenize_with_comments(file_id, &base);
    let reparsed = syla_parser::parse(&tokens);

    let mut lines: Vec<String> = base.split('\n').map(str::to_string).collect();
    let mut inserts: Vec<(usize, Vec<String>)> = Vec::new();

    let mut src_spans = Vec::new();
    flatten_stmt_spans(&program.statements, &mut src_spans);
    let mut fmt_spans = Vec::new();
    flatten_stmt_spans(&reparsed.program.statements, &mut fmt_spans);

    let line_of = |offset: usize| -> usize {
        let end = crate::position::clamp_char_boundary(&base, offset);
        base[..end].bytes().filter(|b| *b == b'\n').count()
    };

    let usable = lex_diags.is_empty()
        && reparsed.diagnostics.is_empty()
        && src_spans.len() == fmt_spans.len();

    for comment in &program.comments {
        if !usable {
            // Fail safe: keep the comment rather than dropping it.
            inserts.push((lines.len().saturating_sub(1), vec![comment.text.clone()]));
            continue;
        }

        // Innermost statement: the containing span with the greatest start offset.
        let containing = src_spans
            .iter()
            .enumerate()
            .filter(|(_, s)| s.start <= comment.span.start && comment.span.end <= s.end)
            .max_by_key(|(_, s)| s.start)
            .map(|(i, _)| i);

        // First statement starting at or after this comment.
        let next = src_spans
            .iter()
            .enumerate()
            .filter(|(_, s)| s.start >= comment.span.end)
            .min_by_key(|(_, s)| s.start)
            .map(|(i, _)| i);

        if comment.own_line {
            // Own-line comments belong to the construct that follows them; when
            // nothing follows, they stay with the enclosing statement or at EOF.
            match next {
                Some(i) => {
                    let line = line_of(fmt_spans[i].start);
                    let indent = leading_indent(&lines, line);
                    let text = format!("{}{}", indent, comment.text);
                    match inserts.iter_mut().find(|(l, _)| *l == line) {
                        Some((_, texts)) => texts.push(text),
                        None => inserts.push((line, vec![text])),
                    }
                }
                None => {
                    if let Some(i) = containing {
                        let line = line_of(fmt_spans[i].end);
                        inserts.push((line + 1, vec![comment.text.clone()]));
                    } else {
                        inserts.push((lines.len().saturating_sub(1), vec![comment.text.clone()]));
                    }
                }
            }
            continue;
        }

        // Trailing comments attach to the statement that ends closest before them,
        // so `Return x. // note` keeps its own line.
        let trailing = comment.prev_code_end.and_then(|prev| {
            src_spans
                .iter()
                .enumerate()
                .filter(|(_, s)| s.end <= prev)
                .max_by_key(|(_, s)| (s.end, s.start))
                .map(|(i, _)| i)
        });
        match trailing.or(containing) {
            Some(i) => {
                let line = line_of(fmt_spans[i].end);
                if let Some(target) = lines.get_mut(line) {
                    if !target.trim().is_empty() {
                        target.push(' ');
                    }
                    target.push_str(&comment.text);
                }
            }
            None => {
                let line = lines.len().saturating_sub(1);
                if let Some(target) = lines.get_mut(line) {
                    if !target.trim().is_empty() {
                        target.push(' ');
                    }
                    target.push_str(&comment.text);
                }
            }
        }
    }

    inserts.sort_by_key(|(line, _)| *line);
    let mut out = String::new();
    for (idx, line) in lines.iter().enumerate() {
        for (_, texts) in inserts.iter().filter(|(l, _)| *l == idx) {
            for text in texts {
                out.push_str(text);
                out.push('\n');
            }
        }
        out.push_str(line);
        if idx + 1 < lines.len() {
            out.push('\n');
        }
    }
    out
}

fn leading_indent(lines: &[String], line: usize) -> String {
    lines
        .get(line)
        .map(|l| l.chars().take_while(|c| *c == ' ' || *c == '\t').collect())
        .unwrap_or_default()
}

/// Collects statement spans in source order, descending into every statement list
/// the formatter emits (bodies, branches, loops, test blocks and block expressions).
fn flatten_stmt_spans(stmts: &[Stmt], out: &mut Vec<syla_diagnostics::Span>) {
    for stmt in stmts {
        out.push(stmt.span);
        match &stmt.kind {
            StmtKind::FnDecl(f) => flatten_stmt_spans(&f.body, out),
            StmtKind::ImplBlock { methods, .. } => {
                for m in methods {
                    out.push(m.span);
                    flatten_stmt_spans(&m.body, out);
                }
            }
            StmtKind::TraitDecl { methods, .. } => {
                for m in methods {
                    if let Some(body) = &m.default_body {
                        flatten_stmt_spans(body, out);
                    }
                }
            }
            StmtKind::If {
                cond,
                then_branch,
                else_branch,
            } => {
                flatten_expr_spans(cond, out);
                flatten_stmt_spans(then_branch, out);
                if let Some(e) = else_branch {
                    flatten_stmt_spans(e, out);
                }
            }
            StmtKind::While { cond, body } => {
                flatten_expr_spans(cond, out);
                flatten_stmt_spans(body, out);
            }
            StmtKind::Repeat { count, body } => {
                flatten_expr_spans(count, out);
                flatten_stmt_spans(body, out);
            }
            StmtKind::ForEach {
                iterable, body, ..
            }
            | StmtKind::ForEachPattern {
                iterable, body, ..
            } => {
                flatten_expr_spans(iterable, out);
                flatten_stmt_spans(body, out);
            }
            StmtKind::ForRange {
                start, end, body, ..
            } => {
                flatten_expr_spans(start, out);
                flatten_expr_spans(end, out);
                flatten_stmt_spans(body, out);
            }
            StmtKind::TestBlock { body, .. } => flatten_stmt_spans(body, out),
            StmtKind::ConstDecl { value, .. } => flatten_expr_spans(value, out),
            StmtKind::VarDecl { value, .. } => flatten_expr_spans(value, out),
            StmtKind::LetPattern { value, .. } => flatten_expr_spans(value, out),
            StmtKind::Assign { value, .. } => flatten_expr_spans(value, out),
            StmtKind::Yield(e) | StmtKind::Return(Some(e)) => flatten_expr_spans(e, out),
            StmtKind::Assert { cond, expected, .. } => {
                flatten_expr_spans(cond, out);
                if let Some(e) = expected {
                    flatten_expr_spans(e, out);
                }
            }
            StmtKind::Expr(e) => flatten_expr_spans(e, out),
            StmtKind::GrammarRule { target_expr, .. } => flatten_expr_spans(target_expr, out),
            _ => {}
        }
    }
}

fn flatten_expr_spans(expr: &Expr, out: &mut Vec<syla_diagnostics::Span>) {
    match &expr.kind {
        ExprKind::Binary { left, right, .. } => {
            flatten_expr_spans(left, out);
            flatten_expr_spans(right, out);
        }
        ExprKind::Unary { expr, .. }
        | ExprKind::Borrow { expr, .. }
        | ExprKind::Move(expr)
        | ExprKind::Clone(expr)
        | ExprKind::Try(expr)
        | ExprKind::Await(expr)
        | ExprKind::Cast { expr, .. } => flatten_expr_spans(expr, out),
        ExprKind::IfExpr {
            cond,
            then_expr,
            else_expr,
        } => {
            flatten_expr_spans(cond, out);
            flatten_expr_spans(then_expr, out);
            flatten_expr_spans(else_expr, out);
        }
        ExprKind::Call { callee, args } => {
            flatten_expr_spans(callee, out);
            for a in args {
                flatten_expr_spans(a, out);
            }
        }
        ExprKind::MethodCall {
            receiver, args, ..
        } => {
            flatten_expr_spans(receiver, out);
            for a in args {
                flatten_expr_spans(a, out);
            }
        }
        ExprKind::FieldAccess { object, .. } => flatten_expr_spans(object, out),
        ExprKind::Index { object, index } => {
            flatten_expr_spans(object, out);
            flatten_expr_spans(index, out);
        }
        ExprKind::List(items) | ExprKind::Tuple(items) => {
            for item in items {
                flatten_expr_spans(item, out);
            }
        }
        ExprKind::Map(entries) => {
            for (k, v) in entries {
                flatten_expr_spans(k, out);
                flatten_expr_spans(v, out);
            }
        }
        ExprKind::RecordLit { fields, .. } => {
            for (_, v) in fields {
                flatten_expr_spans(v, out);
            }
        }
        ExprKind::Range { start, end, .. } => {
            flatten_expr_spans(start, out);
            flatten_expr_spans(end, out);
        }
        ExprKind::Lambda { body, .. } => flatten_expr_spans(body, out),
        ExprKind::Match { scrutinee, arms } => {
            flatten_expr_spans(scrutinee, out);
            for arm in arms {
                flatten_expr_spans(&arm.body, out);
            }
        }
        ExprKind::Block { stmts, tail } => {
            flatten_stmt_spans(stmts, out);
            if let Some(t) = tail {
                flatten_expr_spans(t, out);
            }
        }
        ExprKind::Spawn(stmts) => flatten_stmt_spans(stmts, out),
        ExprKind::Literal(_) | ExprKind::Ident(_) | ExprKind::Path(_) => {}
    }
}

/// Formats a parsed SYLA program with a caller-specified indentation unit (e.g. `"    "` or `"\t"`).
pub fn format_program_with_indent(program: &Program, indent_unit: &str) -> String {
    let mut out = String::new();
    for (idx, stmt) in program.statements.iter().enumerate() {
        if idx > 0 && needs_blank_line(&program.statements[idx - 1], stmt) {
            out.push('\n');
        }
        format_stmt(stmt, 0, indent_unit, &mut out);
    }
    out
}

fn needs_blank_line(prev: &Stmt, cur: &Stmt) -> bool {
    let is_block_decl = |s: &Stmt| {
        matches!(
            s.kind,
            StmtKind::FnDecl(_)
                | StmtKind::RecordDecl { .. }
                | StmtKind::ChoiceDecl { .. }
                | StmtKind::TraitDecl { .. }
                | StmtKind::ImplBlock { .. }
                | StmtKind::TestBlock { .. }
        )
    };
    let is_header = |s: &Stmt| {
        matches!(
            s.kind,
            StmtKind::EditionDecl(_)
                | StmtKind::ModuleDecl(_)
                | StmtKind::UseModule { .. }
                | StmtKind::RequireCapability { .. }
                | StmtKind::UseExtension { .. }
        )
    };
    is_block_decl(prev) || is_block_decl(cur) || (is_header(prev) && !is_header(cur))
}

fn format_stmt(stmt: &Stmt, indent: usize, indent_unit: &str, out: &mut String) {
    let vis_prefix = match stmt.visibility {
        Visibility::Default => "",
        Visibility::Public => "public ",
        Visibility::Private => "private ",
    };
    if !vis_prefix.is_empty() {
        let pad = indent_unit.repeat(indent);
        let mut inner = String::new();
        format_stmt_unprefixed(stmt, indent, indent_unit, &mut inner);
        out.push_str(&pad);
        out.push_str(vis_prefix);
        out.push_str(inner.strip_prefix(&pad).unwrap_or(&inner));
    } else {
        format_stmt_unprefixed(stmt, indent, indent_unit, out);
    }
}

fn format_stmt_unprefixed(stmt: &Stmt, indent: usize, indent_unit: &str, out: &mut String) {
    let pad = indent_unit.repeat(indent);
    match &stmt.kind {
        StmtKind::EditionDecl(y) => {
            out.push_str(&format!("{}Edition {}.\n", pad, y));
        }
        StmtKind::ModuleDecl(m) => {
            out.push_str(&format!("{}Module {}.\n", pad, m));
        }
        StmtKind::UseModule { path, alias } => {
            if let Some(a) = alias {
                out.push_str(&format!("{}Use module {} as {}.\n", pad, path.join("::"), a));
            } else {
                out.push_str(&format!("{}Use module {}.\n", pad, path.join("::")));
            }
        }
        StmtKind::RequireCapability { capabilities } => {
            out.push_str(&format!(
                "{}Require capability {}.\n",
                pad,
                capabilities.join(", ")
            ));
        }
        StmtKind::UseExtension { name, version } => {
            if let Some(v) = version {
                out.push_str(&format!(
                    "{}Use extension {} version {}.\n",
                    pad,
                    quote_syla_string(name),
                    quote_syla_string(v)
                ));
            } else {
                out.push_str(&format!(
                    "{}Use extension {}.\n",
                    pad,
                    quote_syla_string(name)
                ));
            }
        }
        StmtKind::GrammarRule {
            pattern_words,
            target_expr,
            ..
        } => {
            let pattern = pattern_words.join(" ");
            out.push_str(&format!(
                "{}Extend grammar rule {} => {}.\n",
                pad,
                quote_syla_string(&pattern),
                format_expr(target_expr, indent, indent_unit)
            ));
        }
        StmtKind::ExternFn {
            abi,
            library,
            name,
            params,
            return_type,
        } => {
            let ps = format_params(params);
            let ret = return_type
                .as_ref()
                .map(|t| format!(" -> {}", format_type(t)))
                .unwrap_or_default();
            let lib = library
                .as_ref()
                .map(|l| format!(" from {}", quote_syla_string(l)))
                .unwrap_or_default();
            out.push_str(&format!(
                "{}extern {} fn {}({}){}{}.\n",
                pad,
                quote_syla_string(abi),
                name,
                ps,
                ret,
                lib
            ));
        }
        StmtKind::ConstDecl { name, ty, value } => {
            let val_s = format_expr(value, indent, indent_unit);
            if let Some(t) = ty {
                out.push_str(&format!(
                    "{}const {}: {} = {}.\n",
                    pad,
                    name,
                    format_type(t),
                    val_s
                ));
            } else {
                out.push_str(&format!("{}Define constant {} as {}.\n", pad, name, val_s));
            }
        }
        StmtKind::VarDecl {
            name,
            mutable,
            ty,
            value,
            style,
        } => {
            let val_s = format_expr(value, indent, indent_unit);
            match style {
                SyntaxStyle::English => {
                    let mut_kw = if *mutable { "mutable " } else { "" };
                    if let Some(t) = ty {
                        out.push_str(&format!(
                            "{}Let {}{}: {} be {}.\n",
                            pad,
                            mut_kw,
                            name,
                            format_type(t),
                            val_s
                        ));
                    } else {
                        out.push_str(&format!("{}Let {}{} be {}.\n", pad, mut_kw, name, val_s));
                    }
                }
                SyntaxStyle::Conventional | SyntaxStyle::Mathematical => {
                    if let Some(t) = ty {
                        let mut_kw = if *mutable { "mut " } else { "" };
                        out.push_str(&format!(
                            "{}let {}{}: {} = {}.\n",
                            pad,
                            mut_kw,
                            name,
                            format_type(t),
                            val_s
                        ));
                    } else if *mutable {
                        out.push_str(&format!("{}let mut {} = {}.\n", pad, name, val_s));
                    } else {
                        out.push_str(&format!("{}{} = {}.\n", pad, name, val_s));
                    }
                }
            }
        }
        StmtKind::LetPattern { pattern, ty, value } => {
            let ty_s = ty
                .as_ref()
                .map(|t| format!(": {}", format_type(t)))
                .unwrap_or_default();
            let val_s = format_expr(value, indent, indent_unit);
            out.push_str(&format!(
                "{}let {}{} = {}.\n",
                pad,
                format_pattern(pattern),
                ty_s,
                val_s
            ));
        }
        StmtKind::Assign { target, op, value } => {
            let t = format_target(target, indent, indent_unit);
            let v = format_expr(value, indent, indent_unit);
            if let Some(bop) = op {
                out.push_str(&format!("{}{} {}= {}.\n", pad, t, bop.symbol(), v));
            } else if matches!(target, AssignTarget::Ident(_, _)) {
                out.push_str(&format!("{}Set {} to {}.\n", pad, t, v));
            } else {
                out.push_str(&format!("{}{} = {}.\n", pad, t, v));
            }
        }
        StmtKind::FnDecl(f) => {
            let tp = format_type_params_with_bounds(&f.type_params, &f.generic_bounds);
            let ps = format_params(&f.params);
            let ret = f
                .return_type
                .as_ref()
                .map(|t| format!(" returning {}", format_type(t)))
                .unwrap_or_default();
            out.push_str(&format!(
                "{}Define function {}{}({}){}:\n",
                pad, f.name, tp, ps, ret
            ));
            for s in &f.body {
                format_stmt(s, indent + 1, indent_unit, out);
            }
            out.push_str(&format!("{}End.\n", pad));
        }
        StmtKind::RecordDecl {
            name,
            type_params,
            generic_bounds,
            fields,
            ..
        } => {
            let tp = format_type_params_with_bounds(type_params, generic_bounds);
            if fields.is_empty() {
                out.push_str(&format!("{}Define record {}{} with End.\n", pad, name, tp));
            } else {
                out.push_str(&format!("{}Define record {}{} with\n", pad, name, tp));
                let field_pad = indent_unit.repeat(indent + 1);
                for (i, f) in fields.iter().enumerate() {
                    let comma = if i + 1 < fields.len() { "," } else { "" };
                    out.push_str(&format!(
                        "{}{}: {}{}\n",
                        field_pad,
                        f.name,
                        format_type(&f.ty),
                        comma
                    ));
                }
                out.push_str(&format!("{}End.\n", pad));
            }
        }
        StmtKind::ChoiceDecl {
            name,
            type_params,
            generic_bounds,
            variants,
            ..
        } => {
            let tp = format_type_params_with_bounds(type_params, generic_bounds);
            if variants.is_empty() {
                out.push_str(&format!("{}Define choice {}{} with End.\n", pad, name, tp));
            } else {
                out.push_str(&format!("{}Define choice {}{} with\n", pad, name, tp));
                let var_pad = indent_unit.repeat(indent + 1);
                for (i, v) in variants.iter().enumerate() {
                    let comma = if i + 1 < variants.len() { "," } else { "" };
                    if v.payload.is_empty() {
                        out.push_str(&format!("{}{}{}\n", var_pad, v.name, comma));
                    } else {
                        let ps: Vec<String> = v.payload.iter().map(format_type).collect();
                        out.push_str(&format!("{}{}({}){}\n", var_pad, v.name, ps.join(", "), comma));
                    }
                }
                out.push_str(&format!("{}End.\n", pad));
            }
        }
        StmtKind::TraitDecl {
            name,
            type_params,
            generic_bounds,
            methods,
            ..
        } => {
            let tp = format_type_params_with_bounds(type_params, generic_bounds);
            out.push_str(&format!("{}trait {}{} {{\n", pad, name, tp));
            let m_pad = indent_unit.repeat(indent + 1);
            for m in methods {
                let mtp = format_type_params_with_bounds(&m.type_params, &m.generic_bounds);
                let ps = format_params(&m.params);
                let ret = m
                    .return_type
                    .as_ref()
                    .map(|t| format!(" -> {}", format_type(t)))
                    .unwrap_or_default();
                if let Some(body) = &m.default_body {
                    out.push_str(&format!("{}fn {}{}({}){} {{\n", m_pad, m.name, mtp, ps, ret));
                    for s in body {
                        format_stmt(s, indent + 2, indent_unit, out);
                    }
                    out.push_str(&format!("{}}}\n", m_pad));
                } else {
                    out.push_str(&format!("{}fn {}{}({}){}.\n", m_pad, m.name, mtp, ps, ret));
                }
            }
            out.push_str(&format!("{}}}\n", pad));
        }
        StmtKind::ImplBlock {
            type_params,
            generic_bounds,
            trait_name,
            trait_args,
            target,
            target_args,
            methods,
            ..
        } => {
            let itp = format_type_params_with_bounds(type_params, generic_bounds);
            let impl_head = if itp.is_empty() {
                "impl".to_string()
            } else {
                format!("impl{}", itp)
            };
            let targs = if trait_args.is_empty() {
                String::new()
            } else {
                let gs: Vec<String> = trait_args.iter().map(type_expr_name).collect();
                format!("<{}>", gs.join(", "))
            };
            let aargs = if target_args.is_empty() {
                String::new()
            } else {
                let gs: Vec<String> = target_args.iter().map(type_expr_name).collect();
                format!("<{}>", gs.join(", "))
            };
            if let Some(tr) = trait_name {
                out.push_str(&format!("{}{} {}{} for {}{} {{\n", pad, impl_head, tr, targs, target, aargs));
            } else {
                out.push_str(&format!("{}{} {}{} {{\n", pad, impl_head, target, aargs));
            }
            for (i, m) in methods.iter().enumerate() {
                if i > 0 {
                    out.push('\n');
                }
                let m_pad = indent_unit.repeat(indent + 1);
                let tp = format_type_params_with_bounds(&m.type_params, &m.generic_bounds);
                let ps = format_params(&m.params);
                let ret = m
                    .return_type
                    .as_ref()
                    .map(|t| format!(" -> {}", format_type(t)))
                    .unwrap_or_default();
                out.push_str(&format!("{}fn {}{}({}){} {{\n", m_pad, m.name, tp, ps, ret));
                for s in &m.body {
                    format_stmt(s, indent + 2, indent_unit, out);
                }
                out.push_str(&format!("{}}}\n", m_pad));
            }
            out.push_str(&format!("{}}}\n", pad));
        }
        StmtKind::Yield(e) => {
            out.push_str(&format!(
                "{}Yield {}.\n",
                pad,
                format_expr(e, indent, indent_unit)
            ));
        }
        StmtKind::Return(Some(e)) => {
            out.push_str(&format!(
                "{}Return {}.\n",
                pad,
                format_expr(e, indent, indent_unit)
            ));
        }
        StmtKind::Return(None) => {
            out.push_str(&format!("{}Return.\n", pad));
        }
        StmtKind::Break => out.push_str(&format!("{}Break.\n", pad)),
        StmtKind::Continue => out.push_str(&format!("{}Continue.\n", pad)),
        StmtKind::If {
            cond,
            then_branch,
            else_branch,
        } => {
            out.push_str(&format!(
                "{}If {} then:\n",
                pad,
                format_expr(cond, indent, indent_unit)
            ));
            for s in then_branch {
                format_stmt(s, indent + 1, indent_unit, out);
            }
            if let Some(eb) = else_branch {
                out.push_str(&format!("{}Else:\n", pad));
                for s in eb {
                    format_stmt(s, indent + 1, indent_unit, out);
                }
            }
            out.push_str(&format!("{}End.\n", pad));
        }
        StmtKind::While { cond, body } => {
            out.push_str(&format!(
                "{}While {} do:\n",
                pad,
                format_expr(cond, indent, indent_unit)
            ));
            for s in body {
                format_stmt(s, indent + 1, indent_unit, out);
            }
            out.push_str(&format!("{}End.\n", pad));
        }
        StmtKind::Repeat { count, body } => {
            out.push_str(&format!(
                "{}Repeat {} times:\n",
                pad,
                format_expr(count, indent, indent_unit)
            ));
            for s in body {
                format_stmt(s, indent + 1, indent_unit, out);
            }
            out.push_str(&format!("{}End.\n", pad));
        }
        StmtKind::ForEach {
            var,
            iterable,
            body,
        } => {
            out.push_str(&format!(
                "{}For each {} in {} do:\n",
                pad,
                var,
                format_expr(iterable, indent, indent_unit)
            ));
            for s in body {
                format_stmt(s, indent + 1, indent_unit, out);
            }
            out.push_str(&format!("{}End.\n", pad));
        }
        StmtKind::ForEachPattern {
            pattern,
            iterable,
            body,
        } => {
            out.push_str(&format!(
                "{}For each {} in {} do:\n",
                pad,
                format_pattern(pattern),
                format_expr(iterable, indent, indent_unit)
            ));
            for s in body {
                format_stmt(s, indent + 1, indent_unit, out);
            }
            out.push_str(&format!("{}End.\n", pad));
        }
        StmtKind::ForRange {
            var,
            start,
            end,
            inclusive,
            body,
        } => {
            let inc = if *inclusive { " inclusive" } else { "" };
            out.push_str(&format!(
                "{}For {} from {} to {}{} do:\n",
                pad,
                var,
                format_expr(start, indent, indent_unit),
                format_expr(end, indent, indent_unit),
                inc
            ));
            for s in body {
                format_stmt(s, indent + 1, indent_unit, out);
            }
            out.push_str(&format!("{}End.\n", pad));
        }
        StmtKind::TestBlock { name, body } => {
            out.push_str(&format!("{}Test {}:\n", pad, quote_syla_string(name)));
            for s in body {
                format_stmt(s, indent + 1, indent_unit, out);
            }
            out.push_str(&format!("{}End.\n", pad));
        }
        StmtKind::Assert { cond, message, .. } => {
            if let Some(m) = message {
                out.push_str(&format!(
                    "{}Assert {}, {}.\n",
                    pad,
                    format_expr(cond, indent, indent_unit),
                    quote_syla_string(m)
                ));
            } else {
                out.push_str(&format!(
                    "{}Assert {}.\n",
                    pad,
                    format_expr(cond, indent, indent_unit)
                ));
            }
        }
        StmtKind::Expr(e) => {
            out.push_str(&format!("{}{}.\n", pad, format_expr(e, indent, indent_unit)));
        }
    }
}

fn format_trait_bound(bound: &TraitBound) -> String {
    if bound.args.is_empty() {
        bound.name.clone()
    } else {
        let args: Vec<String> = bound.args.iter().map(format_type).collect();
        format!("{}<{}>", bound.name, args.join(", "))
    }
}

fn format_type_params_with_bounds(type_params: &[String], bounds: &GenericBounds) -> String {
    if type_params.is_empty() {
        return String::new();
    }
    let parts: Vec<String> = type_params
        .iter()
        .map(|param| {
            let declared = bounds
                .iter()
                .find(|(name, trait_bounds)| name == param && !trait_bounds.is_empty())
                .map(|(_, trait_bounds)| {
                    let rendered: Vec<String> = trait_bounds.iter().map(format_trait_bound).collect();
                    format!("{}: {}", param, rendered.join(" + "))
                });
            declared.unwrap_or_else(|| param.clone())
        })
        .collect();
    format!("<{}>", parts.join(", "))
}

fn format_params(params: &[Param]) -> String {
    params
        .iter()
        .map(|p| {
            let own = match p.ownership {
                OwnershipMode::Default => "",
                OwnershipMode::Owned => "own ",
                OwnershipMode::Borrow => "borrow ",
                OwnershipMode::BorrowMut => "mutably borrow ",
            };
            match &p.ty {
                Some(t) => format!("{}{}: {}", own, p.name, format_type(t)),
                None => format!("{}{}", own, p.name),
            }
        })
        .collect::<Vec<_>>()
        .join(", ")
}

fn format_target(target: &AssignTarget, indent: usize, indent_unit: &str) -> String {
    match target {
        AssignTarget::Ident(n, _) => n.clone(),
        AssignTarget::Field { object, field, .. } => {
            format!("{}.{}", format_expr_prec(object, 9, indent, indent_unit), field)
        }
        AssignTarget::Index { object, index, .. } => {
            format!(
                "{}[{}]",
                format_expr_prec(object, 9, indent, indent_unit),
                format_expr(index, indent, indent_unit)
            )
        }
    }
}

pub fn format_type(ty: &TypeExpr) -> String {
    match ty {
        TypeExpr::Unit(_) => "()".into(),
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

fn expr_prec(expr: &Expr) -> u8 {
    match &expr.kind {
        ExprKind::IfExpr { .. }
        | ExprKind::Lambda { .. }
        | ExprKind::Match { .. }
        | ExprKind::Block { .. }
        | ExprKind::Spawn(_) => 0,
        ExprKind::Binary { op, .. } => match op {
            BinaryOp::Or => 1,
            BinaryOp::And => 2,
            BinaryOp::Eq
            | BinaryOp::NotEq
            | BinaryOp::Lt
            | BinaryOp::LtEq
            | BinaryOp::Gt
            | BinaryOp::GtEq => 3,
            BinaryOp::Add | BinaryOp::Sub => 5,
            BinaryOp::Mul | BinaryOp::Div | BinaryOp::Mod => 6,
            BinaryOp::Pow => 7,
        },
        ExprKind::Range { .. } => 4,
        ExprKind::Unary { .. }
        | ExprKind::Borrow { .. }
        | ExprKind::Move(_)
        | ExprKind::Clone(_)
        | ExprKind::Await(_) => 8,
        ExprKind::Call { .. }
        | ExprKind::MethodCall { .. }
        | ExprKind::FieldAccess { .. }
        | ExprKind::Index { .. }
        | ExprKind::Try(_)
        | ExprKind::Cast { .. } => 9,
        ExprKind::Literal(_)
        | ExprKind::Ident(_)
        | ExprKind::Path(_)
        | ExprKind::List(_)
        | ExprKind::Map(_)
        | ExprKind::Tuple(_)
        | ExprKind::RecordLit { .. } => 10,
    }
}

fn format_expr(expr: &Expr, indent: usize, indent_unit: &str) -> String {
    format_expr_prec(expr, 0, indent, indent_unit)
}

fn format_expr_prec(expr: &Expr, min_prec: u8, indent: usize, indent_unit: &str) -> String {
    let my_prec = expr_prec(expr);
    let body = match &expr.kind {
        ExprKind::Literal(lit) => format_literal(lit),
        ExprKind::Ident(n) => n.clone(),
        ExprKind::Path(p) => p.join("::"),
        ExprKind::Binary { op, left, right } => {
            let (l_min, r_min) = match op {
                BinaryOp::Eq
                | BinaryOp::NotEq
                | BinaryOp::Lt
                | BinaryOp::LtEq
                | BinaryOp::Gt
                | BinaryOp::GtEq => (4, 4), // non-chaining comparison
                BinaryOp::Pow => (8, 7),    // right-associative
                _ => (my_prec, my_prec + 1),
            };
            format!(
                "{} {} {}",
                format_expr_prec(left, l_min, indent, indent_unit),
                op.symbol(),
                format_expr_prec(right, r_min, indent, indent_unit)
            )
        }
        ExprKind::Unary { op, expr: inner } => match op {
            UnaryOp::Neg => {
                let inner_s = if matches!(inner.kind, ExprKind::Unary { op: UnaryOp::Neg, .. }) {
                    format!("({})", format_expr(inner, indent, indent_unit))
                } else {
                    format_expr_prec(inner, 9, indent, indent_unit)
                };
                format!("-{}", inner_s)
            }
            UnaryOp::Not => format!("not {}", format_expr_prec(inner, 8, indent, indent_unit)),
        },
        ExprKind::IfExpr {
            cond,
            then_expr,
            else_expr,
        } => format!(
            "if {} then {} else {}",
            format_expr(cond, indent, indent_unit),
            format_expr(then_expr, indent, indent_unit),
            format_expr(else_expr, indent, indent_unit)
        ),
        ExprKind::Call { callee, args } => {
            let as_: Vec<String> = args
                .iter()
                .map(|a| format_expr(a, indent, indent_unit))
                .collect();
            format!(
                "{}({})",
                format_expr_prec(callee, 9, indent, indent_unit),
                as_.join(", ")
            )
        }
        ExprKind::MethodCall {
            receiver,
            method,
            args,
        } => {
            let as_: Vec<String> = args
                .iter()
                .map(|a| format_expr(a, indent, indent_unit))
                .collect();
            format!(
                "{}.{}({})",
                format_expr_prec(receiver, 9, indent, indent_unit),
                method,
                as_.join(", ")
            )
        }
        ExprKind::FieldAccess { object, field } => {
            format!(
                "{}.{}",
                format_expr_prec(object, 9, indent, indent_unit),
                field
            )
        }
        ExprKind::Index { object, index } => {
            format!(
                "{}[{}]",
                format_expr_prec(object, 9, indent, indent_unit),
                format_expr(index, indent, indent_unit)
            )
        }
        ExprKind::List(xs) => {
            let items: Vec<String> = xs
                .iter()
                .map(|x| format_expr(x, indent, indent_unit))
                .collect();
            format!("[{}]", items.join(", "))
        }
        ExprKind::Map(pairs) => {
            let items: Vec<String> = pairs
                .iter()
                .map(|(k, v)| {
                    format!(
                        "{}: {}",
                        format_expr(k, indent, indent_unit),
                        format_expr(v, indent, indent_unit)
                    )
                })
                .collect();
            format!("{{{}}}", items.join(", "))
        }
        ExprKind::Tuple(xs) => {
            if xs.is_empty() {
                "nothing".into()
            } else if xs.len() == 1 {
                format!("({},)", format_expr(&xs[0], indent, indent_unit))
            } else {
                let items: Vec<String> = xs
                    .iter()
                    .map(|x| format_expr(x, indent, indent_unit))
                    .collect();
                format!("({})", items.join(", "))
            }
        }
        ExprKind::RecordLit { name, fields } => {
            let fs: Vec<String> = fields
                .iter()
                .map(|(k, v)| format!("{}: {}", k, format_expr(v, indent, indent_unit)))
                .collect();
            if fs.is_empty() {
                format!("{} {{}}", name)
            } else {
                format!("{} {{ {} }}", name, fs.join(", "))
            }
        }
        ExprKind::Range {
            start,
            end,
            inclusive,
        } => {
            let sep = if *inclusive { "..=" } else { ".." };
            format!(
                "{}{}{}",
                format_expr_prec(start, 5, indent, indent_unit),
                sep,
                format_expr_prec(end, 5, indent, indent_unit)
            )
        }
        ExprKind::Lambda {
            params,
            return_type,
            body,
        } => {
            let ps = format_params(params);
            let ret = return_type
                .as_ref()
                .map(|t| format!(" -> {}", format_type(t)))
                .unwrap_or_default();
            if let ExprKind::Block { stmts, tail } = &body.kind {
                let mut block_s = format!("fn({}){} {{\n", ps, ret);
                for s in stmts {
                    format_stmt(s, indent + 1, indent_unit, &mut block_s);
                }
                if let Some(t) = tail {
                    let t_pad = indent_unit.repeat(indent + 1);
                    block_s.push_str(&format!(
                        "{}Return {}.\n",
                        t_pad,
                        format_expr(t, indent + 1, indent_unit)
                    ));
                }
                block_s.push_str(&format!("{}}}", indent_unit.repeat(indent)));
                block_s
            } else {
                format!(
                    "fn({}){} => {}",
                    ps,
                    ret,
                    format_expr(body, indent, indent_unit)
                )
            }
        }
        ExprKind::Match { scrutinee, arms } => {
            let pad = indent_unit.repeat(indent);
            let arm_pad = indent_unit.repeat(indent + 1);
            let mut s = format!(
                "match {} {{\n",
                format_expr(scrutinee, indent, indent_unit)
            );
            for arm in arms {
                let arm_body = format_match_arm_body(&arm.body, indent + 1, indent_unit);
                let guard_s = arm
                    .guard
                    .as_ref()
                    .map(|g| format!(" if {}", format_expr(g, indent + 1, indent_unit)))
                    .unwrap_or_default();
                s.push_str(&format!(
                    "{}{}{} => {},\n",
                    arm_pad,
                    format_pattern(&arm.pattern),
                    guard_s,
                    arm_body
                ));
            }
            s.push_str(&format!("{}}}", pad));
            s
        }
        ExprKind::Block { stmts, tail } => {
            if stmts.is_empty() && tail.is_none() {
                "{}".into()
            } else {
                let pad = indent_unit.repeat(indent);
                let mut s = String::from("{\n");
                for st in stmts {
                    format_stmt(st, indent + 1, indent_unit, &mut s);
                }
                if let Some(t) = tail {
                    let t_pad = indent_unit.repeat(indent + 1);
                    // A block tail is a value expression, not a statement; a
                    // trailing period would turn it into a Unit statement.
                    s.push_str(&format!(
                        "{}{}\n",
                        t_pad,
                        format_expr(t, indent + 1, indent_unit)
                    ));
                }
                s.push_str(&format!("{}}}", pad));
                s
            }
        }
        ExprKind::Borrow { expr: e, mutable } => {
            if *mutable {
                format!(
                    "Mutably borrow {}",
                    format_expr_prec(e, 8, indent, indent_unit)
                )
            } else {
                format!("Borrow {}", format_expr_prec(e, 8, indent, indent_unit))
            }
        }
        ExprKind::Clone(e) => format!("Clone {}", format_expr_prec(e, 8, indent, indent_unit)),
        ExprKind::Move(e) => format!("Move {}", format_expr_prec(e, 8, indent, indent_unit)),
        ExprKind::Try(e) => format!("{}?", format_expr_prec(e, 9, indent, indent_unit)),
        ExprKind::Spawn(stmts) => {
            let pad = indent_unit.repeat(indent);
            let mut s = String::from("spawn {\n");
            for st in stmts {
                format_stmt(st, indent + 1, indent_unit, &mut s);
            }
            s.push_str(&format!("{}}}", pad));
            s
        }
        ExprKind::Await(e) => format!("await {}", format_expr_prec(e, 8, indent, indent_unit)),
        ExprKind::Cast {
            expr: e,
            target_type,
        } => format!(
            "{} as {}",
            format_expr_prec(e, 9, indent, indent_unit),
            format_type(target_type)
        ),
    };

    if my_prec < min_prec {
        format!("({})", body)
    } else {
        body
    }
}

fn format_match_arm_body(expr: &Expr, indent: usize, indent_unit: &str) -> String {
    if let ExprKind::Block { stmts, tail: None } = &expr.kind
        && stmts.len() == 1 {
            match &stmts[0].kind {
                StmtKind::Yield(e) => {
                    return format!("Yield {}", format_expr(e, indent, indent_unit));
                }
                StmtKind::Return(Some(e)) => {
                    return format!("Return {}", format_expr(e, indent, indent_unit));
                }
                _ => {}
            }
        }
    format_expr(expr, indent, indent_unit)
}

fn format_pattern(pat: &Pattern) -> String {
    match pat {
        Pattern::Wildcard(_) => "_".into(),
        Pattern::Literal(lit, _) => format_literal(lit),
        Pattern::Ident(name, _) => name.clone(),
        Pattern::Tuple(elems, _) => {
            let es: Vec<String> = elems.iter().map(format_pattern).collect();
            if elems.len() == 1 {
                format!("({},)", es[0])
            } else {
                format!("({})", es.join(", "))
            }
        }
        Pattern::Record { name, fields, .. } => {
            let fs: Vec<String> = fields
                .iter()
                .map(|(fnm, fp)| match fp {
                    Pattern::Ident(p, _) if p == fnm => fnm.clone(),
                    _ => format!("{}: {}", fnm, format_pattern(fp)),
                })
                .collect();
            format!("{} {{ {} }}", name, fs.join(", "))
        }
        Pattern::Variant { path, bindings, .. } => {
            if bindings.is_empty() {
                path.join("::")
            } else {
                let bs: Vec<String> = bindings.iter().map(format_pattern).collect();
                format!("{}({})", path.join("::"), bs.join(", "))
            }
        }
    }
}

fn format_literal(lit: &Literal) -> String {
    match lit {
        Literal::Int(v) => v.to_string(),
        Literal::Float(v) => {
            let s = format!("{}", v);
            if s.contains('.') || s.contains('e') || s.contains('E') {
                s
            } else {
                format!("{}.0", s)
            }
        }
        Literal::String(s) => quote_syla_string(s),
        Literal::Char(c) => quote_syla_char(*c),
        Literal::Bool(b) => b.to_string(),
        Literal::Nothing => "nothing".into(),
    }
}

fn quote_syla_string(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\0' => out.push_str("\\0"),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn quote_syla_char(c: char) -> String {
    match c {
        '\'' => "'\\''".into(),
        '\\' => "'\\\\'".into(),
        '\n' => "'\\n'".into(),
        '\r' => "'\\r'".into(),
        '\t' => "'\\t'".into(),
        '\0' => "'\\0'".into(),
        other => format!("'{}'", other),
    }
}
