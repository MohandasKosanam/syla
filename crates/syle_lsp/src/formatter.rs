//! Canonical, precedence-preserving AST formatter for Syle source code.

use syle_ast::*;

/// Formats a parsed Syle program using canonical 4-space indentation.
pub fn format_program(program: &Program) -> String {
    format_program_with_indent(program, "    ")
}

/// Formats a parsed Syle program with a caller-specified indentation unit (e.g. `"    "` or `"\t"`).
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
                    quote_syle_string(name),
                    quote_syle_string(v)
                ));
            } else {
                out.push_str(&format!(
                    "{}Use extension {}.\n",
                    pad,
                    quote_syle_string(name)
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
                quote_syle_string(&pattern),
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
                .map(|l| format!(" from {}", quote_syle_string(l)))
                .unwrap_or_default();
            out.push_str(&format!(
                "{}extern {} fn {}({}){}{}.\n",
                pad,
                quote_syle_string(abi),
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
            let tp = format_type_params(&f.type_params);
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
            fields,
            ..
        } => {
            let tp = format_type_params(type_params);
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
            variants,
            ..
        } => {
            let tp = format_type_params(type_params);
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
            methods,
            ..
        } => {
            let tp = format_type_params(type_params);
            out.push_str(&format!("{}trait {}{} {{\n", pad, name, tp));
            let m_pad = indent_unit.repeat(indent + 1);
            for m in methods {
                let mtp = format_type_params(&m.type_params);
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
            trait_name,
            target,
            methods,
        } => {
            if let Some(tr) = trait_name {
                out.push_str(&format!("{}impl {} for {} {{\n", pad, tr, target));
            } else {
                out.push_str(&format!("{}impl {} {{\n", pad, target));
            }
            for (i, m) in methods.iter().enumerate() {
                if i > 0 {
                    out.push('\n');
                }
                let m_pad = indent_unit.repeat(indent + 1);
                let tp = format_type_params(&m.type_params);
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
            out.push_str(&format!("{}Test {}:\n", pad, quote_syle_string(name)));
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
                    quote_syle_string(m)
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

fn format_type_params(type_params: &[String]) -> String {
    if type_params.is_empty() {
        String::new()
    } else {
        format!("<{}>", type_params.join(", "))
    }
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
            format!("fn({}) -> {}", ps.join(", "), format_type(ret))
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
                    s.push_str(&format!(
                        "{}{}.\n",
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
        Literal::String(s) => quote_syle_string(s),
        Literal::Char(c) => quote_syle_char(*c),
        Literal::Bool(b) => b.to_string(),
        Literal::Nothing => "nothing".into(),
    }
}

fn quote_syle_string(s: &str) -> String {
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

fn quote_syle_char(c: char) -> String {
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
