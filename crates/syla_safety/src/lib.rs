//! Ownership, move tracking, borrow checking, and lifetime safety analysis.

use std::collections::{HashMap, HashSet};
use syla_ast::*;
use syla_diagnostics::{Diagnostic, Span};
use syla_sema::CheckedProgram;
use syla_types::Type;

#[derive(Debug, Clone)]
pub struct SafetyReport {
    pub diagnostics: Vec<Diagnostic>,
    /// Variables tracked as owned at scope exits for deterministic cleanup emission.
    pub checked_scopes: usize,
}

pub fn verify(checked: &CheckedProgram) -> SafetyReport {
    let mut analyzer = SafetyAnalyzer::new(checked);
    analyzer.run();
    SafetyReport {
        diagnostics: analyzer.diagnostics,
        checked_scopes: analyzer.checked_scopes,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum OwnState {
    Owned,
    Moved(Span),
    MaybeMoved(Span),
}

#[derive(Debug, Clone)]
struct Slot {
    ty: Type,
    mutable: bool,
    state: OwnState,
    field_states: HashMap<Vec<String>, OwnState>,
    shared_borrows: Vec<String>,
    mut_borrow: Option<String>,
    borrowed_targets: Vec<(String, bool)>, // (target_var, is_mut)
}

impl Slot {
    fn new(ty: Type, mutable: bool) -> Self {
        Self {
            ty,
            mutable,
            state: OwnState::Owned,
            field_states: HashMap::new(),
            shared_borrows: Vec::new(),
            mut_borrow: None,
            borrowed_targets: Vec::new(),
        }
    }
}

struct SafetyAnalyzer<'a> {
    checked: &'a CheckedProgram,
    scopes: Vec<HashMap<String, Slot>>,
    diagnostics: Vec<Diagnostic>,
    loop_vars_stack: Vec<HashSet<String>>,
    /// Active loops, innermost last, collecting `break`/`continue` exit states.
    loop_ctxs: Vec<LoopCtx>,
    /// Set when the current statement list has diverged (return/break/continue).
    diverged: bool,
    /// Future statement slices up the enclosing AST stack; `Some(loop_depth)` means the slice
    /// represents an enclosing loop back-edge and only keeps borrows from scope `< loop_depth` live.
    future_stmts: Vec<(Option<usize>, &'a [Stmt])>,
    future_exprs: Vec<&'a Expr>,
    in_function: bool,
    checked_scopes: usize,
}

struct LoopCtx {
    breaks: Vec<Vec<HashMap<String, Slot>>>,
    continues: Vec<Vec<HashMap<String, Slot>>>,
}

impl<'a> SafetyAnalyzer<'a> {
    fn new(checked: &'a CheckedProgram) -> Self {
        Self {
            checked,
            scopes: vec![HashMap::new()],
            diagnostics: Vec::new(),
            loop_vars_stack: Vec::new(),
            loop_ctxs: Vec::new(),
            diverged: false,
            future_stmts: Vec::new(),
            future_exprs: Vec::new(),
            in_function: false,
            checked_scopes: 1,
        }
    }

    fn span_key(span: Span) -> (usize, usize) {
        (span.start, span.end)
    }

    fn expr_type(&self, span: Span) -> Type {
        self.checked
            .expr_types
            .get(&Self::span_key(span))
            .cloned()
            .unwrap_or(Type::Any)
    }

    fn error(
        &mut self,
        code: &str,
        title: &str,
        msg: impl Into<String>,
        span: Span,
        help: Option<&str>,
    ) {
        let mut d = Diagnostic::error(code, title, msg, span);
        if let Some(h) = help {
            d = d.with_help(h);
        }
        self.diagnostics.push(d);
    }

    fn push_scope(&mut self) {
        self.scopes.push(HashMap::new());
        self.checked_scopes += 1;
    }

    fn pop_scope(&mut self) {
        if let Some(scope) = self.scopes.pop() {
            // Release any borrows owned by bindings leaving this scope
            for (bname, slot) in scope {
                for (target, is_mut) in slot.borrowed_targets {
                    self.release_borrow(&target, &bname, is_mut);
                }
            }
        }
    }

    fn release_borrow(&mut self, target: &str, borrower: &str, is_mut: bool) {
        for scope in self.scopes.iter_mut().rev() {
            if let Some(slot) = scope.get_mut(target) {
                if is_mut {
                    if slot.mut_borrow.as_deref() == Some(borrower) {
                        slot.mut_borrow = None;
                    }
                } else {
                    slot.shared_borrows.retain(|b| b != borrower);
                }
                return;
            }
        }
    }

    fn find_slot(&self, name: &str) -> Option<(usize, &Slot)> {
        for (idx, scope) in self.scopes.iter().enumerate().rev() {
            if let Some(slot) = scope.get(name) {
                return Some((idx, slot));
            }
        }
        None
    }

    fn find_slot_mut(&mut self, name: &str) -> Option<(usize, &mut Slot)> {
        for (idx, scope) in self.scopes.iter_mut().enumerate().rev() {
            if let Some(slot) = scope.get_mut(name) {
                return Some((idx, slot));
            }
        }
        None
    }

    fn is_ident_live_in_continuation(&self, name: &str, scope_idx: usize, remaining: &[Stmt]) -> bool {
        if remaining.iter().any(|later| stmt_mentions_ident(later, name)) {
            return true;
        }
        for (loop_depth, slice) in &self.future_stmts {
            if let Some(d) = loop_depth
                && scope_idx >= *d {
                    continue;
                }
            if slice.iter().any(|later| stmt_mentions_ident(later, name)) {
                return true;
            }
        }
        self.future_exprs.iter().any(|e| expr_mentions_ident(e, name))
    }

    fn release_dead_borrows(&mut self, remaining: &[Stmt]) {
        type DeadBorrowEntry = (usize, String, Vec<(String, bool)>);
        let mut to_release: Vec<DeadBorrowEntry> = Vec::new();
        for (scope_idx, scope) in self.scopes.iter().enumerate() {
            for (bname, slot) in scope {
                if !slot.borrowed_targets.is_empty()
                    && !self.is_ident_live_in_continuation(bname, scope_idx, remaining)
                {
                    to_release.push((scope_idx, bname.clone(), slot.borrowed_targets.clone()));
                }
            }
        }
        for (scope_idx, bname, targets) in to_release {
            if let Some(slot) = self.scopes[scope_idx].get_mut(&bname) {
                slot.borrowed_targets.clear();
            }
            for (target, is_mut) in targets {
                self.release_borrow(&target, &bname, is_mut);
            }
        }
    }

    fn run(&mut self) {
        let stmts = &self.checked.program.statements;
        self.diverged = false;
        self.check_stmt_list(stmts);
    }

    fn check_stmt_list(&mut self, stmts: &'a [Stmt]) {
        for (i, stmt) in stmts.iter().enumerate() {
            if self.diverged {
                break;
            }
            // Release any outer/local borrows that are dead before this statement begins
            self.release_dead_borrows(&stmts[i..]);
            let is_loop = matches!(
                stmt.kind,
                StmtKind::While { .. }
                    | StmtKind::Repeat { .. }
                    | StmtKind::ForEach { .. }
                    | StmtKind::ForEachPattern { .. }
                    | StmtKind::ForRange { .. }
            );
            if is_loop {
                let entry_depth = self.scopes.len();
                self.future_stmts.push((Some(entry_depth), &stmts[i..]));
            } else {
                self.future_stmts.push((None, &stmts[i + 1..]));
            }
            self.check_stmt(stmt);
            self.future_stmts.pop();
            // Release borrows whose last use was inside `stmt`
            self.release_dead_borrows(&stmts[i + 1..]);
        }
    }

    /// Analyze a nested block, reporting whether every path through it diverges.
    fn check_body(&mut self, stmts: &'a [Stmt]) -> bool {
        self.diverged = false;
        self.check_stmt_list(stmts);
        self.diverged
    }

    fn check_stmt(&mut self, stmt: &'a Stmt) {
        match &stmt.kind {
            StmtKind::VarDecl {
                name,
                mutable,
                value,
                ..
            } => {
                // Check if conventional reassignment
                if self.checked.reassignments.contains(&Self::span_key(stmt.span)) {
                    self.check_expr_move(value);
                    if let Some((_, slot)) = self.find_slot_mut(name) {
                        if slot.mut_borrow.is_some() || !slot.shared_borrows.is_empty() {
                            self.error(
                                "E0304",
                                "Cannot reassign borrowed variable",
                                format!("Cannot reassign `{}` while it is actively borrowed.", name),
                                stmt.span,
                                Some("Wait until borrows of this variable are no longer used."),
                            );
                        } else {
                            slot.state = OwnState::Owned;
                            slot.field_states.clear();
                        }
                    }
                    return;
                }

                let borrow_source = extract_borrow_source(value);
                let mut alias_targets = Vec::new();
                let mut moved_from_ident: Option<String> = None;
                let lambda_borrows = if borrow_source.is_none() {
                    if let ExprKind::Lambda { params, body, .. } = &value.kind {
                        self.collect_lambda_borrow_captures(params, body)
                    } else {
                        alias_targets = self.collect_expr_borrow_targets(value);
                        if let ExprKind::Ident(src) = &value.kind
                            && !alias_targets.is_empty()
                        {
                            moved_from_ident = Some(src.clone());
                        }
                        Vec::new()
                    }
                } else {
                    Vec::new()
                };

                if borrow_source.is_some() {
                    self.check_expr_borrow(value);
                } else {
                    self.check_expr_move(value);
                }
                let ty = self.expr_type(value.span);
                let mut borrowed_targets = Vec::new();
                if let Some((target, is_mut)) = borrow_source {
                    self.register_named_borrow(&target, name, is_mut, stmt.span);
                    borrowed_targets.push((target, is_mut));
                } else if !lambda_borrows.is_empty() {
                    for (target, is_mut) in lambda_borrows {
                        // Only register borrow if the lambda didn't already move `target`
                        let is_still_owned = self
                            .find_slot(&target)
                            .is_some_and(|(_, s)| s.state == OwnState::Owned);
                        if is_still_owned {
                            self.register_named_borrow(&target, name, is_mut, stmt.span);
                            borrowed_targets.push((target, is_mut));
                        }
                    }
                } else if !alias_targets.is_empty() {
                    let mut src_transferred_mut = false;
                    if let Some(src_name) = &moved_from_ident
                        && let Some((_, src_slot)) = self.find_slot_mut(src_name)
                        && matches!(src_slot.state, OwnState::Moved(_))
                    {
                        src_transferred_mut = true;
                        src_slot.borrowed_targets.clear();
                    }
                    for (target, is_mut) in alias_targets {
                        if is_mut && src_transferred_mut {
                            if let Some(src_name) = &moved_from_ident {
                                self.release_borrow(&target, src_name, true);
                            }
                            self.register_named_borrow(&target, name, true, stmt.span);
                            borrowed_targets.push((target, true));
                        } else if !is_mut {
                            self.register_named_borrow(&target, name, false, stmt.span);
                            borrowed_targets.push((target, false));
                        }
                    }
                }

                if let Some(top) = self.scopes.last_mut() {
                    let mut slot = Slot::new(ty, *mutable);
                    slot.borrowed_targets = borrowed_targets;
                    top.insert(name.clone(), slot);
                }
            }

            StmtKind::LetPattern { pattern, value, .. } => {
                self.check_expr_move(value);
                let val_ty = self.expr_type(value.span);
                self.bind_pattern_slots(pattern, &val_ty);
            }

            StmtKind::ConstDecl { name, value, .. } => {
                self.check_expr_move(value);
                let ty = self.expr_type(value.span);
                if let Some(top) = self.scopes.last_mut() {
                    top.insert(name.clone(), Slot::new(ty, false));
                }
            }

            StmtKind::Assign { target, op, value } => {
                self.check_expr_move(value);
                match target {
                    AssignTarget::Ident(name, span) => {
                        if let Some((_, slot)) = self.find_slot_mut(name) {
                            if slot.mut_borrow.is_some() || !slot.shared_borrows.is_empty() {
                                self.error(
                                    "E0304",
                                    "Cannot mutate borrowed variable",
                                    format!("Variable `{}` cannot be assigned while borrowed.", name),
                                    *span,
                                    Some("Ensure active borrows end before reassigning."),
                                );
                            } else {
                                slot.state = OwnState::Owned;
                                slot.field_states.clear();
                            }
                        }
                    }
                    AssignTarget::Field { object, field, span } => {
                        // `p.x = v` carries the *root* object (`p`) here, so a bare
                        // identifier is a complete assignment path with an empty
                        // prefix. Without this, field assignment bypassed every
                        // borrowed-root check while `p.x = v` silently mutated a
                        // value observed through a live shared borrow.
                        let field_root = match &object.kind {
                            ExprKind::Ident(root) => Some((root.clone(), Vec::new())),
                            _ => extract_field_path(object),
                        };
                        if let Some((root, mut path)) = field_root {
                            path.push(field.clone());
                            if op.is_some() {
                                self.use_or_move_field(&root, &path, &Type::Any, false, *span);
                            }
                            if let Some((_, slot)) = self.find_slot_mut(&root) {
                                if slot.mut_borrow.is_some() || !slot.shared_borrows.is_empty() {
                                    self.error(
                                        "E0304",
                                        "Cannot mutate borrowed record",
                                        format!("Record `{}` cannot be mutated while borrowed.", root),
                                        *span,
                                        Some("Ensure active borrows end before modifying fields."),
                                    );
                                } else if matches!(
                                    &slot.ty,
                                    Type::Reference { mutable: false, .. }
                                ) {
                                    self.error(
                                        "E0303",
                                        "Cannot mutate through a shared borrow",
                                        format!(
                                            "`{}` is a shared borrow (`borrow`), so its fields cannot be mutated.",
                                            root
                                        ),
                                        *span,
                                        Some("Declare the parameter as `mutably borrow`, or take an owned value."),
                                    );
                                } else if op.is_none() && slot.state == OwnState::Owned {
                                    slot.field_states.remove(&path);
                                }
                            }
                        } else {
                            self.check_expr_borrow(object);
                        }
                    }
                    AssignTarget::Index { object, index, span } => {
                        if let ExprKind::Ident(name) = &object.kind
                            && let Some((_, slot)) = self.find_slot(name)
                                && (slot.mut_borrow.is_some() || !slot.shared_borrows.is_empty()) {
                                    self.error(
                                        "E0304",
                                        "Cannot mutate borrowed variable",
                                        format!("Variable `{}` cannot be mutated while borrowed.", name),
                                        *span,
                                        Some("Ensure active borrows end before modifying elements."),
                                    );
                                }
                        self.check_expr_borrow(object);
                        self.check_expr_borrow(index);
                    }
                }
            }

            StmtKind::FnDecl(f) => {
                let prev_in_fn = self.in_function;
                self.in_function = true;
                self.push_scope();
                for p in &f.params {
                    let base_ty = self
                        .checked
                        .functions
                        .get(&f.name)
                        .and_then(|sig| sig.params.iter().find(|(n, _, _)| n == &p.name))
                        .map(|(_, _, t)| t.clone())
                        .unwrap_or(Type::Any);
                    let ty = match p.ownership {
                        OwnershipMode::Borrow => Type::Reference {
                            mutable: false,
                            inner: Box::new(base_ty),
                        },
                        OwnershipMode::BorrowMut => Type::Reference {
                            mutable: true,
                            inner: Box::new(base_ty),
                        },
                        _ => base_ty,
                    };
                    if let Some(top) = self.scopes.last_mut() {
                        top.insert(
                            p.name.clone(),
                            Slot::new(ty, matches!(p.ownership, OwnershipMode::BorrowMut)),
                        );
                    }
                }
                let prev_diverged = self.diverged;
                self.check_body(&f.body);
                self.pop_scope();
                self.diverged = prev_diverged;
                self.in_function = prev_in_fn;
            }

            StmtKind::ImplBlock { target, methods, .. } => {
                let canon_target = self
                    .checked
                    .resolved_symbols
                    .get(&(stmt.span.file_id.0, stmt.span.start, stmt.span.end))
                    .map(String::as_str)
                    .unwrap_or(target.as_str());
                for m in methods {
                    let prev = self.in_function;
                    self.in_function = true;
                    self.push_scope();
                    let sig = self
                        .checked
                        .methods
                        .get(&(canon_target.to_string(), m.name.clone()));
                    for p in &m.params {
                        let base_ty = sig
                            .and_then(|s| s.params.iter().find(|(n, _, _)| n == &p.name))
                            .map(|(_, _, t)| t.clone())
                            .unwrap_or(Type::Any);
                        let ty = match p.ownership {
                            OwnershipMode::Borrow => Type::Reference {
                                mutable: false,
                                inner: Box::new(base_ty),
                            },
                            OwnershipMode::BorrowMut => Type::Reference {
                                mutable: true,
                                inner: Box::new(base_ty),
                            },
                            _ => base_ty,
                        };
                        if let Some(top) = self.scopes.last_mut() {
                            top.insert(
                                p.name.clone(),
                                Slot::new(ty, matches!(p.ownership, OwnershipMode::BorrowMut)),
                            );
                        }
                    }
                    let prev_diverged = self.diverged;
                    self.check_body(&m.body);
                    self.pop_scope();
                    self.diverged = prev_diverged;
                    self.in_function = prev;
                }
            }

            StmtKind::Yield(expr) => {
                // `Yield` borrows its value rather than consuming ownership
                self.check_expr_borrow(expr);
            }

            StmtKind::Break => {
                if let Some(ctx) = self.loop_ctxs.last_mut() {
                    ctx.breaks.push(self.scopes.clone());
                }
                self.diverged = true;
            }

            StmtKind::Continue => {
                if let Some(ctx) = self.loop_ctxs.last_mut() {
                    ctx.continues.push(self.scopes.clone());
                }
                self.diverged = true;
            }

            StmtKind::Return(Some(expr)) => {
                if self.in_function {
                    let escaping = self.collect_expr_borrow_targets(expr);
                    for (target, _) in escaping {
                        // If `target` is declared in a local function scope (index > 0), forbid returning dangling ref
                        if let Some((scope_idx, _)) = self.find_slot(&target)
                            && scope_idx > 0
                        {
                            self.error(
                                "E0306",
                                "Cannot return reference to local variable",
                                format!(
                                    "Reference to local variable `{}` would dangle after function returns.",
                                    target
                                ),
                                expr.span,
                                Some("Return the owned value directly instead of borrowing a local variable."),
                            );
                            break;
                        }
                    }
                }
                self.check_expr_move(expr);
                self.diverged = true;
            }
            StmtKind::Return(None) => {
                self.diverged = true;
            }

            StmtKind::If {
                cond,
                then_branch,
                else_branch,
            } => {
                self.check_expr_borrow(cond);
                let saved = self.scopes.clone();

                self.scopes = saved.clone();
                self.diverged = false;
                self.push_scope();
                self.check_stmt_list(then_branch);
                self.pop_scope();
                let then_state = self.scopes.clone();
                let then_diverged = self.diverged;

                self.scopes = saved.clone();
                self.diverged = false;
                let (else_state, else_diverged) = if let Some(eb) = else_branch {
                    self.push_scope();
                    self.check_stmt_list(eb);
                    self.pop_scope();
                    (self.scopes.clone(), self.diverged)
                } else {
                    self.release_dead_borrows(&[]);
                    (self.scopes.clone(), false)
                };

                self.scopes = saved;
                let mut reachable = Vec::new();
                if !then_diverged {
                    reachable.push(then_state);
                }
                if !else_diverged {
                    reachable.push(else_state);
                }
                if reachable.is_empty() {
                    self.diverged = true;
                } else {
                    self.merge_all_branch_states(&reachable);
                    self.diverged = false;
                }
            }

            StmtKind::While { cond, body } => {
                self.check_expr_borrow(cond);
                self.check_loop(body, stmt.span, |_| {});
            }

            StmtKind::Repeat { count, body } => {
                self.check_expr_borrow(count);
                self.check_loop(body, stmt.span, |_| {});
            }

            StmtKind::ForEach {
                var,
                iterable,
                body,
            } => {
                self.check_expr_borrow(iterable);
                let elem_ty = match self.expr_type(iterable.span) {
                    Type::List(t) | Type::Set(t) => *t,
                    Type::Map(k, v) => Type::Tuple(vec![*k, *v]),
                    Type::String => Type::Character,
                    _ => Type::Any,
                };
                let bound_var = var.clone();
                self.check_loop(body, stmt.span, move |a| {
                    if let Some(top) = a.scopes.last_mut() {
                        top.insert(bound_var.clone(), Slot::new(elem_ty, false));
                    }
                });
            }

            StmtKind::ForEachPattern {
                pattern,
                iterable,
                body,
            } => {
                self.check_expr_borrow(iterable);
                let elem_ty = match self.expr_type(iterable.span) {
                    Type::List(t) | Type::Set(t) => *t,
                    Type::Map(k, v) => Type::Tuple(vec![*k, *v]),
                    Type::String => Type::Character,
                    _ => Type::Any,
                };
                self.check_loop(body, stmt.span, move |a| {
                    a.bind_pattern_slots(pattern, &elem_ty);
                });
            }

            StmtKind::ForRange {
                var,
                start,
                end,
                body,
                ..
            } => {
                self.check_expr_borrow(start);
                self.check_expr_borrow(end);
                let bound_var = var.clone();
                self.check_loop(body, stmt.span, move |a| {
                    if let Some(top) = a.scopes.last_mut() {
                        top.insert(bound_var.clone(), Slot::new(Type::Integer, false));
                    }
                });
            }

            StmtKind::TestBlock { body, .. } => {
                let prev_diverged = self.diverged;
                self.push_scope();
                self.check_body(body);
                self.pop_scope();
                self.diverged = prev_diverged;
            }

            StmtKind::Assert { cond, .. } => {
                self.check_expr_borrow(cond);
            }

            StmtKind::Expr(expr) => {
                self.check_expr_borrow(expr);
            }

            _ => {}
        }
    }

    /// Control-flow-sensitive loop analysis.
    ///
    /// The body is analyzed once with moves committed normally. Every back edge
    /// (normal body completion and `continue`) must leave outer bindings owned;
    /// otherwise `E0305` is reported at the move. `break` states and the
    /// zero-iteration state are merged into the state that follows the loop, so a
    /// value moved on a break path is still seen as moved afterwards.
    fn check_loop(
        &mut self,
        body: &'a [Stmt],
        loop_span: Span,
        bind: impl FnOnce(&mut Self),
    ) {
        let entry_depth = self.scopes.len();
        let entry = self.scopes.clone();
        let mut outer_vars = HashSet::new();
        for scope in &self.scopes {
            for k in scope.keys() {
                outer_vars.insert(k.clone());
            }
        }

        self.loop_vars_stack.push(outer_vars);
        self.loop_ctxs.push(LoopCtx {
            breaks: Vec::new(),
            continues: Vec::new(),
        });
        self.diverged = false;
        self.push_scope();
        bind(self);
        self.check_stmt_list(body);
        let body_diverged = self.diverged;
        self.pop_scope();
        self.loop_vars_stack.pop();
        let ctx = self
            .loop_ctxs
            .pop()
            .expect("loop context pushed above is present");

        // Body-end state after body-local bindings and their borrows are gone.
        let body_state = self.scopes.clone();

        let mut reported: HashSet<(String, Vec<String>)> = HashSet::new();
        if !body_diverged {
            self.report_loop_back_edge(
                &entry,
                &body_state,
                entry_depth,
                loop_span,
                &mut reported,
            );
        }
        for state in &ctx.continues {
            self.report_loop_back_edge(&entry, state, entry_depth, loop_span, &mut reported);
        }

        let mut sources: Vec<Vec<HashMap<String, Slot>>> = Vec::new();
        sources.push(entry[..entry_depth].to_vec());
        if !body_diverged {
            sources.push(body_state[..entry_depth].to_vec());
        }
        for state in &ctx.continues {
            sources.push(state[..entry_depth].to_vec());
        }
        for state in &ctx.breaks {
            sources.push(state[..entry_depth].to_vec());
        }

        self.scopes = entry[..entry_depth].to_vec();
        self.merge_all_branch_states(&sources);
        self.prune_outer_borrows(entry_depth);
        self.diverged = false;
    }

    fn report_loop_back_edge(
        &mut self,
        entry: &[HashMap<String, Slot>],
        state: &[HashMap<String, Slot>],
        entry_depth: usize,
        loop_span: Span,
        reported: &mut HashSet<(String, Vec<String>)>,
    ) {
        for (idx, scope) in state.iter().take(entry_depth).enumerate() {
            for (name, slot) in scope {
                let entry_slot = entry.get(idx).and_then(|s| s.get(name));
                let entry_moved = entry_slot.is_some_and(|s| {
                    matches!(s.state, OwnState::Moved(_) | OwnState::MaybeMoved(_))
                });
                match &slot.state {
                    // Already moved before the loop: not a loop-carried move.
                    _ if entry_moved => {}
                    OwnState::Moved(sp) | OwnState::MaybeMoved(sp) => {
                        if reported.insert((name.clone(), Vec::new())) {
                            self.error(
                                "E0305",
                                "Loop move is not restored",
                                format!(
                                    "`{}` is moved inside the loop but not reinitialized before the next iteration.",
                                    name
                                ),
                                *sp,
                                Some(&format!(
                                    "Reassign `{}` on every continuing path before the loop repeats, or use `Clone {}`.",
                                    name, name
                                )),
                            );
                        }
                    }
                    OwnState::Owned => {}
                }
                if entry_moved {
                    continue;
                }
                for (path, fstate) in &slot.field_states {
                    let sp = match fstate {
                        OwnState::Moved(sp) | OwnState::MaybeMoved(sp) => *sp,
                        OwnState::Owned => continue,
                    };
                    let entry_field_moved = entry_slot
                        .and_then(|s| s.field_states.get(path))
                        .is_some_and(|fs| {
                            matches!(fs, OwnState::Moved(_) | OwnState::MaybeMoved(_))
                        });
                    if entry_field_moved {
                        continue;
                    }
                    if reported.insert((name.clone(), path.clone())) {
                        self.error(
                            "E0305",
                            "Loop field move is not restored",
                            format!(
                                "`{}.{}` is moved inside the loop but not reinitialized before the next iteration.",
                                name,
                                path.join(".")
                            ),
                            sp,
                            Some("Reassign the field on every continuing path, or clone it."),
                        );
                    }
                }
            }
        }
        let _ = loop_span;
    }

    fn prune_outer_borrows(&mut self, entry_depth: usize) {
        let mut visible: HashSet<String> = HashSet::new();
        for scope in self.scopes.iter().take(entry_depth) {
            for name in scope.keys() {
                visible.insert(name.clone());
            }
        }
        for scope in self.scopes.iter_mut().take(entry_depth) {
            for slot in scope.values_mut() {
                slot.shared_borrows.retain(|b| visible.contains(b));
                if slot
                    .mut_borrow
                    .as_ref()
                    .is_some_and(|b| !visible.contains(b))
                {
                    slot.mut_borrow = None;
                }
                slot.borrowed_targets.retain(|(target, _)| visible.contains(target));
            }
        }
    }

    fn merge_own_state(s1: Option<&OwnState>, s2: Option<&OwnState>) -> OwnState {
        match (s1.cloned(), s2.cloned()) {
            (Some(OwnState::Moved(sp)), Some(OwnState::Moved(_))) => OwnState::Moved(sp),
            (Some(OwnState::Moved(sp)), _) | (_, Some(OwnState::Moved(sp))) => {
                OwnState::MaybeMoved(sp)
            }
            (Some(OwnState::MaybeMoved(sp)), _) | (_, Some(OwnState::MaybeMoved(sp))) => {
                OwnState::MaybeMoved(sp)
            }
            _ => OwnState::Owned,
        }
    }

    fn merge_all_branch_states(&mut self, branch_states: &[Vec<HashMap<String, Slot>>]) {
        if branch_states.is_empty() {
            return;
        }
        let len = branch_states.iter().map(|s| s.len()).fold(self.scopes.len(), usize::min);
        for i in 0..len {
            let keys: Vec<String> = self.scopes[i].keys().cloned().collect();
            for k in keys {
                let mut merged_state = branch_states[0][i]
                    .get(&k)
                    .map(|s| s.state.clone())
                    .unwrap_or(OwnState::Owned);
                for branch in &branch_states[1..] {
                    let next_s = branch[i].get(&k).map(|s| &s.state);
                    merged_state = Self::merge_own_state(Some(&merged_state), next_s);
                }

                // Merge partial record field moves across branches
                let mut all_field_paths: HashSet<Vec<String>> = HashSet::new();
                for branch in branch_states {
                    if let Some(slot) = branch[i].get(&k) {
                        for p in slot.field_states.keys() {
                            all_field_paths.insert(p.clone());
                        }
                    }
                }
                let mut merged_fields = HashMap::new();
                for fpath in all_field_paths {
                    let mut fs = branch_states[0][i]
                        .get(&k)
                        .and_then(|s| s.field_states.get(&fpath))
                        .cloned()
                        .unwrap_or(OwnState::Owned);
                    for branch in &branch_states[1..] {
                        let next_fs = branch[i].get(&k).and_then(|s| s.field_states.get(&fpath));
                        fs = Self::merge_own_state(Some(&fs), next_fs);
                    }
                    if fs != OwnState::Owned {
                        merged_fields.insert(fpath, fs);
                    }
                }

                // Merge active borrows conservatively (union of any still-live outer borrows;
                // dead ones will immediately be released by NLL at the statement boundary)
                let mut shared_union = Vec::new();
                let mut mut_b: Option<String> = None;
                let mut bt_union: Vec<(String, bool)> = Vec::new();
                for branch in branch_states {
                    if let Some(slot) = branch[i].get(&k) {
                        for sb in &slot.shared_borrows {
                            if !shared_union.contains(sb) {
                                shared_union.push(sb.clone());
                            }
                        }
                        if mut_b.is_none() {
                            mut_b = slot.mut_borrow.clone();
                        }
                        for bt in &slot.borrowed_targets {
                            if !bt_union.contains(bt) {
                                bt_union.push(bt.clone());
                            }
                        }
                    }
                }

                if let Some(slot) = self.scopes[i].get_mut(&k) {
                    slot.state = merged_state;
                    slot.field_states = merged_fields;
                    slot.shared_borrows = shared_union;
                    slot.mut_borrow = mut_b;
                    slot.borrowed_targets = bt_union;
                }
            }
        }
    }

    fn register_named_borrow(&mut self, target: &str, borrower: &str, is_mut: bool, span: Span) {
        let mut err: Option<(&str, &str, String, Option<&str>)> = None;
        if let Some((_, slot)) = self.find_slot_mut(target) {
            match &slot.state {
                OwnState::Moved(sp) | OwnState::MaybeMoved(sp) => {
                    err = Some((
                        "E0301",
                        "Borrow of moved value",
                        format!(
                            "Cannot borrow `{}` because it was already moved at byte {}.",
                            target, sp.start
                        ),
                        Some("Clone or keep ownership before borrowing."),
                    ));
                }
                OwnState::Owned => {
                    if !slot.field_states.is_empty() {
                        err = Some((
                            "E0301",
                            "Borrow of partially moved value",
                            format!(
                                "Cannot borrow `{}` as a whole because one or more of its fields were moved.",
                                target
                            ),
                            Some("Access only unmoved or Copy fields, or clone fields before moving."),
                        ));
                    } else if is_mut {
                        if !slot.mutable {
                            err = Some((
                                "E0303",
                                "Cannot mutably borrow immutable variable",
                                format!("Cannot take mutable borrow of immutable variable `{}`.", target),
                                Some("Declare the variable with `mutable` to allow mutable borrows."),
                            ));
                        } else if let Some(prev) = &slot.mut_borrow {
                            err = Some((
                                "E0302",
                                "Conflicting mutable borrow",
                                format!(
                                    "Cannot mutably borrow `{}` because `{}` already holds a mutable borrow.",
                                    target, prev
                                ),
                                Some("Only one mutable borrow may be active at a time."),
                            ));
                        } else if !slot.shared_borrows.is_empty() {
                            err = Some((
                                "E0302",
                                "Conflicting mutable borrow",
                                format!(
                                    "Cannot mutably borrow `{}` while shared borrow(s) `{}` are active.",
                                    target,
                                    slot.shared_borrows.join(", ")
                                ),
                                Some("End shared borrows before creating a mutable borrow."),
                            ));
                        } else {
                            slot.mut_borrow = Some(borrower.to_string());
                        }
                    } else if let Some(prev) = &slot.mut_borrow {
                        err = Some((
                            "E0302",
                            "Conflicting shared borrow",
                            format!(
                                "Cannot borrow `{}` while mutable borrow `{}` is active.",
                                target, prev
                            ),
                            Some("Wait until the mutable borrow ends before taking shared borrows."),
                        ));
                    } else if !slot.shared_borrows.iter().any(|b| b == borrower) {
                        slot.shared_borrows.push(borrower.to_string());
                    }
                }
            }
        }
        if let Some((code, title, msg, help)) = err {
            self.error(code, title, msg, span, help);
        }
    }

    fn check_expr_move(&mut self, expr: &'a Expr) {
        self.check_expr_with_mode(expr, true);
    }

    fn check_expr_borrow(&mut self, expr: &'a Expr) {
        self.check_expr_with_mode(expr, false);
    }

    fn check_expr_with_mode(&mut self, expr: &'a Expr, is_move: bool) {
        match &expr.kind {
            ExprKind::Ident(name) => self.use_or_move_var(name, is_move, expr.span),
            ExprKind::FieldAccess { object, .. } => {
                if let Some((root, path)) = extract_field_path(expr) {
                    let ty = self.expr_type(expr.span);
                    self.use_or_move_field(&root, &path, &ty, is_move, expr.span);
                } else {
                    self.check_expr_borrow(object);
                }
            }
            ExprKind::Match { scrutinee, arms } => {
                self.check_match_expr(scrutinee, arms, is_move);
            }
            ExprKind::IfExpr {
                cond,
                then_expr,
                else_expr,
            } => {
                self.check_expr_borrow(cond);
                let saved = self.scopes.clone();
                self.check_expr_with_mode(then_expr, is_move);
                let then_s = self.scopes.clone();
                self.scopes = saved;
                self.check_expr_with_mode(else_expr, is_move);
                let else_s = self.scopes.clone();
                self.merge_all_branch_states(&[then_s, else_s]);
            }
            _ => self.check_expr_children_default(expr),
        }
    }

    fn check_match_expr(&mut self, scrutinee: &'a Expr, arms: &'a [MatchArm], is_move: bool) {
        self.check_expr_borrow(scrutinee);
        let scr_ty = self.expr_type(scrutinee.span);
        let saved = self.scopes.clone();
        let mut arm_states = Vec::with_capacity(arms.len());

        for arm in arms {
            self.scopes = saved.clone();
            self.diverged = false;
            // NLL across match arms: outer borrows not used in this arm or after the match expire
            self.future_exprs.push(&arm.body);
            if let Some(g) = &arm.guard {
                self.future_exprs.push(g);
            }
            self.release_dead_borrows(&[]);
            if arm.guard.is_some() {
                self.future_exprs.pop();
            }
            self.future_exprs.pop();

            self.push_scope();
            self.bind_pattern_slots(&arm.pattern, &scr_ty);
            if let Some(g) = &arm.guard {
                self.check_expr_borrow(g);
            }
            self.check_expr_with_mode(&arm.body, is_move);
            self.pop_scope();
            if !self.diverged {
                arm_states.push(self.scopes.clone());
            }
        }

        self.scopes = saved;
        if arm_states.is_empty() {
            self.diverged = true;
        } else {
            self.merge_all_branch_states(&arm_states);
            self.diverged = false;
        }
    }

    fn bind_pattern_slots(&mut self, pat: &Pattern, scrutinee_ty: &Type) {
        match pat {
            Pattern::Wildcard(_) | Pattern::Literal(_, _) => {}
            Pattern::Ident(name, _) => {
                if let Some(top) = self.scopes.last_mut() {
                    top.insert(name.clone(), Slot::new(scrutinee_ty.clone(), false));
                }
            }
            Pattern::Tuple(elems, _) => {
                let elem_tys = match scrutinee_ty {
                    Type::Tuple(ts) => ts.clone(),
                    _ => Vec::new(),
                };
                for (i, sub) in elems.iter().enumerate() {
                    let sub_ty = elem_tys.get(i).cloned().unwrap_or(Type::Any);
                    self.bind_pattern_slots(sub, &sub_ty);
                }
            }
            Pattern::Record { name, fields, .. } => {
                let field_tys: HashMap<String, Type> = self
                    .checked
                    .records
                    .get(name)
                    .map(|rec| {
                        let type_args = match scrutinee_ty {
                            Type::Record { type_args, .. } => type_args.clone(),
                            _ => Vec::new(),
                        };
                        let subst: HashMap<String, Type> = rec
                            .type_params
                            .iter()
                            .zip(type_args.iter())
                            .map(|(p, a)| (p.clone(), a.clone()))
                            .collect();
                        rec.fields
                            .iter()
                            .map(|(fnm, fty)| (fnm.clone(), fty.substitute(&subst)))
                            .collect()
                    })
                    .unwrap_or_default();
                for (fname, fpat) in fields {
                    let fty = field_tys.get(fname).cloned().unwrap_or(Type::Any);
                    self.bind_pattern_slots(fpat, &fty);
                }
            }
            Pattern::Variant { path, bindings, .. } => {
                let var_name = path.last().map(|s| s.as_str()).unwrap_or("");
                let choice_name = if path.len() >= 2 {
                    path[0].as_str()
                } else {
                    match scrutinee_ty {
                        Type::Choice { name, .. } => name.as_str(),
                        Type::Option(_) => "Option",
                        Type::Result(_, _) => "Result",
                        _ => "",
                    }
                };
                let payload_tys: Vec<Type> = self
                    .checked
                    .choices
                    .get(choice_name)
                    .and_then(|c| c.variants.iter().find(|v| v.name == var_name))
                    .map(|v| {
                        let type_args = match scrutinee_ty {
                            Type::Choice { type_args, .. } => type_args.clone(),
                            Type::Option(t) => vec![(**t).clone()],
                            Type::Result(o, e) => vec![(**o).clone(), (**e).clone()],
                            _ => Vec::new(),
                        };
                        let subst: HashMap<String, Type> = self.checked.choices[choice_name]
                            .type_params
                            .iter()
                            .zip(type_args.iter())
                            .map(|(p, a)| (p.clone(), a.clone()))
                            .collect();
                        v.payload.iter().map(|t| t.substitute(&subst)).collect()
                    })
                    .unwrap_or_default();
                for (i, b) in bindings.iter().enumerate() {
                    let bty = payload_tys.get(i).cloned().unwrap_or(Type::Any);
                    self.bind_pattern_slots(b, &bty);
                }
            }
        }
    }

    fn check_expr_children_default(&mut self, expr: &'a Expr) {
        match &expr.kind {
            ExprKind::Ident(name) => self.use_or_move_var(name, false, expr.span),
            ExprKind::Literal(_) | ExprKind::Path(_) => {}
            ExprKind::Binary { left, right, .. } => {
                self.check_expr_borrow(left);
                self.check_expr_borrow(right);
            }
            ExprKind::Unary { expr: inner, .. } => self.check_expr_borrow(inner),
            ExprKind::IfExpr {
                cond,
                then_expr,
                else_expr,
            } => {
                self.check_expr_borrow(cond);
                let saved = self.scopes.clone();
                self.check_expr_move(then_expr);
                let then_s = self.scopes.clone();
                self.scopes = saved;
                self.check_expr_move(else_expr);
                let else_s = self.scopes.clone();
                self.merge_all_branch_states(&[then_s, else_s]);
            }
            ExprKind::Call { callee, args } => {
                let resolved = self
                    .checked
                    .resolved_symbols
                    .get(&(callee.span.file_id.0, callee.span.start, callee.span.end))
                    .cloned();
                let full_path = resolved.or_else(|| match &callee.kind {
                    ExprKind::Ident(n) => Some(n.clone()),
                    ExprKind::Path(p) => Some(p.join("::")),
                    _ => None,
                });
                let sig_params = full_path
                    .as_ref()
                    .and_then(|n| self.checked.functions.get(n))
                    .map(|s| s.params.clone());

                if !matches!(callee.kind, ExprKind::Ident(_) | ExprKind::Path(_)) {
                    self.check_expr_borrow(callee);
                }
                for (i, arg) in args.iter().enumerate() {
                    let mode = sig_params
                        .as_ref()
                        .and_then(|ps| ps.get(i))
                        .map(|(_, m, _)| *m)
                        .unwrap_or(OwnershipMode::Default);
                    match mode {
                        OwnershipMode::Borrow | OwnershipMode::BorrowMut => {
                            self.check_expr_borrow(arg);
                        }
                        OwnershipMode::Owned | OwnershipMode::Default => {
                            self.check_expr_move(arg);
                        }
                    }
                }
                if full_path.as_deref() == Some("__syla_async_block")
                    && let Some(a) = args.first()
                    && let ExprKind::Lambda { params, body, .. } = &a.kind
                {
                    let mut bound: HashSet<String> = params.iter().map(|p| p.name.clone()).collect();
                    let mut captures = Vec::new();
                    collect_free_vars_in_expr(body, &mut bound, &mut captures);
                    let mut seen = HashSet::new();
                    for (cap_name, cap_span) in captures {
                        if !seen.insert(cap_name.clone()) {
                            continue;
                        }
                        if let Some((_, slot)) = self.find_slot(&cap_name)
                            && (matches!(slot.ty, Type::Reference { .. }) || !slot.borrowed_targets.is_empty())
                        {
                            self.error(
                                "E0306",
                                "Cannot capture borrowed reference in `async` block",
                                format!(
                                    "Borrowed reference `{}` cannot escape into an `async` block.",
                                    cap_name
                                ),
                                cap_span,
                                Some("Clone or move the underlying value instead of capturing a borrow across suspension points."),
                            );
                        }
                    }
                }
            }
            ExprKind::MethodCall {
                receiver,
                method,
                args,
            } => {
                let mut inner_recv_ty = self.expr_type(receiver.span);
                while let Type::Reference { inner, .. } = inner_recv_ty {
                    inner_recv_ty = *inner;
                }
                let method_sig = match &inner_recv_ty {
                    Type::Record { name, .. } | Type::Choice { name, .. } => {
                        self.checked.methods.get(&(name.clone(), method.clone())).cloned()
                    }
                    _ => None,
                };
                let self_mode = method_sig
                    .as_ref()
                    .and_then(|s| s.params.iter().find(|(n, _, _)| n == "self"))
                    .map(|(_, m, _)| *m);
                let needs_mut = matches!(method.as_str(), "push" | "pop" | "insert" | "remove")
                    || matches!(self_mode, Some(OwnershipMode::BorrowMut));
                if needs_mut {
                    let root_name = match &receiver.kind {
                        ExprKind::Ident(n) => Some(n.clone()),
                        ExprKind::FieldAccess { .. } => extract_field_path(receiver).map(|(r, _)| r),
                        _ => None,
                    };
                    if let Some(name) = root_name
                        && let Some((_, slot)) = self.find_slot(&name) {
                            if !slot.mutable {
                                self.error(
                                    "E0303",
                                    "Cannot mutate immutable value",
                                    format!("Method `.{}()` requires `{}` to be mutable.", method, name),
                                    expr.span,
                                    Some(&format!("Declare `{}` as `mutable`.", name)),
                                );
                            } else if slot.mut_borrow.is_some() || !slot.shared_borrows.is_empty() {
                                self.error(
                                    "E0302",
                                    "Cannot mutate borrowed variable",
                                    format!(
                                        "Cannot call mutating method `.{}()` on `{}` while borrowed.",
                                        method, name
                                    ),
                                    expr.span,
                                    None,
                                );
                            }
                        }
                }
                if matches!(self_mode, Some(OwnershipMode::Owned)) {
                    self.check_expr_move(receiver);
                } else {
                    self.check_expr_borrow(receiver);
                }
                let explicit_modes: Option<Vec<OwnershipMode>> = method_sig.as_ref().map(|s| {
                    s.params
                        .iter()
                        .filter(|(n, _, _)| n != "self")
                        .map(|(_, m, _)| *m)
                        .collect()
                });
                for (i, a) in args.iter().enumerate() {
                    if let Some(modes) = &explicit_modes {
                        match modes.get(i).copied().unwrap_or(OwnershipMode::Default) {
                            OwnershipMode::Borrow | OwnershipMode::BorrowMut => {
                                self.check_expr_borrow(a);
                            }
                            OwnershipMode::Owned | OwnershipMode::Default => {
                                self.check_expr_move(a);
                            }
                        }
                    } else if matches!(
                        method.as_str(),
                        "push" | "insert" | "send" | "try_send" | "send_result" | "send_async"
                    ) || (matches!(inner_recv_ty, Type::FutureExecutor)
                        && matches!(method.as_str(), "spawn" | "block_on"))
                    {
                        self.check_expr_move(a);
                    } else {
                        self.check_expr_borrow(a);
                    }
                }
                if matches!(inner_recv_ty, Type::TaskScope)
                    && method == "spawn"
                    && let Some(a) = args.first()
                    && let ExprKind::Lambda { params, body, .. } = &a.kind
                {
                    let mut bound: HashSet<String> = params.iter().map(|p| p.name.clone()).collect();
                    let mut captures = Vec::new();
                    collect_free_vars_in_expr(body, &mut bound, &mut captures);
                    self.finalize_spawn_capture_check(captures, a.span);
                }
            }
            ExprKind::FieldAccess { object, .. } => self.check_expr_borrow(object),
            ExprKind::Index { object, index } => {
                self.check_expr_borrow(object);
                self.check_expr_borrow(index);
            }
            ExprKind::List(items) | ExprKind::Tuple(items) => {
                for item in items {
                    self.check_expr_move(item);
                }
            }
            ExprKind::Map(pairs) => {
                for (k, v) in pairs {
                    self.check_expr_move(k);
                    self.check_expr_move(v);
                }
            }
            ExprKind::RecordLit { fields, .. } => {
                for (_, val) in fields {
                    self.check_expr_move(val);
                }
            }
            ExprKind::Range { start, end, .. } => {
                self.check_expr_borrow(start);
                self.check_expr_borrow(end);
            }
            ExprKind::Lambda { params, body, .. } => {
                let param_tys = match self.expr_type(expr.span) {
                    Type::Function { params: pts, .. } => pts,
                    _ => Vec::new(),
                };
                // A lambda body has its own control flow: a `return` inside a closure
                // must not make the enclosing statement's following code unreachable.
                let prev_diverged = self.diverged;
                self.push_scope();
                for (i, p) in params.iter().enumerate() {
                    let pty = param_tys.get(i).cloned().unwrap_or(Type::Any);
                    if let Some(top) = self.scopes.last_mut() {
                        top.insert(
                            p.name.clone(),
                            Slot::new(pty, matches!(p.ownership, OwnershipMode::BorrowMut)),
                        );
                    }
                }
                // Lambda body evaluates to return value, so returning a non-Copy capture moves it!
                self.check_expr_move(body);
                self.pop_scope();
                self.diverged = prev_diverged;
            }
            ExprKind::Match { scrutinee, arms } => {
                self.check_match_expr(scrutinee, arms, false);
            }
            ExprKind::Block { stmts, tail } => {
                self.push_scope();
                if let Some(t) = tail.as_deref() {
                    self.future_exprs.push(t);
                }
                let block_diverged = self.check_body(stmts);
                if let Some(t) = tail.as_deref() {
                    self.future_exprs.pop();
                    if !block_diverged {
                        self.check_expr_move(t);
                    }
                }
                self.pop_scope();
                self.diverged = block_diverged;
            }
            ExprKind::Borrow { expr: inner, mutable } => {
                if let ExprKind::Ident(name) = &inner.kind {
                    if let Some((_, slot)) = self.find_slot(name)
                        && *mutable && !slot.mutable {
                            self.error(
                                "E0303",
                                "Cannot mutably borrow immutable variable",
                                format!("Variable `{}` is immutable and cannot be mutably borrowed.", name),
                                expr.span,
                                Some("Declare it with `mutable` to allow `&mut` borrows."),
                            );
                        }
                } else if let Some((root, _)) = extract_field_path(inner)
                    && let Some((_, slot)) = self.find_slot(&root)
                        && *mutable && !slot.mutable {
                            self.error(
                                "E0303",
                                "Cannot mutably borrow field of immutable variable",
                                format!("Variable `{}` is immutable and cannot be mutably borrowed.", root),
                                expr.span,
                                Some("Declare it with `mutable` to allow `&mut` borrows."),
                            );
                        }
                self.check_expr_borrow(inner);
            }
            ExprKind::Move(inner) => self.check_expr_move(inner),
            ExprKind::Clone(inner)
            | ExprKind::Try(inner)
            | ExprKind::Await(inner)
            | ExprKind::Cast { expr: inner, .. } => self.check_expr_borrow(inner),
            ExprKind::Spawn(stmts) => {
                self.check_spawn_captures(stmts, expr.span);
            }
        }
    }

    fn check_spawn_captures(&mut self, stmts: &'a [Stmt], spawn_span: Span) {
        let mut captures = Vec::new();
        let mut local_bound = HashSet::new();
        collect_free_vars_in_stmts(stmts, &mut local_bound, &mut captures);

        // Validate internal safety of statements inside spawn first on a scope snapshot
        // so outer-state errors inside spawn are reported accurately, while non-Copy, non-Channel
        // captures are moved into the spawned task.
        let prev_diverged = self.diverged;
        self.push_scope();
        self.check_body(stmts);
        self.pop_scope();
        self.diverged = prev_diverged;

        self.finalize_spawn_capture_check(captures, spawn_span);
    }

    fn finalize_spawn_capture_check(&mut self, captures: Vec<(String, Span)>, spawn_span: Span) {

        let mut seen_moved = HashSet::new();
        for (cap_name, cap_span) in captures {
            if !seen_moved.insert(cap_name.clone()) {
                continue;
            }
            let Some((_, slot)) = self.find_slot(&cap_name) else {
                continue;
            };
            let ty = slot.ty.clone();
            let state = slot.state.clone();
            let has_borrows = slot.mut_borrow.is_some() || !slot.shared_borrows.is_empty();
            let is_ref = matches!(ty, Type::Reference { .. }) || !slot.borrowed_targets.is_empty();

            if is_ref {
                self.error(
                    "E0306",
                    "Cannot capture borrowed reference in `spawn`",
                    format!(
                        "Borrowed reference `{}` cannot escape into a `spawn` task.",
                        cap_name
                    ),
                    cap_span,
                    Some("Clone the underlying value before spawning instead of capturing a borrow."),
                );
                continue;
            }

            if ty.contains_handle_deep(&self.checked.records, &self.checked.choices) {
                self.error(
                    "E0307",
                    "Cannot move a foreign handle into `spawn`",
                    format!(
                        "Opaque foreign handle `{}` cannot cross into a spawned task: the foreign library has not declared its resources thread-safe, and a handle must be released by the thread that owns it.",
                        cap_name
                    ),
                    cap_span,
                    Some("Release the handle in the owning task, or keep all use on one task."),
                );
                continue;
            }

            if matches!(ty, Type::Signal(_)) {
                self.error(
                    "E0308",
                    "Reactive signal captured in `spawn`",
                    format!(
                        "Reactive signal `{}` cannot cross into a spawned task: reactive evaluation and invalidation are serialized on the owning VM, so cross-task use has no deterministic propagation order.",
                        cap_name
                    ),
                    cap_span,
                    Some("Read or update the signal on the owning task and pass the resulting value."),
                );
                continue;
            }

            if matches!(
                ty,
                Type::Channel(_) | Type::TaskScope | Type::CancellationToken
            ) || ty.is_copy()
            {
                continue;
            }

            // Non-Copy, non-Channel values are moved into `spawn` (unless already moved inside `stmts`)
            if matches!(state, OwnState::Owned) {
                if has_borrows {
                    self.error(
                        "E0304",
                        "Cannot move borrowed value into `spawn`",
                        format!(
                            "Cannot capture `{}` in `spawn` while active borrows reference it.",
                            cap_name
                        ),
                        spawn_span,
                        Some("Wait until borrows expire or `Clone` before spawning."),
                    );
                } else if let Some(outer_vars) = self.loop_vars_stack.last() {
                    if outer_vars.contains(&cap_name) {
                        self.error(
                            "E0305",
                            "Move of outer variable into `spawn` inside loop",
                            format!(
                                "Cannot move `{}` into `spawn` inside a loop because it would be invalid on the next iteration.",
                                cap_name
                            ),
                            cap_span,
                            Some(&format!("Use `Clone {}` before `spawn` inside the loop.", cap_name)),
                        );
                    } else if let Some((_, s)) = self.find_slot_mut(&cap_name) {
                        s.state = OwnState::Moved(cap_span);
                    }
                } else if let Some((_, s)) = self.find_slot_mut(&cap_name) {
                    s.state = OwnState::Moved(cap_span);
                }
            }
        }
    }

    fn collect_lambda_borrow_captures(&self, params: &[Param], body: &Expr) -> Vec<(String, bool)> {
        let mut bound: HashSet<String> = params.iter().map(|p| p.name.clone()).collect();
        let mut found: Vec<(String, Span)> = Vec::new();
        collect_free_vars_in_expr(body, &mut bound, &mut found);
        let mut mutated_vars = HashSet::new();
        collect_mutated_vars_in_expr(body, &bound, &mut mutated_vars);

        let mut seen = HashSet::new();
        let mut captures = Vec::new();
        for (name, _) in found {
            if !seen.insert(name.clone()) {
                continue;
            }
            if let Some((_, slot)) = self.find_slot(&name)
                && (!slot.ty.is_copy() || mutated_vars.contains(&name)) {
                    captures.push((name.clone(), mutated_vars.contains(&name)));
                }
        }
        captures
    }

    fn use_or_move_var(&mut self, name: &str, is_move: bool, span: Span) {
        let Some((_, slot_ref)) = self.find_slot(name) else {
            return;
        };
        let ty = slot_ref.ty.clone();
        let state = slot_ref.state.clone();
        let partial_moved_span = slot_ref.field_states.values().find_map(|st| match st {
            OwnState::Moved(sp) | OwnState::MaybeMoved(sp) => Some(*sp),
            OwnState::Owned => None,
        });
        let has_borrows = slot_ref.mut_borrow.is_some() || !slot_ref.shared_borrows.is_empty();
        let has_mut_borrow = slot_ref.mut_borrow.is_some();

        match state {
            OwnState::Moved(moved_at) => {
                let d = Diagnostic::error(
                    "E0301",
                    "Use of moved value",
                    format!("Variable `{}` was moved and is no longer owned here.", name),
                    span,
                )
                .with_label(moved_at, format!("`{}` was moved here", name))
                .with_help(format!(
                    "Use `Borrow {}` (`&{}`) or `Clone {}` if you need to use `{}` multiple times.",
                    name, name, name, name
                ));
                self.diagnostics.push(d);
                return;
            }
            OwnState::MaybeMoved(moved_at) => {
                let d = Diagnostic::error(
                    "E0301",
                    "Use of conditionally moved value",
                    format!("Variable `{}` may have been moved in a previous branch.", name),
                    span,
                )
                .with_label(moved_at, format!("`{}` could be moved here", name))
                .with_help(format!("Borrow or clone `{}` before branching.", name));
                self.diagnostics.push(d);
                return;
            }
            OwnState::Owned => {}
        }

        if let Some(field_moved_at) = partial_moved_span {
            let d = Diagnostic::error(
                "E0301",
                "Use of partially moved value",
                format!(
                    "Cannot use `{}` as a whole because a field of `{}` was moved.",
                    name, name
                ),
                span,
            )
            .with_label(field_moved_at, format!("field of `{}` moved here", name))
            .with_help(format!(
                "Only unmoved or Copy sibling fields of `{}` may still be accessed.",
                name
            ));
            self.diagnostics.push(d);
            return;
        }

        if has_mut_borrow {
            self.error(
                "E0302",
                "Variable is mutably borrowed",
                format!("Cannot access `{}` while it is exclusively borrowed.", name),
                span,
                None,
            );
            return;
        }

        if is_move && !ty.is_copy() {
            if has_borrows {
                self.error(
                    "E0304",
                    "Cannot move borrowed value",
                    format!("Cannot move `{}` while active borrows reference it.", name),
                    span,
                    Some("Wait until borrows expire or use `Clone`."),
                );
                return;
            }
            if let Some((_, slot)) = self.find_slot_mut(name) {
                slot.state = OwnState::Moved(span);
            }
        }
    }

    fn use_or_move_field(
        &mut self,
        root: &str,
        path: &[String],
        field_ty: &Type,
        is_move: bool,
        span: Span,
    ) {
        let Some((_, slot_ref)) = self.find_slot(root) else {
            return;
        };
        let root_ty = slot_ref.ty.clone();
        let state = slot_ref.state.clone();
        let has_borrows = slot_ref.mut_borrow.is_some() || !slot_ref.shared_borrows.is_empty();
        let has_mut_borrow = slot_ref.mut_borrow.is_some();

        // Check whole-record move state
        match state {
            OwnState::Moved(moved_at) => {
                let d = Diagnostic::error(
                    "E0301",
                    "Use of moved value",
                    format!(
                        "Cannot access `{}.{}` because `{}` was already moved.",
                        root,
                        path.join("."),
                        root
                    ),
                    span,
                )
                .with_label(moved_at, format!("`{}` was moved here", root));
                self.diagnostics.push(d);
                return;
            }
            OwnState::MaybeMoved(moved_at) => {
                let d = Diagnostic::error(
                    "E0301",
                    "Use of conditionally moved value",
                    format!(
                        "Cannot access `{}.{}` because `{}` may have been moved in a previous branch.",
                        root,
                        path.join("."),
                        root
                    ),
                    span,
                )
                .with_label(moved_at, format!("`{}` could be moved here", root));
                self.diagnostics.push(d);
                return;
            }
            OwnState::Owned => {}
        }

        // Check ancestor prefixes, exact path, and descendant field moves
        let conflict = slot_ref.field_states.iter().find_map(|(fpath, fstate)| {
            let related = (fpath.len() <= path.len() && path.starts_with(fpath))
                || (fpath.len() > path.len() && fpath.starts_with(path));
            if !related {
                return None;
            }
            match fstate {
                OwnState::Moved(sp) => Some((fpath.clone(), *sp, false)),
                OwnState::MaybeMoved(sp) => Some((fpath.clone(), *sp, true)),
                OwnState::Owned => None,
            }
        });
        if let Some((fpath, moved_at, conditional)) = conflict {
            let full_access = format!("{}.{}", root, path.join("."));
            let full_moved = format!("{}.{}", root, fpath.join("."));
            let msg = if conditional {
                format!(
                    "Field `{}` may have been moved (via `{}`) in a previous branch.",
                    full_access, full_moved
                )
            } else {
                format!(
                    "Use of moved field `{}` (moved via `{}`).",
                    full_access, full_moved
                )
            };
            let d = Diagnostic::error("E0301", "Use of moved field", msg, span)
                .with_label(moved_at, format!("`{}` moved here", full_moved))
                .with_help("Clone the field before moving if you need to keep using it.");
            self.diagnostics.push(d);
            return;
        }

        if has_mut_borrow {
            self.error(
                "E0302",
                "Variable is mutably borrowed",
                format!(
                    "Cannot access `{}.{}` while `{}` is exclusively borrowed.",
                    root,
                    path.join("."),
                    root
                ),
                span,
                None,
            );
            return;
        }

        if is_move && !field_ty.is_copy() {
            if matches!(root_ty, Type::Reference { .. }) {
                self.error(
                    "E0304",
                    "Cannot move out of borrowed reference",
                    format!(
                        "Cannot move non-Copy field `{}.{}` through borrowed reference `{}`.",
                        root,
                        path.join("."),
                        root
                    ),
                    span,
                    Some("Use `Clone` to duplicate the field instead of moving out of a borrow."),
                );
                return;
            }
            if has_borrows {
                self.error(
                    "E0304",
                    "Cannot move field of borrowed value",
                    format!(
                        "Cannot move `{}.{}` while `{}` has active borrows.",
                        root,
                        path.join("."),
                        root
                    ),
                    span,
                    Some("Wait until borrows expire or use `Clone`."),
                );
                return;
            }
            if let Some((_, slot)) = self.find_slot_mut(root) {
                slot.field_states.insert(path.to_vec(), OwnState::Moved(span));
            }
        }
    }
    fn collect_expr_borrow_targets(&self, expr: &Expr) -> Vec<(String, bool)> {
        if let Some(src) = extract_borrow_source(expr) {
            return vec![src];
        }
        match &expr.kind {
            ExprKind::Ident(name) => {
                if let Some((_, slot)) = self.find_slot(name)
                    && slot.state == OwnState::Owned
                {
                    return slot.borrowed_targets.clone();
                }
                Vec::new()
            }
            ExprKind::IfExpr {
                then_expr,
                else_expr,
                ..
            } => {
                let mut out = self.collect_expr_borrow_targets(then_expr);
                for item in self.collect_expr_borrow_targets(else_expr) {
                    if !out.contains(&item) {
                        out.push(item);
                    }
                }
                out
            }
            ExprKind::Block { tail: Some(t), .. } => self.collect_expr_borrow_targets(t),
            _ => Vec::new(),
        }
    }
}

fn extract_borrow_source(expr: &Expr) -> Option<(String, bool)> {
    if let ExprKind::Borrow { expr: inner, mutable } = &expr.kind {
        if let ExprKind::Ident(name) = &inner.kind {
            return Some((name.clone(), *mutable));
        }
        if let Some((root, _)) = extract_field_path(inner) {
            return Some((root, *mutable));
        }
    }
    None
}

fn extract_field_path(expr: &Expr) -> Option<(String, Vec<String>)> {
    let mut parts = Vec::new();
    let mut cur = expr;
    while let ExprKind::FieldAccess { object, field } = &cur.kind {
        parts.push(field.clone());
        cur = object;
    }
    if parts.is_empty() {
        return None;
    }
    if let ExprKind::Ident(root) = &cur.kind {
        parts.reverse();
        Some((root.clone(), parts))
    } else {
        None
    }
}

fn pattern_binds_ident(pat: &Pattern, name: &str) -> bool {
    match pat {
        Pattern::Wildcard(_) | Pattern::Literal(_, _) => false,
        Pattern::Ident(n, _) => n == name,
        Pattern::Tuple(elems, _) => elems.iter().any(|e| pattern_binds_ident(e, name)),
        Pattern::Record { fields, .. } => fields.iter().any(|(_, fp)| pattern_binds_ident(fp, name)),
        Pattern::Variant { bindings, .. } => bindings.iter().any(|b| pattern_binds_ident(b, name)),
    }
}

fn collect_pattern_bindings(pat: &Pattern, out: &mut HashSet<String>) {
    match pat {
        Pattern::Wildcard(_) | Pattern::Literal(_, _) => {}
        Pattern::Ident(n, _) => {
            out.insert(n.clone());
        }
        Pattern::Tuple(elems, _) => {
            for e in elems {
                collect_pattern_bindings(e, out);
            }
        }
        Pattern::Record { fields, .. } => {
            for (_, fp) in fields {
                collect_pattern_bindings(fp, out);
            }
        }
        Pattern::Variant { bindings, .. } => {
            for b in bindings {
                collect_pattern_bindings(b, out);
            }
        }
    }
}

fn collect_free_vars_in_stmts(
    stmts: &[Stmt],
    bound: &mut HashSet<String>,
    out: &mut Vec<(String, Span)>,
) {
    for stmt in stmts {
        match &stmt.kind {
            StmtKind::VarDecl { name, value, .. } | StmtKind::ConstDecl { name, value, .. } => {
                collect_free_vars_in_expr(value, bound, out);
                bound.insert(name.clone());
            }
            StmtKind::LetPattern { pattern, value, .. } => {
                collect_free_vars_in_expr(value, bound, out);
                collect_pattern_bindings(pattern, bound);
            }
            StmtKind::Assign { target, value, .. } => {
                match target {
                    AssignTarget::Ident(n, sp) => {
                        if !bound.contains(n) {
                            out.push((n.clone(), *sp));
                        }
                    }
                    AssignTarget::Field { object, .. } => {
                        collect_free_vars_in_expr(object, bound, out);
                    }
                    AssignTarget::Index { object, index, .. } => {
                        collect_free_vars_in_expr(object, bound, out);
                        collect_free_vars_in_expr(index, bound, out);
                    }
                }
                collect_free_vars_in_expr(value, bound, out);
            }
            StmtKind::Yield(e)
            | StmtKind::Return(Some(e))
            | StmtKind::Assert { cond: e, .. }
            | StmtKind::Expr(e) => {
                collect_free_vars_in_expr(e, bound, out);
            }
            StmtKind::If {
                cond,
                then_branch,
                else_branch,
            } => {
                collect_free_vars_in_expr(cond, bound, out);
                let mut tb = bound.clone();
                collect_free_vars_in_stmts(then_branch, &mut tb, out);
                if let Some(eb) = else_branch {
                    let mut ebb = bound.clone();
                    collect_free_vars_in_stmts(eb, &mut ebb, out);
                }
            }
            StmtKind::While { cond, body } => {
                collect_free_vars_in_expr(cond, bound, out);
                let mut bb = bound.clone();
                collect_free_vars_in_stmts(body, &mut bb, out);
            }
            StmtKind::Repeat { count, body } => {
                collect_free_vars_in_expr(count, bound, out);
                let mut bb = bound.clone();
                collect_free_vars_in_stmts(body, &mut bb, out);
            }
            StmtKind::ForEach {
                var,
                iterable,
                body,
            } => {
                collect_free_vars_in_expr(iterable, bound, out);
                let mut bb = bound.clone();
                bb.insert(var.clone());
                collect_free_vars_in_stmts(body, &mut bb, out);
            }
            StmtKind::ForEachPattern {
                pattern,
                iterable,
                body,
            } => {
                collect_free_vars_in_expr(iterable, bound, out);
                let mut bb = bound.clone();
                collect_pattern_bindings(pattern, &mut bb);
                collect_free_vars_in_stmts(body, &mut bb, out);
            }
            StmtKind::ForRange {
                var,
                start,
                end,
                body,
                ..
            } => {
                collect_free_vars_in_expr(start, bound, out);
                collect_free_vars_in_expr(end, bound, out);
                let mut bb = bound.clone();
                bb.insert(var.clone());
                collect_free_vars_in_stmts(body, &mut bb, out);
            }
            StmtKind::TestBlock { body, .. } => {
                let mut bb = bound.clone();
                collect_free_vars_in_stmts(body, &mut bb, out);
            }
            _ => {}
        }
    }
}

fn collect_free_vars_in_expr(
    expr: &Expr,
    bound: &mut HashSet<String>,
    out: &mut Vec<(String, Span)>,
) {
    match &expr.kind {
        ExprKind::Ident(n) => {
            if !bound.contains(n) {
                out.push((n.clone(), expr.span));
            }
        }
        ExprKind::Binary { left, right, .. } => {
            collect_free_vars_in_expr(left, bound, out);
            collect_free_vars_in_expr(right, bound, out);
        }
        ExprKind::Unary { expr: e, .. }
        | ExprKind::Borrow { expr: e, .. }
        | ExprKind::Move(e)
        | ExprKind::Clone(e)
        | ExprKind::Try(e)
        | ExprKind::Await(e)
        | ExprKind::Cast { expr: e, .. } => collect_free_vars_in_expr(e, bound, out),
        ExprKind::IfExpr {
            cond,
            then_expr,
            else_expr,
        } => {
            collect_free_vars_in_expr(cond, bound, out);
            collect_free_vars_in_expr(then_expr, bound, out);
            collect_free_vars_in_expr(else_expr, bound, out);
        }
        ExprKind::Call { callee, args } => {
            collect_free_vars_in_expr(callee, bound, out);
            for a in args {
                collect_free_vars_in_expr(a, bound, out);
            }
        }
        ExprKind::MethodCall { receiver, args, .. } => {
            collect_free_vars_in_expr(receiver, bound, out);
            for a in args {
                collect_free_vars_in_expr(a, bound, out);
            }
        }
        ExprKind::FieldAccess { object, .. } => collect_free_vars_in_expr(object, bound, out),
        ExprKind::Index { object, index } => {
            collect_free_vars_in_expr(object, bound, out);
            collect_free_vars_in_expr(index, bound, out);
        }
        ExprKind::List(xs) | ExprKind::Tuple(xs) => {
            for x in xs {
                collect_free_vars_in_expr(x, bound, out);
            }
        }
        ExprKind::Map(ps) => {
            for (k, v) in ps {
                collect_free_vars_in_expr(k, bound, out);
                collect_free_vars_in_expr(v, bound, out);
            }
        }
        ExprKind::RecordLit { fields, .. } => {
            for (_, v) in fields {
                collect_free_vars_in_expr(v, bound, out);
            }
        }
        ExprKind::Range { start, end, .. } => {
            collect_free_vars_in_expr(start, bound, out);
            collect_free_vars_in_expr(end, bound, out);
        }
        ExprKind::Lambda { params, body, .. } => {
            let mut inner = bound.clone();
            for p in params {
                inner.insert(p.name.clone());
            }
            collect_free_vars_in_expr(body, &mut inner, out);
        }
        ExprKind::Match { scrutinee, arms } => {
            collect_free_vars_in_expr(scrutinee, bound, out);
            for arm in arms {
                let mut inner = bound.clone();
                collect_pattern_bindings(&arm.pattern, &mut inner);
                if let Some(g) = &arm.guard {
                    collect_free_vars_in_expr(g, &mut inner, out);
                }
                collect_free_vars_in_expr(&arm.body, &mut inner, out);
            }
        }
        ExprKind::Block { stmts, tail } => {
            let mut inner = bound.clone();
            collect_free_vars_in_stmts(stmts, &mut inner, out);
            if let Some(t) = tail {
                collect_free_vars_in_expr(t, &mut inner, out);
            }
        }
        ExprKind::Spawn(stmts) => {
            let mut inner = bound.clone();
            collect_free_vars_in_stmts(stmts, &mut inner, out);
        }
        ExprKind::Literal(_) | ExprKind::Path(_) => {}
    }
}

fn collect_mutated_vars_in_expr(
    expr: &Expr,
    bound: &HashSet<String>,
    out: &mut HashSet<String>,
) {
    match &expr.kind {
        ExprKind::Block { stmts, tail } => {
            let mut inner = bound.clone();
            for s in stmts {
                match &s.kind {
                    StmtKind::VarDecl { name, value, .. } | StmtKind::ConstDecl { name, value, .. } => {
                        collect_mutated_vars_in_expr(value, &inner, out);
                        inner.insert(name.clone());
                    }
                    StmtKind::Assign { target, value, .. } => {
                        match target {
                            AssignTarget::Ident(n, _) => {
                                if !inner.contains(n) {
                                    out.insert(n.clone());
                                }
                            }
                            AssignTarget::Field { object, .. } | AssignTarget::Index { object, .. } => {
                                if let ExprKind::Ident(n) = &object.kind {
                                    if !inner.contains(n) {
                                        out.insert(n.clone());
                                    }
                                } else if let Some((root, _)) = extract_field_path(object)
                                    && !inner.contains(&root) {
                                        out.insert(root);
                                    }
                            }
                        }
                        collect_mutated_vars_in_expr(value, &inner, out);
                    }
                    StmtKind::Yield(e) | StmtKind::Return(Some(e)) | StmtKind::Expr(e) => {
                        collect_mutated_vars_in_expr(e, &inner, out);
                    }
                    _ => {}
                }
            }
            if let Some(t) = tail {
                collect_mutated_vars_in_expr(t, &inner, out);
            }
        }
        ExprKind::MethodCall {
            receiver,
            method,
            args,
        } => {
            if matches!(method.as_str(), "push" | "pop" | "insert" | "remove") {
                if let ExprKind::Ident(n) = &receiver.kind {
                    if !bound.contains(n) {
                        out.insert(n.clone());
                    }
                } else if let Some((root, _)) = extract_field_path(receiver)
                    && !bound.contains(&root) {
                        out.insert(root);
                    }
            }
            collect_mutated_vars_in_expr(receiver, bound, out);
            for a in args {
                collect_mutated_vars_in_expr(a, bound, out);
            }
        }
        ExprKind::Borrow { expr: inner, mutable: true } => {
            if let ExprKind::Ident(n) = &inner.kind
                && !bound.contains(n) {
                    out.insert(n.clone());
                }
        }
        ExprKind::Binary { left, right, .. } => {
            collect_mutated_vars_in_expr(left, bound, out);
            collect_mutated_vars_in_expr(right, bound, out);
        }
        ExprKind::Unary { expr: e, .. }
        | ExprKind::Borrow { expr: e, .. }
        | ExprKind::Move(e)
        | ExprKind::Clone(e)
        | ExprKind::Try(e)
        | ExprKind::Await(e)
        | ExprKind::Cast { expr: e, .. } => collect_mutated_vars_in_expr(e, bound, out),
        ExprKind::IfExpr {
            cond,
            then_expr,
            else_expr,
        } => {
            collect_mutated_vars_in_expr(cond, bound, out);
            collect_mutated_vars_in_expr(then_expr, bound, out);
            collect_mutated_vars_in_expr(else_expr, bound, out);
        }
        ExprKind::Call { callee, args } => {
            collect_mutated_vars_in_expr(callee, bound, out);
            for a in args {
                collect_mutated_vars_in_expr(a, bound, out);
            }
        }
        _ => {}
    }
}

fn stmt_list_mentions_ident(stmts: &[Stmt], name: &str) -> bool {
    for stmt in stmts {
        if stmt_mentions_ident(stmt, name) {
            return true;
        }
        if matches!(&stmt.kind, StmtKind::VarDecl { name: n, .. } | StmtKind::ConstDecl { name: n, .. } if n == name)
        {
            // Shadowed for the remainder of this block
            return false;
        }
    }
    false
}

fn stmt_mentions_ident(stmt: &Stmt, name: &str) -> bool {
    match &stmt.kind {
        StmtKind::VarDecl { value, .. }
        | StmtKind::LetPattern { value, .. }
        | StmtKind::ConstDecl { value, .. }
        | StmtKind::Yield(value)
        | StmtKind::Expr(value) => expr_mentions_ident(value, name),
        StmtKind::Assign { target, value, .. } => {
            let t = match target {
                AssignTarget::Ident(n, _) => n == name,
                AssignTarget::Field { object, .. } => expr_mentions_ident(object, name),
                AssignTarget::Index { object, index, .. } => {
                    expr_mentions_ident(object, name) || expr_mentions_ident(index, name)
                }
            };
            t || expr_mentions_ident(value, name)
        }
        StmtKind::Return(Some(e)) | StmtKind::Assert { cond: e, .. } => expr_mentions_ident(e, name),
        StmtKind::If {
            cond,
            then_branch,
            else_branch,
        } => {
            expr_mentions_ident(cond, name)
                || stmt_list_mentions_ident(then_branch, name)
                || else_branch
                    .as_ref()
                    .is_some_and(|b| stmt_list_mentions_ident(b, name))
        }
        StmtKind::While { cond, body } => {
            expr_mentions_ident(cond, name) || stmt_list_mentions_ident(body, name)
        }
        StmtKind::Repeat { count, body } => {
            expr_mentions_ident(count, name) || stmt_list_mentions_ident(body, name)
        }
        StmtKind::ForEach {
            var,
            iterable,
            body,
        } => expr_mentions_ident(iterable, name) || (var != name && stmt_list_mentions_ident(body, name)),
        StmtKind::ForEachPattern {
            pattern,
            iterable,
            body,
        } => {
            expr_mentions_ident(iterable, name)
                || (!pattern_binds_ident(pattern, name) && stmt_list_mentions_ident(body, name))
        }
        StmtKind::ForRange {
            var,
            start,
            end,
            body,
            ..
        } => {
            expr_mentions_ident(start, name)
                || expr_mentions_ident(end, name)
                || (var != name && stmt_list_mentions_ident(body, name))
        }
        StmtKind::TestBlock { body, .. } => stmt_list_mentions_ident(body, name),
        _ => false,
    }
}

fn expr_mentions_ident(expr: &Expr, name: &str) -> bool {
    match &expr.kind {
        ExprKind::Ident(n) => n == name,
        ExprKind::Binary { left, right, .. } => {
            expr_mentions_ident(left, name) || expr_mentions_ident(right, name)
        }
        ExprKind::Unary { expr: e, .. }
        | ExprKind::Borrow { expr: e, .. }
        | ExprKind::Move(e)
        | ExprKind::Clone(e)
        | ExprKind::Try(e)
        | ExprKind::Await(e)
        | ExprKind::Cast { expr: e, .. } => expr_mentions_ident(e, name),
        ExprKind::IfExpr {
            cond,
            then_expr,
            else_expr,
        } => {
            expr_mentions_ident(cond, name)
                || expr_mentions_ident(then_expr, name)
                || expr_mentions_ident(else_expr, name)
        }
        ExprKind::Call { callee, args } => {
            expr_mentions_ident(callee, name) || args.iter().any(|a| expr_mentions_ident(a, name))
        }
        ExprKind::MethodCall { receiver, args, .. } => {
            expr_mentions_ident(receiver, name) || args.iter().any(|a| expr_mentions_ident(a, name))
        }
        ExprKind::FieldAccess { object, .. } => expr_mentions_ident(object, name),
        ExprKind::Index { object, index } => {
            expr_mentions_ident(object, name) || expr_mentions_ident(index, name)
        }
        ExprKind::List(xs) | ExprKind::Tuple(xs) => xs.iter().any(|x| expr_mentions_ident(x, name)),
        ExprKind::Map(ps) => ps
            .iter()
            .any(|(k, v)| expr_mentions_ident(k, name) || expr_mentions_ident(v, name)),
        ExprKind::RecordLit { fields, .. } => fields.iter().any(|(_, v)| expr_mentions_ident(v, name)),
        ExprKind::Range { start, end, .. } => {
            expr_mentions_ident(start, name) || expr_mentions_ident(end, name)
        }
        ExprKind::Lambda { params, body, .. } => {
            !params.iter().any(|p| p.name == name) && expr_mentions_ident(body, name)
        }
        ExprKind::Match { scrutinee, arms } => {
            expr_mentions_ident(scrutinee, name)
                || arms.iter().any(|arm| {
                    !pattern_binds_ident(&arm.pattern, name)
                        && (arm.guard.as_ref().is_some_and(|g| expr_mentions_ident(g, name))
                            || expr_mentions_ident(&arm.body, name))
                })
        }
        ExprKind::Block { stmts, tail } => {
            let mut shadowed = false;
            for stmt in stmts {
                if stmt_mentions_ident(stmt, name) {
                    return true;
                }
                if matches!(&stmt.kind, StmtKind::VarDecl { name: n, .. } | StmtKind::ConstDecl { name: n, .. } if n == name)
                {
                    shadowed = true;
                    break;
                }
            }
            !shadowed && tail.as_ref().is_some_and(|t| expr_mentions_ident(t, name))
        }
        ExprKind::Spawn(stmts) => stmt_list_mentions_ident(stmts, name),
        ExprKind::Literal(_) | ExprKind::Path(_) => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use syla_diagnostics::SourceMap;
    use syla_lexer::tokenize;
    use syla_parser::parse;
    use syla_sema::analyze;

    fn run_safety(src: &str) -> SafetyReport {
        let mut sm = SourceMap::new();
        let fid = sm.add_file("safety.syla", src);
        let (toks, _) = tokenize(fid, src);
        let parsed = parse(&toks);
        assert!(parsed.diagnostics.is_empty(), "{:?}", parsed.diagnostics);
        let checked = analyze(&parsed.program);
        assert!(checked.diagnostics.is_empty(), "{:?}", checked.diagnostics);
        verify(&checked)
    }

    #[test]
    fn detects_use_after_move() {
        let report = run_safety("a = [1, 2, 3].\nb = a.\nYield a.");
        assert!(!report.diagnostics.is_empty());
        assert_eq!(report.diagnostics[0].code, "E0301");
    }

    #[test]
    fn allows_borrow_reuse_and_yield() {
        let report = run_safety("name = \"SYLA\".\nYield name.\nYield name.");
        assert!(report.diagnostics.is_empty(), "{:?}", report.diagnostics);
    }

    #[test]
    fn detects_conflicting_mutable_borrow() {
        let report = run_safety("mutable items = [1, 2].\nr = Borrow items.\nitems.push(3).\nYield r.");
        assert!(!report.diagnostics.is_empty());
        assert_eq!(report.diagnostics[0].code, "E0302");
    }

    #[test]
    fn nll_allows_branch_mutation_when_borrow_dead_and_rejects_when_live() {
        // Borrow used in `then` branch, unused in `else` branch and unused after `If` -> OK!
        let ok = run_safety(
            "Let flag be true.\n\
             mutable items = [1, 2].\n\
             r = Borrow items.\n\
             If flag then:\n\
                 Yield r.\n\
             Else:\n\
                 items.push(3).\n\
             End.\n\
             items.push(4).",
        );
        assert!(ok.diagnostics.is_empty(), "{:?}", ok.diagnostics);

        // Borrow used AFTER `If`, mutated inside `else` -> E0302!
        let bad = run_safety(
            "Let flag be true.\n\
             mutable items = [1, 2].\n\
             r = Borrow items.\n\
             If flag then:\n\
                 Yield 1.\n\
             Else:\n\
                 items.push(3).\n\
             End.\n\
             Yield r.",
        );
        assert!(!bad.diagnostics.is_empty());
        assert_eq!(bad.diagnostics[0].code, "E0302");

        // NLL across match arms: `r` used in arm 1, unused after match -> OK to mutate after match!
        let match_ok = run_safety(
            "mutable items = [1, 2].\n\
             r = Borrow items.\n\
             Match 1:\n\
                 case 1 => Yield r\n\
                 case _ => Yield [0]\n\
             End.\n\
             items.push(3).",
        );
        assert!(match_ok.diagnostics.is_empty(), "{:?}", match_ok.diagnostics);

        // NLL inside match: `r` used in match, mutation BEFORE match -> E0302!
        let match_bad = run_safety(
            "mutable items = [1, 2].\n\
             r = Borrow items.\n\
             items.push(3).\n\
             Match 1:\n\
                 case 1 => Yield r\n\
                 case _ => Yield [0]\n\
             End.",
        );
        assert!(!match_bad.diagnostics.is_empty());
        assert_eq!(match_bad.diagnostics[0].code, "E0302");
    }

    #[test]
    fn enforces_partial_record_field_moves_while_allowing_copy_siblings() {
        let header = "Define record User with name: String, age: Integer End.\n";

        // Moving `u.name` allows reading/copying sibling `u.age`
        let ok = run_safety(&format!(
            "{}u = User {{ name: \"Ada\", age: 30 }}.\n\
             n = u.name.\n\
             a = u.age.\n\
             Yield n.\n\
             Yield a.",
            header
        ));
        assert!(ok.diagnostics.is_empty(), "{:?}", ok.diagnostics);

        // Reusing moved field `u.name` -> E0301
        let bad_field = run_safety(&format!(
            "{}u = User {{ name: \"Ada\", age: 30 }}.\n\
             n1 = u.name.\n\
             n2 = u.name.",
            header
        ));
        assert_eq!(bad_field.diagnostics[0].code, "E0301");

        // Using whole record `u` after partial field move -> E0301
        let bad_whole = run_safety(&format!(
            "{}u = User {{ name: \"Ada\", age: 30 }}.\n\
             n1 = u.name.\n\
             Yield u.",
            header
        ));
        assert_eq!(bad_whole.diagnostics[0].code, "E0301");
    }

    #[test]
    fn enforces_closure_and_spawn_capture_ownership() {
        // Closure moving outer non-Copy variable invalidates subsequent use
        let bad_closure_move = run_safety(
            "items = [1, 2, 3].\n\
             f = || items.\n\
             Yield items.",
        );
        assert_eq!(bad_closure_move.diagnostics[0].code, "E0301");

        // Closure borrowing outer mutable variable blocks mutation while closure is still live
        let bad_closure_borrow = run_safety(
            "mutable items = [1, 2].\n\
             f = || len(items).\n\
             items.push(3).\n\
             Yield f().",
        );
        assert_eq!(bad_closure_borrow.diagnostics[0].code, "E0302");

        // NLL allows mutation after closure's last use
        let ok_closure_nll = run_safety(
            "mutable items = [1, 2].\n\
             f = || len(items).\n\
             Yield f().\n\
             items.push(3).",
        );
        assert!(ok_closure_nll.diagnostics.is_empty(), "{:?}", ok_closure_nll.diagnostics);

        // Spawn moving non-Copy outer variable invalidates subsequent use
        let bad_spawn_move = run_safety(
            "items = [1, 2, 3].\n\
             t = spawn { return len(items). }.\n\
             Yield items.",
        );
        assert_eq!(bad_spawn_move.diagnostics[0].code, "E0301");

        // Spawn cannot capture local reference
        let bad_spawn_ref = run_safety(
            "items = [1, 2, 3].\n\
             r = Borrow items.\n\
             t = spawn { Yield r. return 0. }.",
        );
        assert_eq!(bad_spawn_ref.diagnostics[0].code, "E0306");
    }

    #[test]
    fn catches_indirect_reference_escape_and_alias_borrows() {
        // Returning an indirect reference alias to a local variable -> E0306
        let bad_ret_alias = run_safety(
            "fn bad() -> &Integer {\n\
                 let x = 42.\n\
                 let r = &x.\n\
                 let r2 = r.\n\
                 return r2.\n\
             }",
        );
        assert_eq!(bad_ret_alias.diagnostics[0].code, "E0306");

        // Returning an alias to a borrowed parameter stays allowed
        let ok_ret_param = run_safety(
            "fn id(&p: Integer) -> &Integer {\n\
                 let alias = p.\n\
                 return alias.\n\
             }",
        );
        assert!(ok_ret_param.diagnostics.is_empty(), "{:?}", ok_ret_param.diagnostics);

        // Moving target while indirect reference alias is live -> E0304
        let bad_alias_move = run_safety(
            "fn consume(xs: List<Integer>) -> Integer { return len(xs). }\n\
             items = [1, 2, 3].\n\
             r = &items.\n\
             r2 = r.\n\
             _n = consume(items).\n\
             Yield r2.",
        );
        assert_eq!(bad_alias_move.diagnostics[0].code, "E0304");

        // User &mut self method rejects immutable receiver -> E0303
        let bad_mut_method = run_safety(
            "Define record Counter with val: Integer End.\n\
             impl Counter { fn bump(&mut self) { Set self.val to self.val + 1. } }\n\
             c = Counter { val: 0 }.\n\
             c.bump().",
        );
        assert_eq!(bad_mut_method.diagnostics[0].code, "E0303");

        // ForEach typed non-Copy elements reject double move in loop body -> E0301
        let bad_foreach_move = run_safety(
            "fn eat(s: String) -> Integer { return len(s). }\n\
             words = [\"a\", \"b\"].\n\
             For each w in words do:\n\
                 _a = eat(w).\n\
                 _b = eat(w).\n\
             End.",
        );
        assert_eq!(bad_foreach_move.diagnostics[0].code, "E0301");

        // Async block rejects escaping borrowed reference -> E0306, allows cooperative Signal capture
        let bad_async_ref = run_safety(
            "x = 10.\n\
             r = &x.\n\
             _f = async { r }.",
        );
        assert_eq!(bad_async_ref.diagnostics[0].code, "E0306");

        let ok_async_signal = run_safety(
            "s = reactive::cell(\"ok\").\n\
             _f = async { reactive::get(s) }.",
        );
        assert!(ok_async_signal.diagnostics.is_empty(), "diags: {:?}", ok_async_signal.diagnostics);
    }
}
