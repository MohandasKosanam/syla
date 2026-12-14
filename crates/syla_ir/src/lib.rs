//! Common Intermediate Representation (IR) unifying all SYLA syntax styles.

use std::collections::{HashMap, HashSet};
use std::fmt;
use syla_ast::*;
use syla_sema::CheckedProgram;
use syla_types::{Capability, Type};

pub type Reg = usize;
pub type BlockId = usize;

pub mod verify;

#[derive(Debug, Clone, PartialEq)]
pub enum IrConst {
    Int(i64),
    Float(f64),
    Bool(bool),
    Char(char),
    String(String),
    Nothing,
}

impl fmt::Display for IrConst {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            IrConst::Int(v) => write!(f, "{}", v),
            IrConst::Float(v) => write!(f, "{:?}", v),
            IrConst::Bool(v) => write!(f, "{}", v),
            IrConst::Char(v) => write!(f, "{:?}", v),
            IrConst::String(s) => write!(f, "{:?}", s),
            IrConst::Nothing => f.write_str("nothing"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CastKind {
    Int,
    Float,
    Bool,
    String,
    Char,
}

#[derive(Debug, Clone, PartialEq)]
pub enum CallTarget {
    Named(String),
    Dynamic(Reg),
}

#[derive(Debug, Clone, PartialEq)]
pub enum IrInstr {
    LoadConst { dst: Reg, value: IrConst },
    Copy { dst: Reg, src: Reg },
    Move { dst: Reg, src: Reg },
    Borrow { dst: Reg, src: Reg, mutable: bool },
    Clone { dst: Reg, src: Reg },
    BinOp { dst: Reg, op: BinaryOp, left: Reg, right: Reg },
    UnaryOp { dst: Reg, op: UnaryOp, src: Reg },
    Cast { dst: Reg, src: Reg, target: CastKind },
    MakeList { dst: Reg, items: Vec<Reg> },
    MakeMap { dst: Reg, pairs: Vec<(Reg, Reg)> },
    MakeTuple { dst: Reg, items: Vec<Reg> },
    MakeRecord { dst: Reg, name: String, fields: Vec<(String, Reg)> },
    MakeVariant { dst: Reg, choice: String, variant: String, payload: Vec<Reg> },
    MakeClosure { dst: Reg, fn_name: String, captures: Vec<Reg> },
    GetField { dst: Reg, obj: Reg, field: String },
    SetField { obj: Reg, field: String, value: Reg },
    GetIndex { dst: Reg, obj: Reg, index: Reg },
    SetIndex { obj: Reg, index: Reg, value: Reg },
    IsVariant { dst: Reg, src: Reg, variant: String },
    UnwrapVariantField { dst: Reg, src: Reg, index: usize },
    UnwrapOrReturn { dst: Reg, src: Reg },
    Call { dst: Reg, callee: CallTarget, args: Vec<Reg> },
    CallMethod { dst: Reg, receiver: Reg, method: String, args: Vec<Reg> },
    Spawn { dst: Reg, fn_name: String, captures: Vec<Reg> },
    Await { dst: Reg, task: Reg },
    Yield { src: Reg },
    Assert { cond: Reg, message: Option<String> },
    Drop { reg: Reg },
    Nop,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Terminator {
    Jump(BlockId),
    Branch { cond: Reg, then_bb: BlockId, else_bb: BlockId },
    Return(Option<Reg>),
}

#[derive(Debug, Clone)]
pub struct BasicBlock {
    pub id: BlockId,
    pub instrs: Vec<IrInstr>,
    pub terminator: Terminator,
}

#[derive(Debug, Clone)]
pub struct IrFunction {
    pub name: String,
    pub params: Vec<String>,
    pub num_captures: usize,
    pub num_regs: usize,
    pub blocks: Vec<BasicBlock>,
}

#[derive(Debug, Clone)]
pub struct IrTest {
    pub name: String,
    pub fn_name: String,
}

#[derive(Debug, Clone)]
pub struct IrExternFn {
    pub name: String,
    pub abi: String,
    pub library: Option<String>,
    pub params: Vec<String>,
    /// Parallel to `params`: true when the corresponding parameter is a mutable
    /// caller-owned `Bytes` output buffer (`mutably borrow x: Bytes`). Such a
    /// parameter expands to a mutable pointer plus a capacity and is updated in
    /// place by the native backend; the VM refuses the call explicitly.
    pub mut_params: Vec<bool>,
    pub ret: String,
}

/// A top-level function that a host may call directly, recorded with the
/// explicit scalar ABI it was lowered from.
///
/// Only functions whose parameters and return value are ABI-safe scalars appear
/// here; the WebAssembly backend emits a marshalling wrapper for each one and no
/// wrapper at all for anything else, so a host is never offered an export whose
/// value representation it cannot interpret.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IrExportFn {
    pub name: String,
    pub params: Vec<String>,
    pub ret: String,
}

#[derive(Debug, Clone)]
pub struct IrModule {
    pub functions: Vec<IrFunction>,
    pub main_fn: usize,
    pub capabilities: HashSet<Capability>,
    pub extern_fns: Vec<String>,
    pub extern_sigs: Vec<IrExternFn>,
    pub tests: Vec<IrTest>,
    pub exports: Vec<IrExportFn>,
}

impl IrModule {
    pub fn get_fn(&self, name: &str) -> Option<&IrFunction> {
        self.functions.iter().find(|f| f.name == name)
    }

    pub fn pretty_print(&self) -> String {
        let mut out = String::new();
        let mut caps: Vec<&str> = self.capabilities.iter().map(|c| c.canonical_name()).collect();
        caps.sort();
        out.push_str(&format!("; capabilities: [{}]\n", caps.join(", ")));
        for func in &self.functions {
            out.push_str(&format!(
                "fn {}({}) [regs={}]:\n",
                func.name,
                func.params.join(", "),
                func.num_regs
            ));
            for bb in &func.blocks {
                out.push_str(&format!("  bb{}:\n", bb.id));
                for instr in &bb.instrs {
                    out.push_str(&format!("    {:?}\n", instr));
                }
                out.push_str(&format!("    {:?}\n", bb.terminator));
            }
        }
        out
    }
}

/// Lowers a semantically checked SYLA program into the normalized common IR.
pub fn lower(checked: &CheckedProgram) -> IrModule {
    let mut const_exprs: HashMap<String, Expr> = HashMap::new();
    for stmt in &checked.program.statements {
        if let StmtKind::ConstDecl { name, value, .. } = &stmt.kind {
            let canon = checked
                .decl_canonical_names
                .get(&(stmt.span.file_id.0, stmt.span.start, stmt.span.end))
                .cloned()
                .unwrap_or_else(|| name.clone());
            const_exprs.insert(canon, value.clone());
        }
    }

    let mut builder = ModuleBuilder {
        checked,
        functions: Vec::new(),
        tests: Vec::new(),
        const_exprs,
        lambda_counter: 0,
    };

    // Collect trait default method implementations keyed by trait name
    let mut trait_defaults: HashMap<String, Vec<FnDecl>> = HashMap::new();
    for stmt in &checked.program.statements {
        if let StmtKind::TraitDecl { name, methods, .. } = &stmt.kind {
            let defaults: Vec<FnDecl> = methods
                .iter()
                .filter_map(|m| {
                    m.default_body.as_ref().map(|body| FnDecl {
                        name: m.name.clone(),
                        is_async: false,
                        type_params: m.type_params.clone(),
                        generic_bounds: m.generic_bounds.clone(),
                        params: m.params.clone(),
                        return_type: m.return_type.clone(),
                        body: body.clone(),
                        span: m.span,
                    })
                })
                .collect();
            trait_defaults.insert(name.clone(), defaults);
        }
    }

    // Lower user-defined functions
    for stmt in &checked.program.statements {
        match &stmt.kind {
            StmtKind::FnDecl(f) => {
                let canon = checked
                    .decl_canonical_names
                    .get(&(stmt.span.file_id.0, stmt.span.start, stmt.span.end))
                    .map(String::as_str)
                    .unwrap_or(&f.name);
                if f.is_async {
                    let ir_fn = builder.lower_async_function(canon, &f.params, &[], &f.body);
                    builder.functions.push(ir_fn);
                } else {
                    let ir_fn = builder.lower_function(canon, &f.params, &[], &f.body);
                    builder.functions.push(ir_fn);
                }
            }
            StmtKind::ImplBlock {
                trait_name,
                target,
                target_args,
                methods,
                ..
            } => {
                let canon_target = checked
                    .resolved_symbols
                    .get(&(stmt.span.file_id.0, stmt.span.start, stmt.span.end))
                    .map(String::as_str)
                    .unwrap_or(target.as_str());
                // Method functions are mangled `{Type}::{method}` where the
                // type name is the runtime record/choice name (type arguments
                // are a static instantiation detail of the impl header).
                let concrete_target = canon_target.to_string();
                let _ = &target_args;
                let mut seen_methods = HashSet::new();
                for m in methods {
                    seen_methods.insert(m.name.clone());
                    let mangled = format!("{}::{}", concrete_target, m.name);
                    let ir_fn = if m.is_async {
                        builder.lower_async_function(&mangled, &m.params, &[], &m.body)
                    } else {
                        builder.lower_function(&mangled, &m.params, &[], &m.body)
                    };
                    builder.functions.push(ir_fn);
                }
                if let Some(tr) = trait_name
                    && let Some(defaults) = trait_defaults.get(tr)
                {
                    for dm in defaults {
                        if !seen_methods.contains(&dm.name) {
                            let mangled = format!("{}::{}", concrete_target, dm.name);
                            let ir_fn = if dm.is_async {
                                builder.lower_async_function(&mangled, &dm.params, &[], &dm.body)
                            } else {
                                builder.lower_function(&mangled, &dm.params, &[], &dm.body)
                            };
                            builder.functions.push(ir_fn);
                        }
                    }
                }
            }
            StmtKind::TestBlock { name, body } => {
                let fn_name = format!("__test_{}", builder.tests.len());
                let ir_fn = builder.lower_function(&fn_name, &[], &[], body);
                builder.functions.push(ir_fn);
                builder.tests.push(IrTest {
                    name: name.clone(),
                    fn_name,
                });
            }
            _ => {}
        }
    }

    // Lower top-level executable statements into `__main`
    let top_stmts: Vec<Stmt> = checked
        .program
        .statements
        .iter()
        .filter(|s| {
            !matches!(
                s.kind,
                StmtKind::FnDecl(_)
                    | StmtKind::TraitDecl { .. }
                    | StmtKind::ImplBlock { .. }
                    | StmtKind::TestBlock { .. }
                    | StmtKind::RecordDecl { .. }
                    | StmtKind::ChoiceDecl { .. }
                    | StmtKind::EditionDecl(_)
                    | StmtKind::ModuleDecl(_)
                    | StmtKind::UseModule { .. }
                    | StmtKind::RequireCapability { .. }
                    | StmtKind::UseExtension { .. }
                    | StmtKind::GrammarRule { .. }
                    | StmtKind::ExternFn { .. }
            )
        })
        .cloned()
        .collect();

    let main_fn_ir = builder.lower_function("__main", &[], &[], &top_stmts);
    let main_fn = builder.functions.len();
    builder.functions.push(main_fn_ir);

    let mut extern_sigs = Vec::new();
    let mut extern_names: Vec<String> = checked.extern_functions.keys().cloned().collect();
    extern_names.sort();
    for name in &extern_names {
        if let Some(sig) = checked.extern_functions.get(name) {
            let (abi, library) = checked
                .extern_libraries
                .get(name)
                .cloned()
                .unwrap_or_else(|| ("C".to_string(), None));
            let ffi_ty = |ty: &syla_types::Type| -> String {
                if let Some(name) = ty.ffi_scalar_name() {
                    name.to_string()
                } else if matches!(ty, syla_types::Type::Unit) {
                    "Unit".to_string()
                } else {
                    ty.to_string()
                }
            };
            extern_sigs.push(IrExternFn {
                name: name.clone(),
                abi,
                library,
                params: sig.params.iter().map(|(_, _, ty)| ffi_ty(ty)).collect(),
                mut_params: sig
                    .params
                    .iter()
                    .map(|(_, own, ty)| {
                        matches!(own, syla_ast::OwnershipMode::BorrowMut)
                            && matches!(ty, syla_types::Type::Bytes)
                    })
                    .collect(),
                ret: ffi_ty(&sig.ret),
            });
        }
    }

    // Host-callable exports: top-level functions with an entirely scalar ABI.
    let mut exports = Vec::new();
    for (idx, func) in builder.functions.iter().enumerate() {
        if idx == main_fn
            || func.name.contains("::")
            || func.name.starts_with("__")
            || func.num_captures > 0
        {
            continue;
        }
        let Some(sig) = checked.functions.get(&func.name) else {
            continue;
        };
        let scalar_name = |ty: &syla_types::Type| -> Option<&'static str> {
            match ty {
                syla_types::Type::Integer => Some("Integer"),
                syla_types::Type::Float => Some("Float"),
                syla_types::Type::Boolean => Some("Boolean"),
                _ => None,
            }
        };
        let mut params = Vec::with_capacity(sig.params.len());
        let mut ok = true;
        for (_, _, ty) in &sig.params {
            match scalar_name(ty) {
                Some(name) => params.push(name.to_string()),
                None => {
                    ok = false;
                    break;
                }
            }
        }
        if !ok {
            continue;
        }
        let ret = match &sig.ret {
            syla_types::Type::Unit => "Unit".to_string(),
            other => match scalar_name(other) {
                Some(name) => name.to_string(),
                None => continue,
            },
        };
        exports.push(IrExportFn {
            name: func.name.clone(),
            params,
            ret,
        });
    }

    IrModule {
        functions: builder.functions,
        main_fn,
        capabilities: checked.declared_capabilities.clone(),
        extern_fns: extern_names,
        extern_sigs,
        tests: builder.tests,
        exports,
    }
}

struct ModuleBuilder<'a> {
    checked: &'a CheckedProgram,
    functions: Vec<IrFunction>,
    tests: Vec<IrTest>,
    const_exprs: HashMap<String, Expr>,
    lambda_counter: usize,
}

impl<'a> ModuleBuilder<'a> {
    fn next_lambda_name(&mut self, prefix: &str) -> String {
        let id = self.lambda_counter;
        self.lambda_counter += 1;
        format!("__{}_{}", prefix, id)
    }

    fn lower_function(
        &mut self,
        name: &str,
        params: &[Param],
        captures: &[String],
        body: &[Stmt],
    ) -> IrFunction {
        self.lower_function_with_mode(name, params, captures, body, false)
    }

    fn lower_function_with_mode(
        &mut self,
        name: &str,
        params: &[Param],
        captures: &[String],
        body: &[Stmt],
        is_async: bool,
    ) -> IrFunction {
        let mut fb = FnBuilder {
            mod_builder: self,
            next_reg: 0,
            blocks: vec![BasicBlock {
                id: 0,
                instrs: Vec::new(),
                terminator: Terminator::Return(None),
            }],
            cur_bb: 0,
            scopes: vec![HashMap::new()],
            owned_regs_stack: vec![Vec::new()],
            loop_stack: Vec::new(),
            is_async,
        };

        let mut all_param_names = Vec::new();
        for cap in captures {
            let r = fb.alloc_reg();
            fb.bind_var(cap.clone(), r, false);
            all_param_names.push(cap.clone());
        }
        for p in params {
            let r = fb.alloc_reg();
            fb.bind_var(p.name.clone(), r, false);
            all_param_names.push(p.name.clone());
        }

        // Pre-bind builtins / top-level constants used as values
        fb.bind_builtin_consts();

        for stmt in body {
            fb.lower_stmt(stmt);
        }

        // Ensure deterministic drop of top-level owned regs on natural fallthrough return
        fb.emit_scope_drops();
        if is_async {
            let need_unit_ready: Vec<BlockId> = fb
                .blocks
                .iter()
                .filter_map(|bb| {
                    if matches!(bb.terminator, Terminator::Return(None)) {
                        Some(bb.id)
                    } else {
                        None
                    }
                })
                .collect();
            for bb_id in need_unit_ready {
                let unit_r = fb.alloc_reg();
                let ready_r = fb.alloc_reg();
                fb.blocks[bb_id].instrs.push(IrInstr::LoadConst {
                    dst: unit_r,
                    value: IrConst::Nothing,
                });
                fb.blocks[bb_id].instrs.push(IrInstr::MakeVariant {
                    dst: ready_r,
                    choice: "Poll".into(),
                    variant: "Ready".into(),
                    payload: vec![unit_r],
                });
                fb.blocks[bb_id].terminator = Terminator::Return(Some(ready_r));
            }
        }

        IrFunction {
            name: name.to_string(),
            params: all_param_names,
            num_captures: captures.len(),
            num_regs: fb.next_reg,
            blocks: fb.blocks,
        }
    }

    fn lower_async_function(
        &mut self,
        name: &str,
        params: &[Param],
        captures: &[String],
        body: &[Stmt],
    ) -> IrFunction {
        let mut normalized = body.to_vec();
        if !matches!(normalized.last().map(|s| &s.kind), Some(StmtKind::Return(_)))
            && let Some(Stmt {
                kind: StmtKind::Expr(last_expr),
                span,
                ..
            }) = normalized.last().cloned()
        {
            normalized.pop();
            normalized.push(Stmt::new(StmtKind::Return(Some(last_expr)), span));
        }
        let raw_fn = self.lower_function_with_mode(name, params, captures, &normalized, true);
        let poll_name = self.next_lambda_name("async_poll");
        let poll_fn = transform_raw_async_to_poll_fn(&poll_name, raw_fn.blocks, raw_fn.num_regs);
        self.functions.push(poll_fn);

        // Wrapper function constructs frame and calls `__async_make_future(poll_closure, args, raw_num_regs)`.
        let mut all_param_names = Vec::new();
        for c in captures {
            all_param_names.push(c.clone());
        }
        for p in params {
            all_param_names.push(p.name.clone());
        }
        let p_count = all_param_names.len();
        let arg_regs: Vec<Reg> = (0..p_count).collect();
        let args_list_reg = p_count;
        let cls_reg = p_count + 1;
        let nregs_reg = p_count + 2;
        let fut_reg = p_count + 3;
        let wrapper_bb = BasicBlock {
            id: 0,
            instrs: vec![
                IrInstr::MakeList {
                    dst: args_list_reg,
                    items: arg_regs,
                },
                IrInstr::MakeClosure {
                    dst: cls_reg,
                    fn_name: poll_name,
                    captures: Vec::new(),
                },
                IrInstr::LoadConst {
                    dst: nregs_reg,
                    value: IrConst::Int(raw_fn.num_regs as i64),
                },
                IrInstr::Call {
                    dst: fut_reg,
                    callee: CallTarget::Named("__async_make_future".into()),
                    args: vec![cls_reg, args_list_reg, nregs_reg],
                },
            ],
            terminator: Terminator::Return(Some(fut_reg)),
        };
        IrFunction {
            name: name.to_string(),
            params: all_param_names,
            num_captures: captures.len(),
            num_regs: p_count + 4,
            blocks: vec![wrapper_bb],
        }
    }
}

struct FnBuilder<'a, 'b> {
    mod_builder: &'b mut ModuleBuilder<'a>,
    next_reg: usize,
    blocks: Vec<BasicBlock>,
    cur_bb: BlockId,
    scopes: Vec<HashMap<String, Reg>>,
    owned_regs_stack: Vec<Vec<(Reg, bool)>>, // (reg, is_copy)
    loop_stack: Vec<LoopCtx>,
    is_async: bool,
}

struct LoopCtx {
    break_bb: BlockId,
    continue_bb: BlockId,
}

impl<'a, 'b> FnBuilder<'a, 'b> {
    fn alloc_reg(&mut self) -> Reg {
        let r = self.next_reg;
        self.next_reg += 1;
        r
    }

    fn new_block(&mut self) -> BlockId {
        let id = self.blocks.len();
        self.blocks.push(BasicBlock {
            id,
            instrs: Vec::new(),
            terminator: Terminator::Return(None),
        });
        id
    }

    fn emit(&mut self, instr: IrInstr) {
        self.blocks[self.cur_bb].instrs.push(instr);
    }

    fn terminate(&mut self, term: Terminator) {
        self.blocks[self.cur_bb].terminator = term;
    }

    fn push_scope(&mut self) {
        self.scopes.push(HashMap::new());
        self.owned_regs_stack.push(Vec::new());
    }

    fn pop_scope(&mut self) {
        self.emit_scope_drops();
        self.scopes.pop();
        self.owned_regs_stack.pop();
    }

    fn emit_scope_drops(&mut self) {
        if let Some(regs) = self.owned_regs_stack.last().cloned() {
            for (r, is_copy) in regs.into_iter().rev() {
                if !is_copy {
                    self.emit(IrInstr::Drop { reg: r });
                }
            }
        }
    }

    /// Drop every live owned binding of every open scope before a `return`.
    /// A natural fallthrough runs `emit_scope_drops` at the end of the body;
    /// an explicit `return` leaves its scopes early, so it must release the
    /// same locals here or the C99 refcount never reaches zero. `keep` is the
    /// register that carries the returned value: its ownership transfers to
    /// the caller, so it is not released.
    fn emit_return_drops(&mut self, keep: Option<Reg>) {
        let mut drops: Vec<Reg> = Vec::new();
        for regs in self.owned_regs_stack.iter().rev() {
            for (r, is_copy) in regs.iter().rev() {
                if !*is_copy && !drops.contains(r) {
                    drops.push(*r);
                }
            }
        }
        for r in drops {
            if Some(r) != keep {
                self.emit(IrInstr::Drop { reg: r });
            }
        }
    }

    fn bind_var(&mut self, name: String, reg: Reg, track_drop: bool) {
        if let Some(top) = self.scopes.last_mut() {
            top.insert(name, reg);
        }
        if track_drop
            && let Some(drops) = self.owned_regs_stack.last_mut() {
                drops.push((reg, false));
            }
    }

    fn lookup_var(&self, name: &str) -> Option<Reg> {
        for scope in self.scopes.iter().rev() {
            if let Some(&r) = scope.get(name) {
                return Some(r);
            }
        }
        None
    }

    fn bind_builtin_consts(&mut self) {
        let pi = self.alloc_reg();
        self.emit(IrInstr::LoadConst {
            dst: pi,
            value: IrConst::Float(std::f64::consts::PI),
        });
        self.bind_var("math::PI".into(), pi, false);

        let e = self.alloc_reg();
        self.emit(IrInstr::LoadConst {
            dst: e,
            value: IrConst::Float(std::f64::consts::E),
        });
        self.bind_var("math::E".into(), e, false);

        let none1 = self.alloc_reg();
        self.emit(IrInstr::MakeVariant {
            dst: none1,
            choice: "Option".into(),
            variant: "None".into(),
            payload: vec![],
        });
        self.bind_var("None".into(), none1, false);
        self.bind_var("Option::None".into(), none1, false);
    }

    fn expr_is_copy(&self, expr: &Expr) -> bool {
        self.mod_builder
            .checked
            .expr_types
            .get(&(expr.span.start, expr.span.end))
            .is_some_and(|t| t.is_copy())
    }

    fn lower_stmt(&mut self, stmt: &Stmt) {
        match &stmt.kind {
            StmtKind::ConstDecl { name, value, .. }
            | StmtKind::VarDecl { name, value, .. } => {
                // Conventional reassignment to existing mutable variable
                let bind_name = if self.scopes.len() == 1 {
                    self.mod_builder
                        .checked
                        .decl_canonical_names
                        .get(&(stmt.span.file_id.0, stmt.span.start, stmt.span.end))
                        .cloned()
                        .unwrap_or_else(|| name.clone())
                } else {
                    name.clone()
                };
                if self
                    .mod_builder
                    .checked
                    .reassignments
                    .contains(&(stmt.span.start, stmt.span.end))
                {
                    let val_reg = self.lower_expr(value);
                    let ref_key = self
                        .mod_builder
                        .checked
                        .resolved_symbols
                        .get(&(stmt.span.file_id.0, stmt.span.start, stmt.span.end))
                        .cloned()
                        .unwrap_or_else(|| name.clone());
                    if let Some(existing_reg) = self.lookup_var(&ref_key).or_else(|| self.lookup_var(name)) {
                        self.emit(IrInstr::Copy {
                            dst: existing_reg,
                            src: val_reg,
                        });
                    }
                    return;
                }
                let val_reg = self.lower_expr(value);
                let dst = self.alloc_reg();
                self.emit(IrInstr::Move {
                    dst,
                    src: val_reg,
                });
                let track = !self.expr_is_copy(value);
                self.bind_var(bind_name, dst, track);
            }

            StmtKind::LetPattern { pattern, value, .. } => {
                let val_reg = self.lower_expr(value);
                self.bind_pattern_vars(val_reg, pattern);
            }

            StmtKind::Assign { target, op, value } => {
                let rhs = self.lower_expr(value);
                match target {
                    AssignTarget::Ident(name, _) => {
                        if let Some(reg) = self.lookup_var(name) {
                            if let Some(bop) = op {
                                let tmp = self.alloc_reg();
                                self.emit(IrInstr::BinOp {
                                    dst: tmp,
                                    op: *bop,
                                    left: reg,
                                    right: rhs,
                                });
                                self.emit(IrInstr::Copy { dst: reg, src: tmp });
                            } else {
                                self.emit(IrInstr::Copy { dst: reg, src: rhs });
                            }
                        }
                    }
                    AssignTarget::Field { object, field, .. } => {
                        let obj = self.lower_expr(object);
                        if let Some(bop) = op {
                            let cur = self.alloc_reg();
                            self.emit(IrInstr::GetField {
                                dst: cur,
                                obj,
                                field: field.clone(),
                            });
                            let tmp = self.alloc_reg();
                            self.emit(IrInstr::BinOp {
                                dst: tmp,
                                op: *bop,
                                left: cur,
                                right: rhs,
                            });
                            self.emit(IrInstr::SetField {
                                obj,
                                field: field.clone(),
                                value: tmp,
                            });
                        } else {
                            self.emit(IrInstr::SetField {
                                obj,
                                field: field.clone(),
                                value: rhs,
                            });
                        }
                    }
                    AssignTarget::Index { object, index, .. } => {
                        let obj = self.lower_expr(object);
                        let idx = self.lower_expr(index);
                        if let Some(bop) = op {
                            let cur = self.alloc_reg();
                            self.emit(IrInstr::GetIndex {
                                dst: cur,
                                obj,
                                index: idx,
                            });
                            let tmp = self.alloc_reg();
                            self.emit(IrInstr::BinOp {
                                dst: tmp,
                                op: *bop,
                                left: cur,
                                right: rhs,
                            });
                            self.emit(IrInstr::SetIndex {
                                obj,
                                index: idx,
                                value: tmp,
                            });
                        } else {
                            self.emit(IrInstr::SetIndex {
                                obj,
                                index: idx,
                                value: rhs,
                            });
                        }
                    }
                }
            }

            StmtKind::Yield(expr) => {
                let src = self.lower_expr(expr);
                self.emit(IrInstr::Yield { src });
            }

            StmtKind::Return(opt_expr) => {
                let r = if self.is_async {
                    let inner_r = if let Some(e) = opt_expr {
                        self.lower_expr(e)
                    } else {
                        let u = self.alloc_reg();
                        self.emit(IrInstr::LoadConst {
                            dst: u,
                            value: IrConst::Nothing,
                        });
                        u
                    };
                    let p = self.alloc_reg();
                    self.emit(IrInstr::MakeVariant {
                        dst: p,
                        choice: "Poll".into(),
                        variant: "Ready".into(),
                        payload: vec![inner_r],
                    });
                    Some(p)
                } else {
                    opt_expr.as_ref().map(|e| self.lower_expr(e))
                };
                self.emit_return_drops(r);
                self.terminate(Terminator::Return(r));
                let dead_bb = self.new_block();
                self.cur_bb = dead_bb;
            }

            StmtKind::If {
                cond,
                then_branch,
                else_branch,
            } => {
                let cond_reg = self.lower_expr(cond);
                let then_bb = self.new_block();
                let else_bb = self.new_block();
                let merge_bb = self.new_block();

                self.terminate(Terminator::Branch {
                    cond: cond_reg,
                    then_bb,
                    else_bb,
                });

                self.cur_bb = then_bb;
                self.push_scope();
                for s in then_branch {
                    self.lower_stmt(s);
                }
                self.pop_scope();
                self.terminate(Terminator::Jump(merge_bb));

                self.cur_bb = else_bb;
                if let Some(eb) = else_branch {
                    self.push_scope();
                    for s in eb {
                        self.lower_stmt(s);
                    }
                    self.pop_scope();
                }
                self.terminate(Terminator::Jump(merge_bb));

                self.cur_bb = merge_bb;
            }

            StmtKind::While { cond, body } => {
                let head_bb = self.new_block();
                let body_bb = self.new_block();
                let exit_bb = self.new_block();

                self.terminate(Terminator::Jump(head_bb));
                self.cur_bb = head_bb;
                let cond_reg = self.lower_expr(cond);
                self.terminate(Terminator::Branch {
                    cond: cond_reg,
                    then_bb: body_bb,
                    else_bb: exit_bb,
                });

                self.loop_stack.push(LoopCtx {
                    break_bb: exit_bb,
                    continue_bb: head_bb,
                });
                self.cur_bb = body_bb;
                self.push_scope();
                for s in body {
                    self.lower_stmt(s);
                }
                self.pop_scope();
                self.terminate(Terminator::Jump(head_bb));
                self.loop_stack.pop();

                self.cur_bb = exit_bb;
            }

            StmtKind::Repeat { count, body } => {
                let limit_reg = self.lower_expr(count);
                let idx_reg = self.alloc_reg();
                let zero = self.alloc_reg();
                let one = self.alloc_reg();
                self.emit(IrInstr::LoadConst {
                    dst: zero,
                    value: IrConst::Int(0),
                });
                self.emit(IrInstr::LoadConst {
                    dst: one,
                    value: IrConst::Int(1),
                });
                self.emit(IrInstr::Copy {
                    dst: idx_reg,
                    src: zero,
                });

                let head_bb = self.new_block();
                let body_bb = self.new_block();
                let step_bb = self.new_block();
                let exit_bb = self.new_block();

                self.terminate(Terminator::Jump(head_bb));
                self.cur_bb = head_bb;
                let cond = self.alloc_reg();
                self.emit(IrInstr::BinOp {
                    dst: cond,
                    op: BinaryOp::Lt,
                    left: idx_reg,
                    right: limit_reg,
                });
                self.terminate(Terminator::Branch {
                    cond,
                    then_bb: body_bb,
                    else_bb: exit_bb,
                });

                self.loop_stack.push(LoopCtx {
                    break_bb: exit_bb,
                    continue_bb: step_bb,
                });
                self.cur_bb = body_bb;
                self.push_scope();
                for s in body {
                    self.lower_stmt(s);
                }
                self.pop_scope();
                self.terminate(Terminator::Jump(step_bb));

                self.cur_bb = step_bb;
                let next_idx = self.alloc_reg();
                self.emit(IrInstr::BinOp {
                    dst: next_idx,
                    op: BinaryOp::Add,
                    left: idx_reg,
                    right: one,
                });
                self.emit(IrInstr::Copy {
                    dst: idx_reg,
                    src: next_idx,
                });
                self.terminate(Terminator::Jump(head_bb));
                self.loop_stack.pop();

                self.cur_bb = exit_bb;
            }

            StmtKind::ForRange {
                var,
                start,
                end,
                inclusive,
                body,
            } => {
                let start_r = self.lower_expr(start);
                let end_r = self.lower_expr(end);
                let idx_reg = self.alloc_reg();
                let one = self.alloc_reg();
                self.emit(IrInstr::LoadConst {
                    dst: one,
                    value: IrConst::Int(1),
                });
                self.emit(IrInstr::Copy {
                    dst: idx_reg,
                    src: start_r,
                });

                let head_bb = self.new_block();
                let body_bb = self.new_block();
                let step_bb = self.new_block();
                let exit_bb = self.new_block();

                self.terminate(Terminator::Jump(head_bb));
                self.cur_bb = head_bb;
                let cond = self.alloc_reg();
                let cmp_op = if *inclusive {
                    BinaryOp::LtEq
                } else {
                    BinaryOp::Lt
                };
                self.emit(IrInstr::BinOp {
                    dst: cond,
                    op: cmp_op,
                    left: idx_reg,
                    right: end_r,
                });
                self.terminate(Terminator::Branch {
                    cond,
                    then_bb: body_bb,
                    else_bb: exit_bb,
                });

                self.loop_stack.push(LoopCtx {
                    break_bb: exit_bb,
                    continue_bb: step_bb,
                });
                self.cur_bb = body_bb;
                self.push_scope();
                let var_reg = self.alloc_reg();
                self.emit(IrInstr::Copy {
                    dst: var_reg,
                    src: idx_reg,
                });
                self.bind_var(var.clone(), var_reg, false);
                for s in body {
                    self.lower_stmt(s);
                }
                self.pop_scope();
                self.terminate(Terminator::Jump(step_bb));

                self.cur_bb = step_bb;
                let next_idx = self.alloc_reg();
                self.emit(IrInstr::BinOp {
                    dst: next_idx,
                    op: BinaryOp::Add,
                    left: idx_reg,
                    right: one,
                });
                self.emit(IrInstr::Copy {
                    dst: idx_reg,
                    src: next_idx,
                });
                self.terminate(Terminator::Jump(head_bb));
                self.loop_stack.pop();

                self.cur_bb = exit_bb;
            }

            StmtKind::ForEach {
                var,
                iterable,
                body,
            } => {
                self.lower_for_each(Some(var), None, iterable, body);
            }

            StmtKind::ForEachPattern {
                pattern,
                iterable,
                body,
            } => {
                self.lower_for_each(None, Some(pattern), iterable, body);
            }

            StmtKind::Break => {
                if let Some(ctx) = self.loop_stack.last() {
                    let target = ctx.break_bb;
                    self.terminate(Terminator::Jump(target));
                    let dead_bb = self.new_block();
                    self.cur_bb = dead_bb;
                }
            }

            StmtKind::Continue => {
                if let Some(ctx) = self.loop_stack.last() {
                    let target = ctx.continue_bb;
                    self.terminate(Terminator::Jump(target));
                    let dead_bb = self.new_block();
                    self.cur_bb = dead_bb;
                }
            }

            StmtKind::Assert { cond, message, .. } => {
                let r = self.lower_expr(cond);
                self.emit(IrInstr::Assert {
                    cond: r,
                    message: message.clone(),
                });
            }

            StmtKind::Expr(expr) => {
                let _ = self.lower_expr(expr);
            }

            _ => {}
        }
    }

    fn lower_expr(&mut self, expr: &Expr) -> Reg {
        let dst = self.alloc_reg();
        match &expr.kind {
            ExprKind::Literal(lit) => {
                let val = match lit {
                    Literal::Int(v) => IrConst::Int(*v),
                    Literal::Float(v) => IrConst::Float(*v),
                    Literal::String(s) => IrConst::String(s.clone()),
                    Literal::Char(c) => IrConst::Char(*c),
                    Literal::Bool(b) => IrConst::Bool(*b),
                    Literal::Nothing => IrConst::Nothing,
                };
                self.emit(IrInstr::LoadConst { dst, value: val });
                dst
            }
            ExprKind::Ident(name) => {
                if let Some(r) = self.lookup_var(name) {
                    return r;
                }
                let resolved_name = self
                    .mod_builder
                    .checked
                    .resolved_symbols
                    .get(&(expr.span.file_id.0, expr.span.start, expr.span.end))
                    .cloned()
                    .unwrap_or_else(|| name.clone());
                if let Some(r) = self.lookup_var(&resolved_name) {
                    return r;
                }
                if let Some(const_e) = self.mod_builder.const_exprs.get(&resolved_name).cloned() {
                    return self.lower_expr(&const_e);
                }
                // Function reference used as value
                self.emit(IrInstr::MakeClosure {
                    dst,
                    fn_name: resolved_name,
                    captures: vec![],
                });
                dst
            }
            ExprKind::Path(segments) => {
                let joined = segments.join("::");
                if let Some(r) = self.lookup_var(&joined) {
                    return r;
                }
                let resolved = self
                    .mod_builder
                    .checked
                    .resolved_symbols
                    .get(&(expr.span.file_id.0, expr.span.start, expr.span.end))
                    .cloned()
                    .unwrap_or(joined);
                if let Some(r) = self.lookup_var(&resolved) {
                    return r;
                }
                if let Some(const_e) = self.mod_builder.const_exprs.get(&resolved).cloned() {
                    return self.lower_expr(&const_e);
                }
                if let Some((choice, var)) = resolved.split_once("::")
                    && self.mod_builder.checked.choices.contains_key(choice)
                {
                    self.emit(IrInstr::MakeVariant {
                        dst,
                        choice: choice.to_string(),
                        variant: var.to_string(),
                        payload: vec![],
                    });
                    return dst;
                }
                self.emit(IrInstr::MakeClosure {
                    dst,
                    fn_name: resolved,
                    captures: vec![],
                });
                dst
            }
            ExprKind::Binary {
                op: BinaryOp::And,
                left,
                right,
            } => {
                let l = self.lower_expr(left);
                let rhs_bb = self.new_block();
                let false_bb = self.new_block();
                let merge_bb = self.new_block();
                self.terminate(Terminator::Branch {
                    cond: l,
                    then_bb: rhs_bb,
                    else_bb: false_bb,
                });

                self.cur_bb = rhs_bb;
                let r = self.lower_expr(right);
                self.emit(IrInstr::Copy { dst, src: r });
                self.terminate(Terminator::Jump(merge_bb));

                self.cur_bb = false_bb;
                self.emit(IrInstr::LoadConst {
                    dst,
                    value: IrConst::Bool(false),
                });
                self.terminate(Terminator::Jump(merge_bb));

                self.cur_bb = merge_bb;
                dst
            }
            ExprKind::Binary {
                op: BinaryOp::Or,
                left,
                right,
            } => {
                let l = self.lower_expr(left);
                let true_bb = self.new_block();
                let rhs_bb = self.new_block();
                let merge_bb = self.new_block();
                self.terminate(Terminator::Branch {
                    cond: l,
                    then_bb: true_bb,
                    else_bb: rhs_bb,
                });

                self.cur_bb = true_bb;
                self.emit(IrInstr::LoadConst {
                    dst,
                    value: IrConst::Bool(true),
                });
                self.terminate(Terminator::Jump(merge_bb));

                self.cur_bb = rhs_bb;
                let r = self.lower_expr(right);
                self.emit(IrInstr::Copy { dst, src: r });
                self.terminate(Terminator::Jump(merge_bb));

                self.cur_bb = merge_bb;
                dst
            }
            ExprKind::Binary { op, left, right } => {
                let l = self.lower_expr(left);
                let r = self.lower_expr(right);
                self.emit(IrInstr::BinOp {
                    dst,
                    op: *op,
                    left: l,
                    right: r,
                });
                dst
            }
            ExprKind::Unary { op, expr: inner } => {
                let s = self.lower_expr(inner);
                self.emit(IrInstr::UnaryOp {
                    dst,
                    op: *op,
                    src: s,
                });
                dst
            }
            ExprKind::IfExpr {
                cond,
                then_expr,
                else_expr,
            } => {
                let c = self.lower_expr(cond);
                let then_bb = self.new_block();
                let else_bb = self.new_block();
                let merge_bb = self.new_block();
                self.terminate(Terminator::Branch {
                    cond: c,
                    then_bb,
                    else_bb,
                });

                self.cur_bb = then_bb;
                let tv = self.lower_expr(then_expr);
                self.emit(IrInstr::Copy { dst, src: tv });
                self.terminate(Terminator::Jump(merge_bb));

                self.cur_bb = else_bb;
                let ev = self.lower_expr(else_expr);
                self.emit(IrInstr::Copy { dst, src: ev });
                self.terminate(Terminator::Jump(merge_bb));

                self.cur_bb = merge_bb;
                dst
            }
            ExprKind::Call { callee, args } => {
                if let ExprKind::Path(p) = &callee.kind
                    && p.len() == 1
                    && p[0] == "__syla_async_block"
                    && let Some(Expr {
                        kind: ExprKind::Lambda { body, .. },
                        span: bspan,
                    }) = args.first()
                {
                    let captures = self.collect_captures_in_expr(body, &HashSet::new());
                    let cap_regs: Vec<Reg> = captures
                        .iter()
                        .filter_map(|c| self.lookup_var(c))
                        .collect();
                    let fn_name = self.mod_builder.next_lambda_name("async_block");
                    let body_stmts = vec![Stmt::new(StmtKind::Return(Some((**body).clone())), *bspan)];
                    let ir_fn = self
                        .mod_builder
                        .lower_async_function(&fn_name, &[], &captures, &body_stmts);
                    self.mod_builder.functions.push(ir_fn);
                    self.emit(IrInstr::Call {
                        dst,
                        callee: CallTarget::Named(fn_name),
                        args: cap_regs,
                    });
                    return dst;
                }
                // For mutable caller-owned `Bytes` output buffers of foreign
                // calls, lower the borrowed variable directly (instead of a
                // `Borrow` clone) so the buffer is mutated in place and the
                // updated length is observable by the caller.
                let mut mut_buffer_indices: Vec<usize> = Vec::new();
                if let ExprKind::Ident(n) = &callee.kind
                    && self.lookup_var(n).is_none()
                    && let Some(sig) = self.mod_builder.checked.extern_functions.get(n)
                {
                    for (i, (_, own, ty)) in sig.params.iter().enumerate() {
                        if matches!(own, OwnershipMode::BorrowMut) && matches!(ty, Type::Bytes) {
                            mut_buffer_indices.push(i);
                        }
                    }
                }
                let arg_regs: Vec<Reg> = args
                    .iter()
                    .enumerate()
                    .map(|(i, a)| {
                        if mut_buffer_indices.contains(&i)
                            && let ExprKind::Borrow {
                                expr: inner,
                                mutable: true,
                            } = &a.kind
                        {
                            return self.lower_expr(inner);
                        }
                        self.lower_expr(a)
                    })
                    .collect();
                match &callee.kind {
                    ExprKind::Ident(n) if self.lookup_var(n).is_none() => {
                        if n == "Some" || n == "Ok" || n == "Err" {
                            let choice = if n == "Some" { "Option" } else { "Result" };
                            self.emit(IrInstr::MakeVariant {
                                dst,
                                choice: choice.into(),
                                variant: n.clone(),
                                payload: arg_regs,
                            });
                            return dst;
                        }
                        let target = self
                            .mod_builder
                            .checked
                            .resolved_symbols
                            .get(&(callee.span.file_id.0, callee.span.start, callee.span.end))
                            .cloned()
                            .unwrap_or_else(|| n.clone());
                        if let Some(r) = self.lookup_var(&target) {
                            self.emit(IrInstr::Call {
                                dst,
                                callee: CallTarget::Dynamic(r),
                                args: arg_regs,
                            });
                            return dst;
                        }
                        self.emit(IrInstr::Call {
                            dst,
                            callee: CallTarget::Named(target),
                            args: arg_regs,
                        });
                    }
                    ExprKind::Path(p) => {
                        let raw = p.join("::");
                        let target = self
                            .mod_builder
                            .checked
                            .resolved_symbols
                            .get(&(callee.span.file_id.0, callee.span.start, callee.span.end))
                            .cloned()
                            .unwrap_or(raw);
                        if let Some(r) = self.lookup_var(&target) {
                            self.emit(IrInstr::Call {
                                dst,
                                callee: CallTarget::Dynamic(r),
                                args: arg_regs,
                            });
                            return dst;
                        }
                        if let Some((choice, var)) = target.split_once("::")
                            && self.mod_builder.checked.choices.contains_key(choice)
                        {
                            self.emit(IrInstr::MakeVariant {
                                dst,
                                choice: choice.to_string(),
                                variant: var.to_string(),
                                payload: arg_regs,
                            });
                            return dst;
                        }
                        self.emit(IrInstr::Call {
                            dst,
                            callee: CallTarget::Named(target),
                            args: arg_regs,
                        });
                    }
                    _ => {
                        let c_reg = self.lower_expr(callee);
                        self.emit(IrInstr::Call {
                            dst,
                            callee: CallTarget::Dynamic(c_reg),
                            args: arg_regs,
                        });
                    }
                }
                dst
            }
            ExprKind::MethodCall {
                receiver,
                method,
                args,
            } => {
                let rec = self.lower_expr(receiver);
                let arg_regs: Vec<Reg> = args.iter().map(|a| self.lower_expr(a)).collect();
                self.emit(IrInstr::CallMethod {
                    dst,
                    receiver: rec,
                    method: method.clone(),
                    args: arg_regs,
                });
                dst
            }
            ExprKind::FieldAccess { object, field } => {
                let obj = self.lower_expr(object);
                self.emit(IrInstr::GetField {
                    dst,
                    obj,
                    field: field.clone(),
                });
                dst
            }
            ExprKind::Index { object, index } => {
                let obj = self.lower_expr(object);
                let idx = self.lower_expr(index);
                self.emit(IrInstr::GetIndex {
                    dst,
                    obj,
                    index: idx,
                });
                dst
            }
            ExprKind::List(items) => {
                let regs: Vec<Reg> = items.iter().map(|i| self.lower_expr(i)).collect();
                self.emit(IrInstr::MakeList { dst, items: regs });
                dst
            }
            ExprKind::Map(pairs) => {
                let regs: Vec<(Reg, Reg)> = pairs
                    .iter()
                    .map(|(k, v)| (self.lower_expr(k), self.lower_expr(v)))
                    .collect();
                self.emit(IrInstr::MakeMap { dst, pairs: regs });
                dst
            }
            ExprKind::Tuple(items) => {
                let regs: Vec<Reg> = items.iter().map(|i| self.lower_expr(i)).collect();
                self.emit(IrInstr::MakeTuple { dst, items: regs });
                dst
            }
            ExprKind::RecordLit { name, fields } => {
                let canon = self
                    .mod_builder
                    .checked
                    .resolved_symbols
                    .get(&(expr.span.file_id.0, expr.span.start, expr.span.end))
                    .cloned()
                    .unwrap_or_else(|| name.clone());
                let regs: Vec<(String, Reg)> = fields
                    .iter()
                    .map(|(k, v)| (k.clone(), self.lower_expr(v)))
                    .collect();
                self.emit(IrInstr::MakeRecord {
                    dst,
                    name: canon,
                    fields: regs,
                });
                dst
            }
            ExprKind::Range {
                start,
                end,
                inclusive,
            } => {
                let s = self.lower_expr(start);
                let mut e = self.lower_expr(end);
                if *inclusive {
                    let one = self.alloc_reg();
                    let adjusted = self.alloc_reg();
                    self.emit(IrInstr::LoadConst {
                        dst: one,
                        value: IrConst::Int(1),
                    });
                    self.emit(IrInstr::BinOp {
                        dst: adjusted,
                        op: BinaryOp::Add,
                        left: e,
                        right: one,
                    });
                    e = adjusted;
                }
                self.emit(IrInstr::Call {
                    dst,
                    callee: CallTarget::Named("range".into()),
                    args: vec![s, e],
                });
                dst
            }
            ExprKind::Lambda { params, body, .. } => {
                let param_names: HashSet<String> = params.iter().map(|p| p.name.clone()).collect();
                let captures = self.collect_captures_in_expr(body, &param_names);
                let cap_regs: Vec<Reg> = captures
                    .iter()
                    .filter_map(|c| self.lookup_var(c))
                    .collect();
                let fn_name = self.mod_builder.next_lambda_name("lambda");
                let body_stmts = vec![Stmt::new(
                    StmtKind::Return(Some((**body).clone())),
                    body.span,
                )];
                let ir_fn = self
                    .mod_builder
                    .lower_function(&fn_name, params, &captures, &body_stmts);
                self.mod_builder.functions.push(ir_fn);
                self.emit(IrInstr::MakeClosure {
                    dst,
                    fn_name,
                    captures: cap_regs,
                });
                dst
            }
            ExprKind::Match { scrutinee, arms } => {
                let scr = self.lower_expr(scrutinee);
                let merge_bb = self.new_block();

                for arm in arms {
                    let body_bb = self.new_block();
                    let next_arm_bb = self.new_block();
                    let cond = self.lower_pattern_cond(scr, &arm.pattern);
                    if let Some(guard) = &arm.guard {
                        let guard_bb = self.new_block();
                        let guard_fail_bb = self.new_block();
                        self.terminate(Terminator::Branch {
                            cond,
                            then_bb: guard_bb,
                            else_bb: next_arm_bb,
                        });
                        self.cur_bb = guard_bb;
                        self.push_scope();
                        self.bind_pattern_vars(scr, &arm.pattern);
                        let gcond = self.lower_expr(guard);
                        self.terminate(Terminator::Branch {
                            cond: gcond,
                            then_bb: body_bb,
                            else_bb: guard_fail_bb,
                        });

                        self.cur_bb = guard_fail_bb;
                        self.emit_scope_drops();
                        self.terminate(Terminator::Jump(next_arm_bb));

                        self.cur_bb = body_bb;
                        let arm_val = self.lower_expr(&arm.body);
                        self.emit(IrInstr::Copy { dst, src: arm_val });
                        self.pop_scope();
                        self.terminate(Terminator::Jump(merge_bb));
                    } else {
                        self.terminate(Terminator::Branch {
                            cond,
                            then_bb: body_bb,
                            else_bb: next_arm_bb,
                        });

                        self.cur_bb = body_bb;
                        self.push_scope();
                        self.bind_pattern_vars(scr, &arm.pattern);
                        let arm_val = self.lower_expr(&arm.body);
                        self.emit(IrInstr::Copy { dst, src: arm_val });
                        self.pop_scope();
                        self.terminate(Terminator::Jump(merge_bb));
                    }

                    self.cur_bb = next_arm_bb;
                }
                self.terminate(Terminator::Jump(merge_bb));
                self.cur_bb = merge_bb;
                dst
            }
            ExprKind::Block { stmts, tail } => {
                self.push_scope();
                for s in stmts {
                    self.lower_stmt(s);
                }
                if let Some(t) = tail {
                    let tr = self.lower_expr(t);
                    self.emit(IrInstr::Copy { dst, src: tr });
                } else {
                    self.emit(IrInstr::LoadConst {
                        dst,
                        value: IrConst::Nothing,
                    });
                }
                self.pop_scope();
                dst
            }
            ExprKind::Borrow {
                expr: inner,
                mutable,
            } => {
                let s = self.lower_expr(inner);
                self.emit(IrInstr::Borrow {
                    dst,
                    src: s,
                    mutable: *mutable,
                });
                dst
            }
            ExprKind::Move(inner) => {
                let s = self.lower_expr(inner);
                self.emit(IrInstr::Move { dst, src: s });
                dst
            }
            ExprKind::Clone(inner) => {
                let s = self.lower_expr(inner);
                self.emit(IrInstr::Clone { dst, src: s });
                dst
            }
            ExprKind::Try(inner) => {
                let s = self.lower_expr(inner);
                if self.is_async {
                    let is_ok = self.alloc_reg();
                    let is_some = self.alloc_reg();
                    let is_good = self.alloc_reg();
                    self.emit(IrInstr::IsVariant {
                        dst: is_ok,
                        src: s,
                        variant: "Ok".into(),
                    });
                    self.emit(IrInstr::IsVariant {
                        dst: is_some,
                        src: s,
                        variant: "Some".into(),
                    });
                    self.emit(IrInstr::BinOp {
                        dst: is_good,
                        op: BinaryOp::Or,
                        left: is_ok,
                        right: is_some,
                    });
                    let ok_bb = self.new_block();
                    let err_bb = self.new_block();
                    self.terminate(Terminator::Branch {
                        cond: is_good,
                        then_bb: ok_bb,
                        else_bb: err_bb,
                    });
                    self.cur_bb = err_bb;
                    let ready_err = self.alloc_reg();
                    self.emit(IrInstr::MakeVariant {
                        dst: ready_err,
                        choice: "Poll".into(),
                        variant: "Ready".into(),
                        payload: vec![s],
                    });
                    self.terminate(Terminator::Return(Some(ready_err)));
                    self.cur_bb = ok_bb;
                    self.emit(IrInstr::UnwrapVariantField {
                        dst,
                        src: s,
                        index: 0,
                    });
                } else {
                    self.emit(IrInstr::UnwrapOrReturn { dst, src: s });
                }
                dst
            }
            ExprKind::Spawn(stmts) => {
                let captures = self.collect_captures_in_stmts(stmts);
                let cap_regs: Vec<Reg> = captures
                    .iter()
                    .filter_map(|c| self.lookup_var(c))
                    .collect();
                let fn_name = self.mod_builder.next_lambda_name("task");
                let mut wrapped = stmts.clone();
                if !matches!(wrapped.last().map(|s| &s.kind), Some(StmtKind::Return(_)))
                    && let Some(last_expr) = wrapped.last().and_then(|s| match &s.kind {
                        StmtKind::Expr(e) => Some(e.clone()),
                        _ => None,
                    }) {
                        wrapped.pop();
                        wrapped.push(Stmt::new(
                            StmtKind::Return(Some(last_expr)),
                            expr.span,
                        ));
                    }
                let ir_fn = self
                    .mod_builder
                    .lower_function(&fn_name, &[], &captures, &wrapped);
                self.mod_builder.functions.push(ir_fn);
                self.emit(IrInstr::Spawn {
                    dst,
                    fn_name,
                    captures: cap_regs,
                });
                dst
            }
            ExprKind::Await(inner) => {
                let inner_ty = self
                    .mod_builder
                    .checked
                    .expr_types
                    .get(&(inner.span.start, inner.span.end));
                let is_future_await = !matches!(inner_ty, Some(Type::Task(_)))
                    && (self.is_async || matches!(inner_ty, Some(Type::Future(_))));
                let t = self.lower_expr(inner);
                if is_future_await {
                    self.emit(IrInstr::Call {
                        dst,
                        callee: CallTarget::Named("__syla_internal_await_future".into()),
                        args: vec![t],
                    });
                } else {
                    self.emit(IrInstr::Await { dst, task: t });
                }
                dst
            }
            ExprKind::Cast {
                expr: inner,
                target_type,
            } => {
                let s = self.lower_expr(inner);
                let target = match target_type {
                    TypeExpr::Named { name, .. } => match name.as_str() {
                        "Integer" => CastKind::Int,
                        "Float" => CastKind::Float,
                        "Boolean" => CastKind::Bool,
                        "String" => CastKind::String,
                        "Character" => CastKind::Char,
                        _ => CastKind::String,
                    },
                    _ => CastKind::String,
                };
                self.emit(IrInstr::Cast {
                    dst,
                    src: s,
                    target,
                });
                dst
            }
        }
    }

    fn lower_for_each(
        &mut self,
        var: Option<&str>,
        pattern: Option<&Pattern>,
        iterable: &Expr,
        body: &[Stmt],
    ) {
        let raw_iter_reg = self.lower_expr(iterable);
        let iter_ty = self
            .mod_builder
            .checked
            .expr_types
            .get(&(iterable.span.start, iterable.span.end));
        let iter_reg = if iter_ty.is_some_and(is_set_type) {
            let list_reg = self.alloc_reg();
            self.emit(IrInstr::CallMethod {
                dst: list_reg,
                receiver: raw_iter_reg,
                method: "to_list".into(),
                args: vec![],
            });
            list_reg
        } else if iter_ty.is_some_and(is_map_type) {
            let list_reg = self.alloc_reg();
            self.emit(IrInstr::CallMethod {
                dst: list_reg,
                receiver: raw_iter_reg,
                method: "entries".into(),
                args: vec![],
            });
            list_reg
        } else {
            raw_iter_reg
        };
        let len_reg = self.alloc_reg();
        self.emit(IrInstr::Call {
            dst: len_reg,
            callee: CallTarget::Named("len".into()),
            args: vec![iter_reg],
        });
        let idx_reg = self.alloc_reg();
        let zero = self.alloc_reg();
        let one = self.alloc_reg();
        self.emit(IrInstr::LoadConst {
            dst: zero,
            value: IrConst::Int(0),
        });
        self.emit(IrInstr::LoadConst {
            dst: one,
            value: IrConst::Int(1),
        });
        self.emit(IrInstr::Copy {
            dst: idx_reg,
            src: zero,
        });

        let head_bb = self.new_block();
        let body_bb = self.new_block();
        let step_bb = self.new_block();
        let exit_bb = self.new_block();

        self.terminate(Terminator::Jump(head_bb));
        self.cur_bb = head_bb;
        let cond = self.alloc_reg();
        self.emit(IrInstr::BinOp {
            dst: cond,
            op: BinaryOp::Lt,
            left: idx_reg,
            right: len_reg,
        });
        self.terminate(Terminator::Branch {
            cond,
            then_bb: body_bb,
            else_bb: exit_bb,
        });

        self.loop_stack.push(LoopCtx {
            break_bb: exit_bb,
            continue_bb: step_bb,
        });
        self.cur_bb = body_bb;
        self.push_scope();
        let elem_reg = self.alloc_reg();
        self.emit(IrInstr::GetIndex {
            dst: elem_reg,
            obj: iter_reg,
            index: idx_reg,
        });
        if let Some(v) = var {
            self.bind_var(v.to_string(), elem_reg, false);
        } else if let Some(pat) = pattern {
            self.bind_pattern_vars(elem_reg, pat);
        }
        for s in body {
            self.lower_stmt(s);
        }
        self.pop_scope();
        self.terminate(Terminator::Jump(step_bb));

        self.cur_bb = step_bb;
        let next_idx = self.alloc_reg();
        self.emit(IrInstr::BinOp {
            dst: next_idx,
            op: BinaryOp::Add,
            left: idx_reg,
            right: one,
        });
        self.emit(IrInstr::Copy {
            dst: idx_reg,
            src: next_idx,
        });
        self.terminate(Terminator::Jump(head_bb));
        self.loop_stack.pop();

        self.cur_bb = exit_bb;
    }

    fn lower_pattern_cond(&mut self, scr: Reg, pat: &Pattern) -> Reg {
        let cond = self.alloc_reg();
        match pat {
            Pattern::Wildcard(_) | Pattern::Ident(_, _) => {
                self.emit(IrInstr::LoadConst {
                    dst: cond,
                    value: IrConst::Bool(true),
                });
            }
            Pattern::Literal(lit, _) => {
                let lit_r = self.alloc_reg();
                let val = match lit {
                    Literal::Int(v) => IrConst::Int(*v),
                    Literal::Float(v) => IrConst::Float(*v),
                    Literal::String(s) => IrConst::String(s.clone()),
                    Literal::Char(c) => IrConst::Char(*c),
                    Literal::Bool(b) => IrConst::Bool(*b),
                    Literal::Nothing => IrConst::Nothing,
                };
                self.emit(IrInstr::LoadConst {
                    dst: lit_r,
                    value: val,
                });
                self.emit(IrInstr::BinOp {
                    dst: cond,
                    op: BinaryOp::Eq,
                    left: scr,
                    right: lit_r,
                });
            }
            Pattern::Tuple(elems, _) => {
                let mut acc = self.alloc_reg();
                self.emit(IrInstr::LoadConst {
                    dst: acc,
                    value: IrConst::Bool(true),
                });
                for (i, sub) in elems.iter().enumerate() {
                    if matches!(sub, Pattern::Wildcard(_) | Pattern::Ident(_, _)) {
                        continue;
                    }
                    let er = self.alloc_reg();
                    self.emit(IrInstr::GetField {
                        dst: er,
                        obj: scr,
                        field: i.to_string(),
                    });
                    let sub_ok = self.lower_pattern_cond(er, sub);
                    let next_acc = self.alloc_reg();
                    self.emit(IrInstr::BinOp {
                        dst: next_acc,
                        op: BinaryOp::And,
                        left: acc,
                        right: sub_ok,
                    });
                    acc = next_acc;
                }
                self.emit(IrInstr::Copy { dst: cond, src: acc });
            }
            Pattern::Record { fields, .. } => {
                let mut acc = self.alloc_reg();
                self.emit(IrInstr::LoadConst {
                    dst: acc,
                    value: IrConst::Bool(true),
                });
                for (fname, sub) in fields {
                    if matches!(sub, Pattern::Wildcard(_) | Pattern::Ident(_, _)) {
                        continue;
                    }
                    let fr = self.alloc_reg();
                    self.emit(IrInstr::GetField {
                        dst: fr,
                        obj: scr,
                        field: fname.clone(),
                    });
                    let sub_ok = self.lower_pattern_cond(fr, sub);
                    let next_acc = self.alloc_reg();
                    self.emit(IrInstr::BinOp {
                        dst: next_acc,
                        op: BinaryOp::And,
                        left: acc,
                        right: sub_ok,
                    });
                    acc = next_acc;
                }
                self.emit(IrInstr::Copy { dst: cond, src: acc });
            }
            Pattern::Variant { path, bindings, .. } => {
                let vname = path.last().cloned().unwrap_or_default();
                let var_ok = self.alloc_reg();
                self.emit(IrInstr::IsVariant {
                    dst: var_ok,
                    src: scr,
                    variant: vname,
                });
                if bindings
                    .iter()
                    .all(|b| matches!(b, Pattern::Wildcard(_) | Pattern::Ident(_, _)))
                {
                    return var_ok;
                }
                let sub_bb = self.new_block();
                let false_bb = self.new_block();
                let done_bb = self.new_block();
                self.terminate(Terminator::Branch {
                    cond: var_ok,
                    then_bb: sub_bb,
                    else_bb: false_bb,
                });

                self.cur_bb = false_bb;
                self.emit(IrInstr::LoadConst {
                    dst: cond,
                    value: IrConst::Bool(false),
                });
                self.terminate(Terminator::Jump(done_bb));

                self.cur_bb = sub_bb;
                let mut acc = self.alloc_reg();
                self.emit(IrInstr::LoadConst {
                    dst: acc,
                    value: IrConst::Bool(true),
                });
                for (i, sub) in bindings.iter().enumerate() {
                    if matches!(sub, Pattern::Wildcard(_) | Pattern::Ident(_, _)) {
                        continue;
                    }
                    let field_r = self.alloc_reg();
                    self.emit(IrInstr::UnwrapVariantField {
                        dst: field_r,
                        src: scr,
                        index: i,
                    });
                    let sub_ok = self.lower_pattern_cond(field_r, sub);
                    let next_acc = self.alloc_reg();
                    self.emit(IrInstr::BinOp {
                        dst: next_acc,
                        op: BinaryOp::And,
                        left: acc,
                        right: sub_ok,
                    });
                    acc = next_acc;
                }
                self.emit(IrInstr::Copy { dst: cond, src: acc });
                self.terminate(Terminator::Jump(done_bb));

                self.cur_bb = done_bb;
            }
        }
        cond
    }

    fn bind_pattern_vars(&mut self, scr: Reg, pat: &Pattern) {
        match pat {
            Pattern::Ident(name, span) => {
                let bind_name = if self.scopes.len() == 1 {
                    self.mod_builder
                        .checked
                        .decl_canonical_names
                        .get(&(span.file_id.0, span.start, span.end))
                        .cloned()
                        .unwrap_or_else(|| name.clone())
                } else {
                    name.clone()
                };
                self.bind_var(bind_name, scr, false);
            }
            Pattern::Tuple(elems, _) => {
                for (i, sub) in elems.iter().enumerate() {
                    let er = self.alloc_reg();
                    self.emit(IrInstr::GetField {
                        dst: er,
                        obj: scr,
                        field: i.to_string(),
                    });
                    self.bind_pattern_vars(er, sub);
                }
            }
            Pattern::Record { fields, .. } => {
                for (fname, sub) in fields {
                    let fr = self.alloc_reg();
                    self.emit(IrInstr::GetField {
                        dst: fr,
                        obj: scr,
                        field: fname.clone(),
                    });
                    self.bind_pattern_vars(fr, sub);
                }
            }
            Pattern::Variant { bindings, .. } => {
                for (i, b) in bindings.iter().enumerate() {
                    let field_r = self.alloc_reg();
                    self.emit(IrInstr::UnwrapVariantField {
                        dst: field_r,
                        src: scr,
                        index: i,
                    });
                    self.bind_pattern_vars(field_r, b);
                }
            }
            Pattern::Wildcard(_) | Pattern::Literal(_, _) => {}
        }
    }

    fn collect_captures_in_expr(&self, expr: &Expr, bound: &HashSet<String>) -> Vec<String> {
        let mut found = Vec::new();
        self.visit_expr_captures(expr, bound, &mut found);
        found
    }

    fn collect_captures_in_stmts(&self, stmts: &[Stmt]) -> Vec<String> {
        let mut found = Vec::new();
        let mut bound = HashSet::new();
        self.visit_stmt_list_captures(stmts, &mut bound, &mut found);
        found
    }

    fn visit_stmt_list_captures(&self, stmts: &[Stmt], bound: &mut HashSet<String>, out: &mut Vec<String>) {
        for s in stmts {
            match &s.kind {
                StmtKind::Expr(e) | StmtKind::Yield(e) | StmtKind::Return(Some(e)) | StmtKind::Assert { cond: e, .. } => {
                    self.visit_expr_captures(e, bound, out);
                }
                StmtKind::VarDecl { name, value, .. } | StmtKind::ConstDecl { name, value, .. } => {
                    self.visit_expr_captures(value, bound, out);
                    bound.insert(name.clone());
                }
                StmtKind::LetPattern { pattern, value, .. } => {
                    self.visit_expr_captures(value, bound, out);
                    collect_pattern_bound_names(pattern, bound);
                }
                StmtKind::Assign { target, value, .. } => {
                    match target {
                        AssignTarget::Ident(n, _) => {
                            if !bound.contains(n) && self.lookup_var(n).is_some() && !out.contains(n) {
                                out.push(n.clone());
                            }
                        }
                        AssignTarget::Field { object, .. } => self.visit_expr_captures(object, bound, out),
                        AssignTarget::Index { object, index, .. } => {
                            self.visit_expr_captures(object, bound, out);
                            self.visit_expr_captures(index, bound, out);
                        }
                    }
                    self.visit_expr_captures(value, bound, out);
                }
                StmtKind::If { cond, then_branch, else_branch } => {
                    self.visit_expr_captures(cond, bound, out);
                    let mut tb = bound.clone();
                    self.visit_stmt_list_captures(then_branch, &mut tb, out);
                    if let Some(eb) = else_branch {
                        let mut eb_bound = bound.clone();
                        self.visit_stmt_list_captures(eb, &mut eb_bound, out);
                    }
                }
                StmtKind::While { cond, body } => {
                    self.visit_expr_captures(cond, bound, out);
                    let mut bb = bound.clone();
                    self.visit_stmt_list_captures(body, &mut bb, out);
                }
                StmtKind::Repeat { count, body } => {
                    self.visit_expr_captures(count, bound, out);
                    let mut bb = bound.clone();
                    self.visit_stmt_list_captures(body, &mut bb, out);
                }
                StmtKind::ForEach { var, iterable, body } => {
                    self.visit_expr_captures(iterable, bound, out);
                    let mut bb = bound.clone();
                    bb.insert(var.clone());
                    self.visit_stmt_list_captures(body, &mut bb, out);
                }
                StmtKind::ForEachPattern { pattern, iterable, body } => {
                    self.visit_expr_captures(iterable, bound, out);
                    let mut bb = bound.clone();
                    collect_pattern_bound_names(pattern, &mut bb);
                    self.visit_stmt_list_captures(body, &mut bb, out);
                }
                StmtKind::ForRange { var, start, end, body, .. } => {
                    self.visit_expr_captures(start, bound, out);
                    self.visit_expr_captures(end, bound, out);
                    let mut bb = bound.clone();
                    bb.insert(var.clone());
                    self.visit_stmt_list_captures(body, &mut bb, out);
                }
                _ => {}
            }
        }
    }

    fn visit_expr_captures(&self, expr: &Expr, bound: &HashSet<String>, out: &mut Vec<String>) {
        match &expr.kind {
            ExprKind::Ident(n) => {
                if !bound.contains(n) && self.lookup_var(n).is_some() && !out.contains(n) {
                    out.push(n.clone());
                }
            }
            ExprKind::Binary { left, right, .. } => {
                self.visit_expr_captures(left, bound, out);
                self.visit_expr_captures(right, bound, out);
            }
            ExprKind::Unary { expr: e, .. }
            | ExprKind::Borrow { expr: e, .. }
            | ExprKind::Move(e)
            | ExprKind::Clone(e)
            | ExprKind::Try(e)
            | ExprKind::Await(e)
            | ExprKind::Cast { expr: e, .. } => self.visit_expr_captures(e, bound, out),
            ExprKind::Call { callee, args } => {
                self.visit_expr_captures(callee, bound, out);
                for a in args {
                    self.visit_expr_captures(a, bound, out);
                }
            }
            ExprKind::MethodCall { receiver, args, .. } => {
                self.visit_expr_captures(receiver, bound, out);
                for a in args {
                    self.visit_expr_captures(a, bound, out);
                }
            }
            ExprKind::IfExpr {
                cond,
                then_expr,
                else_expr,
            } => {
                self.visit_expr_captures(cond, bound, out);
                self.visit_expr_captures(then_expr, bound, out);
                self.visit_expr_captures(else_expr, bound, out);
            }
            ExprKind::FieldAccess { object, .. } => {
                self.visit_expr_captures(object, bound, out);
            }
            ExprKind::Index { object, index } => {
                self.visit_expr_captures(object, bound, out);
                self.visit_expr_captures(index, bound, out);
            }
            ExprKind::Range { start, end, .. } => {
                self.visit_expr_captures(start, bound, out);
                self.visit_expr_captures(end, bound, out);
            }
            ExprKind::List(xs) | ExprKind::Tuple(xs) => {
                for x in xs {
                    self.visit_expr_captures(x, bound, out);
                }
            }
            ExprKind::Map(pairs) => {
                for (k, v) in pairs {
                    self.visit_expr_captures(k, bound, out);
                    self.visit_expr_captures(v, bound, out);
                }
            }
            ExprKind::RecordLit { fields, .. } => {
                for (_, v) in fields {
                    self.visit_expr_captures(v, bound, out);
                }
            }
            ExprKind::Lambda { params, body, .. } => {
                let mut inner_bound = bound.clone();
                for p in params {
                    inner_bound.insert(p.name.clone());
                }
                self.visit_expr_captures(body, &inner_bound, out);
            }
            ExprKind::Match { scrutinee, arms } => {
                self.visit_expr_captures(scrutinee, bound, out);
                for arm in arms {
                    let mut arm_bound = bound.clone();
                    collect_pattern_bound_names(&arm.pattern, &mut arm_bound);
                    if let Some(g) = &arm.guard {
                        self.visit_expr_captures(g, &arm_bound, out);
                    }
                    self.visit_expr_captures(&arm.body, &arm_bound, out);
                }
            }
            ExprKind::Block { stmts, tail } => {
                let mut block_bound = bound.clone();
                self.visit_stmt_list_captures(stmts, &mut block_bound, out);
                if let Some(t) = tail {
                    self.visit_expr_captures(t, &block_bound, out);
                }
            }
            ExprKind::Spawn(stmts) => {
                let mut spawn_bound = bound.clone();
                self.visit_stmt_list_captures(stmts, &mut spawn_bound, out);
            }
            _ => {}
        }
    }
}

fn is_set_type(ty: &Type) -> bool {
    match ty {
        Type::Reference { inner, .. } => is_set_type(inner),
        Type::Set(_) => true,
        Type::Record { name, .. } => name == "Set",
        _ => false,
    }
}

fn is_map_type(ty: &Type) -> bool {
    match ty {
        Type::Reference { inner, .. } => is_map_type(inner),
        Type::Map(_, _) => true,
        Type::Record { name, .. } => name == "Map",
        _ => false,
    }
}

fn collect_pattern_bound_names(pat: &Pattern, bound: &mut HashSet<String>) {
    match pat {
        Pattern::Ident(n, _) => {
            bound.insert(n.clone());
        }
        Pattern::Tuple(elems, _) => {
            for e in elems {
                collect_pattern_bound_names(e, bound);
            }
        }
        Pattern::Record { fields, .. } => {
            for (_, sub) in fields {
                collect_pattern_bound_names(sub, bound);
            }
        }
        Pattern::Variant { bindings, .. } => {
            for b in bindings {
                collect_pattern_bound_names(b, bound);
            }
        }
        Pattern::Wildcard(_) | Pattern::Literal(_, _) => {}
    }
}

const ASYNC_BODY_REG_OFFSET: usize = 2;

fn shift_reg(r: Reg, off: usize) -> Reg {
    r + off
}

fn shift_instr_regs(instr: &IrInstr, off: usize) -> IrInstr {
    match instr {
        IrInstr::LoadConst { dst, value } => IrInstr::LoadConst {
            dst: shift_reg(*dst, off),
            value: value.clone(),
        },
        IrInstr::Copy { dst, src } => IrInstr::Copy {
            dst: shift_reg(*dst, off),
            src: shift_reg(*src, off),
        },
        IrInstr::Move { dst, src } => IrInstr::Move {
            dst: shift_reg(*dst, off),
            src: shift_reg(*src, off),
        },
        IrInstr::Borrow { dst, src, mutable } => IrInstr::Borrow {
            dst: shift_reg(*dst, off),
            src: shift_reg(*src, off),
            mutable: *mutable,
        },
        IrInstr::Clone { dst, src } => IrInstr::Clone {
            dst: shift_reg(*dst, off),
            src: shift_reg(*src, off),
        },
        IrInstr::BinOp {
            dst,
            op,
            left,
            right,
        } => IrInstr::BinOp {
            dst: shift_reg(*dst, off),
            op: *op,
            left: shift_reg(*left, off),
            right: shift_reg(*right, off),
        },
        IrInstr::UnaryOp { dst, op, src } => IrInstr::UnaryOp {
            dst: shift_reg(*dst, off),
            op: *op,
            src: shift_reg(*src, off),
        },
        IrInstr::Cast { dst, src, target } => IrInstr::Cast {
            dst: shift_reg(*dst, off),
            src: shift_reg(*src, off),
            target: target.clone(),
        },
        IrInstr::MakeList { dst, items } => IrInstr::MakeList {
            dst: shift_reg(*dst, off),
            items: items.iter().map(|r| shift_reg(*r, off)).collect(),
        },
        IrInstr::MakeMap { dst, pairs } => IrInstr::MakeMap {
            dst: shift_reg(*dst, off),
            pairs: pairs
                .iter()
                .map(|(k, v)| (shift_reg(*k, off), shift_reg(*v, off)))
                .collect(),
        },
        IrInstr::MakeTuple { dst, items } => IrInstr::MakeTuple {
            dst: shift_reg(*dst, off),
            items: items.iter().map(|r| shift_reg(*r, off)).collect(),
        },
        IrInstr::MakeRecord { dst, name, fields } => IrInstr::MakeRecord {
            dst: shift_reg(*dst, off),
            name: name.clone(),
            fields: fields
                .iter()
                .map(|(f, r)| (f.clone(), shift_reg(*r, off)))
                .collect(),
        },
        IrInstr::MakeVariant {
            dst,
            choice,
            variant,
            payload,
        } => IrInstr::MakeVariant {
            dst: shift_reg(*dst, off),
            choice: choice.clone(),
            variant: variant.clone(),
            payload: payload.iter().map(|r| shift_reg(*r, off)).collect(),
        },
        IrInstr::MakeClosure {
            dst,
            fn_name,
            captures,
        } => IrInstr::MakeClosure {
            dst: shift_reg(*dst, off),
            fn_name: fn_name.clone(),
            captures: captures.iter().map(|r| shift_reg(*r, off)).collect(),
        },
        IrInstr::GetField { dst, obj, field } => IrInstr::GetField {
            dst: shift_reg(*dst, off),
            obj: shift_reg(*obj, off),
            field: field.clone(),
        },
        IrInstr::SetField { obj, field, value } => IrInstr::SetField {
            obj: shift_reg(*obj, off),
            field: field.clone(),
            value: shift_reg(*value, off),
        },
        IrInstr::GetIndex { dst, obj, index } => IrInstr::GetIndex {
            dst: shift_reg(*dst, off),
            obj: shift_reg(*obj, off),
            index: shift_reg(*index, off),
        },
        IrInstr::SetIndex { obj, index, value } => IrInstr::SetIndex {
            obj: shift_reg(*obj, off),
            index: shift_reg(*index, off),
            value: shift_reg(*value, off),
        },
        IrInstr::IsVariant { dst, src, variant } => IrInstr::IsVariant {
            dst: shift_reg(*dst, off),
            src: shift_reg(*src, off),
            variant: variant.clone(),
        },
        IrInstr::UnwrapVariantField { dst, src, index } => IrInstr::UnwrapVariantField {
            dst: shift_reg(*dst, off),
            src: shift_reg(*src, off),
            index: *index,
        },
        IrInstr::UnwrapOrReturn { dst, src } => IrInstr::UnwrapOrReturn {
            dst: shift_reg(*dst, off),
            src: shift_reg(*src, off),
        },
        IrInstr::Call { dst, callee, args } => IrInstr::Call {
            dst: shift_reg(*dst, off),
            callee: match callee {
                CallTarget::Named(n) => CallTarget::Named(n.clone()),
                CallTarget::Dynamic(r) => CallTarget::Dynamic(shift_reg(*r, off)),
            },
            args: args.iter().map(|r| shift_reg(*r, off)).collect(),
        },
        IrInstr::CallMethod {
            dst,
            receiver,
            method,
            args,
        } => IrInstr::CallMethod {
            dst: shift_reg(*dst, off),
            receiver: shift_reg(*receiver, off),
            method: method.clone(),
            args: args.iter().map(|r| shift_reg(*r, off)).collect(),
        },
        IrInstr::Spawn {
            dst,
            fn_name,
            captures,
        } => IrInstr::Spawn {
            dst: shift_reg(*dst, off),
            fn_name: fn_name.clone(),
            captures: captures.iter().map(|r| shift_reg(*r, off)).collect(),
        },
        IrInstr::Await { dst, task } => IrInstr::Await {
            dst: shift_reg(*dst, off),
            task: shift_reg(*task, off),
        },
        IrInstr::Yield { src } => IrInstr::Yield {
            src: shift_reg(*src, off),
        },
        IrInstr::Assert { cond, message } => IrInstr::Assert {
            cond: shift_reg(*cond, off),
            message: message.clone(),
        },
        IrInstr::Drop { reg } => IrInstr::Drop {
            reg: shift_reg(*reg, off),
        },
        IrInstr::Nop => IrInstr::Nop,
    }
}

fn transform_raw_async_to_poll_fn(
    poll_name: &str,
    raw_blocks: Vec<BasicBlock>,
    raw_num_regs: usize,
) -> IrFunction {
    let mut blocks: Vec<BasicBlock> = Vec::new();
    let mut next_reg = ASYNC_BODY_REG_OFFSET + raw_num_regs;
    let alloc_reg = |nr: &mut usize| -> Reg {
        let r = *nr;
        *nr += 1;
        r
    };
    let new_block = |bs: &mut Vec<BasicBlock>| -> BlockId {
        let id = bs.len();
        bs.push(BasicBlock {
            id,
            instrs: Vec::new(),
            terminator: Terminator::Return(None),
        });
        id
    };

    let entry_bb = new_block(&mut blocks); // 0
    let suspend_bb = new_block(&mut blocks); // 1
    let invalid_state_bb = new_block(&mut blocks); // 2

    // Pre-allocate shared registers initialized in entry_bb so every state branch dominates them.
    let sm_reg: Reg = 0;
    let waker_reg: Reg = 1;
    let const_0 = alloc_reg(&mut next_reg);
    let const_1 = alloc_reg(&mut next_reg);
    let const_2 = alloc_reg(&mut next_reg);
    let const_neg1 = alloc_reg(&mut next_reg);
    let st_reg = alloc_reg(&mut next_reg);
    let frame_reg = alloc_reg(&mut next_reg);
    let idx_regs: Vec<Reg> = (0..raw_num_regs).map(|_| alloc_reg(&mut next_reg)).collect();

    // Populate suspend_bb
    {
        let pend_reg = alloc_reg(&mut next_reg);
        blocks[suspend_bb].instrs.push(IrInstr::MakeVariant {
            dst: pend_reg,
            choice: "Poll".into(),
            variant: "Pending".into(),
            payload: Vec::new(),
        });
        blocks[suspend_bb].terminator = Terminator::Return(Some(pend_reg));
    }

    // Populate invalid_state_bb
    {
        let false_reg = alloc_reg(&mut next_reg);
        let pend_reg = alloc_reg(&mut next_reg);
        blocks[invalid_state_bb].instrs.push(IrInstr::LoadConst {
            dst: false_reg,
            value: IrConst::Bool(false),
        });
        blocks[invalid_state_bb].instrs.push(IrInstr::Assert {
            cond: false_reg,
            message: Some("Async future polled after completion or invalid state".into()),
        });
        blocks[invalid_state_bb].instrs.push(IrInstr::MakeVariant {
            dst: pend_reg,
            choice: "Poll".into(),
            variant: "Pending".into(),
            payload: Vec::new(),
        });
        blocks[invalid_state_bb].terminator = Terminator::Return(Some(pend_reg));
    }

    // Entry block for each original raw BasicBlock
    let raw_entry_bbs: Vec<BlockId> = (0..raw_blocks.len()).map(|_| new_block(&mut blocks)).collect();

    let mut state_resume_bbs: Vec<(i64, BlockId)> = Vec::new();
    let mut next_state_id: i64 = 1;

    for (raw_idx, raw_bb) in raw_blocks.iter().enumerate() {
        let mut cur_bb = raw_entry_bbs[raw_idx];
        for instr in &raw_bb.instrs {
            if let IrInstr::Call {
                dst: aw_dst,
                callee: CallTarget::Named(cname),
                args,
            } = instr
                && cname == "__syla_internal_await_future"
                && let Some(&fut_raw_reg) = args.first()
            {
                let state_id = next_state_id;
                next_state_id += 1;

                let save_bb = new_block(&mut blocks);
                let resume_bb = new_block(&mut blocks);
                let ready_bb = new_block(&mut blocks);
                let cont_bb = new_block(&mut blocks);
                state_resume_bbs.push((state_id, resume_bb));

                blocks[cur_bb].terminator = Terminator::Jump(save_bb);

                // save_bb: sm[0] = state_id; sm[2] = fut_reg; frame[0..R] = body_regs; jump resume_bb
                let st_const = alloc_reg(&mut next_reg);
                blocks[save_bb].instrs.push(IrInstr::LoadConst {
                    dst: st_const,
                    value: IrConst::Int(state_id),
                });
                blocks[save_bb].instrs.push(IrInstr::SetIndex {
                    obj: sm_reg,
                    index: const_0,
                    value: st_const,
                });
                blocks[save_bb].instrs.push(IrInstr::SetIndex {
                    obj: sm_reg,
                    index: const_2,
                    value: shift_reg(fut_raw_reg, ASYNC_BODY_REG_OFFSET),
                });
                for (r, &idx_r) in idx_regs.iter().enumerate() {
                    blocks[save_bb].instrs.push(IrInstr::SetIndex {
                        obj: frame_reg,
                        index: idx_r,
                        value: shift_reg(r, ASYNC_BODY_REG_OFFSET),
                    });
                }
                blocks[save_bb].terminator = Terminator::Jump(resume_bb);

                // resume_bb: poll_res = sm[2].poll(waker); if Poll::Ready jump ready_bb else jump suspend_bb
                let child_reg = alloc_reg(&mut next_reg);
                let poll_res = alloc_reg(&mut next_reg);
                let is_ready = alloc_reg(&mut next_reg);
                blocks[resume_bb].instrs.push(IrInstr::GetIndex {
                    dst: child_reg,
                    obj: sm_reg,
                    index: const_2,
                });
                blocks[resume_bb].instrs.push(IrInstr::CallMethod {
                    dst: poll_res,
                    receiver: child_reg,
                    method: "poll".into(),
                    args: vec![waker_reg],
                });
                blocks[resume_bb].instrs.push(IrInstr::IsVariant {
                    dst: is_ready,
                    src: poll_res,
                    variant: "Ready".into(),
                });
                blocks[resume_bb].terminator = Terminator::Branch {
                    cond: is_ready,
                    then_bb: ready_bb,
                    else_bb: suspend_bb,
                };

                // ready_bb: aw_dst = poll_res[0]; sm[2] = nothing; jump cont_bb
                let noth_reg = alloc_reg(&mut next_reg);
                blocks[ready_bb].instrs.push(IrInstr::UnwrapVariantField {
                    dst: shift_reg(*aw_dst, ASYNC_BODY_REG_OFFSET),
                    src: poll_res,
                    index: 0,
                });
                blocks[ready_bb].instrs.push(IrInstr::LoadConst {
                    dst: noth_reg,
                    value: IrConst::Nothing,
                });
                blocks[ready_bb].instrs.push(IrInstr::SetIndex {
                    obj: sm_reg,
                    index: const_2,
                    value: noth_reg,
                });
                blocks[ready_bb].terminator = Terminator::Jump(cont_bb);

                cur_bb = cont_bb;
            } else {
                blocks[cur_bb]
                    .instrs
                    .push(shift_instr_regs(instr, ASYNC_BODY_REG_OFFSET));
            }
        }

        blocks[cur_bb].terminator = match &raw_bb.terminator {
            Terminator::Jump(t) => Terminator::Jump(raw_entry_bbs[*t]),
            Terminator::Branch {
                cond,
                then_bb,
                else_bb,
            } => Terminator::Branch {
                cond: shift_reg(*cond, ASYNC_BODY_REG_OFFSET),
                then_bb: raw_entry_bbs[*then_bb],
                else_bb: raw_entry_bbs[*else_bb],
            },
            Terminator::Return(opt_r) => {
                // Mark terminal state -1 before returning Poll::Ready(...)
                blocks[cur_bb].instrs.push(IrInstr::SetIndex {
                    obj: sm_reg,
                    index: const_0,
                    value: const_neg1,
                });
                Terminator::Return(opt_r.map(|r| shift_reg(r, ASYNC_BODY_REG_OFFSET)))
            }
        };
    }

    // Build entry_bb: init constants, load state + frame, restore all raw_num_regs, then dispatch on state.
    blocks[entry_bb].instrs.extend([
        IrInstr::LoadConst {
            dst: const_0,
            value: IrConst::Int(0),
        },
        IrInstr::LoadConst {
            dst: const_1,
            value: IrConst::Int(1),
        },
        IrInstr::LoadConst {
            dst: const_2,
            value: IrConst::Int(2),
        },
        IrInstr::LoadConst {
            dst: const_neg1,
            value: IrConst::Int(-1),
        },
        IrInstr::GetIndex {
            dst: st_reg,
            obj: sm_reg,
            index: const_0,
        },
        IrInstr::GetIndex {
            dst: frame_reg,
            obj: sm_reg,
            index: const_1,
        },
    ]);
    for (r, &idx_r) in idx_regs.iter().enumerate() {
        blocks[entry_bb].instrs.push(IrInstr::LoadConst {
            dst: idx_r,
            value: IrConst::Int(r as i64),
        });
        blocks[entry_bb].instrs.push(IrInstr::GetIndex {
            dst: shift_reg(r, ASYNC_BODY_REG_OFFSET),
            obj: frame_reg,
            index: idx_r,
        });
    }

    let mut targets: Vec<(i64, BlockId)> = Vec::with_capacity(1 + state_resume_bbs.len());
    targets.push((0, raw_entry_bbs[0]));
    targets.extend(state_resume_bbs);

    let mut disp_bb = entry_bb;
    for (i, (st_val, target_bb)) in targets.iter().enumerate() {
        let cmp_val = alloc_reg(&mut next_reg);
        let cmp_res = alloc_reg(&mut next_reg);
        let next_disp = if i + 1 < targets.len() {
            new_block(&mut blocks)
        } else {
            invalid_state_bb
        };
        blocks[disp_bb].instrs.push(IrInstr::LoadConst {
            dst: cmp_val,
            value: IrConst::Int(*st_val),
        });
        blocks[disp_bb].instrs.push(IrInstr::BinOp {
            dst: cmp_res,
            op: BinaryOp::Eq,
            left: st_reg,
            right: cmp_val,
        });
        blocks[disp_bb].terminator = Terminator::Branch {
            cond: cmp_res,
            then_bb: *target_bb,
            else_bb: next_disp,
        };
        disp_bb = next_disp;
    }

    IrFunction {
        name: poll_name.to_string(),
        params: vec!["__sm".into(), "__waker".into()],
        num_captures: 0,
        num_regs: next_reg,
        blocks,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use syla_diagnostics::SourceMap;
    use syla_lexer::tokenize;
    use syla_parser::parse;
    use syla_sema::analyze;

    fn compile_ir(src: &str) -> String {
        let mut sm = SourceMap::new();
        let fid = sm.add_file("t.syla", src);
        let (toks, _) = tokenize(fid, src);
        let parsed = parse(&toks);
        assert!(parsed.diagnostics.is_empty(), "{:?}", parsed.diagnostics);
        let checked = analyze(&parsed.program);
        assert!(checked.diagnostics.is_empty(), "{:?}", checked.diagnostics);
        lower(&checked).pretty_print()
    }

    #[test]
    fn normalizes_english_conventional_hybrid_to_identical_ir() {
        let english = "Let price be 500.\nLet quantity be 4.\nCalculate total as price multiplied by quantity.\nYield total.";
        let conventional = "price = 500.\nquantity = 4.\ntotal = price * quantity.\nYield total.";
        let hybrid = "Let price be 500.\nquantity = 4.\ntotal = price * quantity.\nYield total.";

        let ir1 = compile_ir(english);
        let ir2 = compile_ir(conventional);
        let ir3 = compile_ir(hybrid);

        assert_eq!(ir1, ir2);
        assert_eq!(ir2, ir3);
    }

    #[test]
    fn lowers_set_iteration_and_nested_combinator_captures() {
        let src = "\
Let offset be 5.
let opt = Some(10).
let res = opt.map(|x| x + offset).
Let mutable s: Set<Integer> be Set::new().
let _ = s.insert(1).
For each item in s do:
    Yield item.
End.
Yield res.unwrap().
";
        let ir = compile_ir(src);
        assert!(ir.contains("to_list"));
        assert!(ir.contains("captures") || ir.contains("MakeClosure"));
    }

    #[test]
    fn lowers_async_fn_and_blocks_to_poll_state_machines() {
        let src = r#"
async fn sum_two(a: Integer, b: Integer) -> Integer {
    mutable total = a.
    mutable i = 0.
    While i < 2 do:
        await async::yield_now().
        Set total to total + b.
        Set i to i + 1.
    End.
    Return total.
}
async fn driver() -> Integer {
    Let ch: Channel<Integer> be Channel::new().
    Let f be async {
        Let _s be await ch.send_async(10).
        (await ch.recv_async()).unwrap_or(0)
    }.
    Let x be await sum_two(1, 2).
    Let y be await f.
    x + y
}
Yield async::block_on(driver()).
"#;
        let mut sm = SourceMap::new();
        let fid = sm.add_file("async_ir.syla", src);
        let (toks, _) = tokenize(fid, src);
        let parsed = parse(&toks);
        assert!(parsed.diagnostics.is_empty(), "{:?}", parsed.diagnostics);
        let checked = analyze(&parsed.program);
        assert!(checked.diagnostics.is_empty(), "{:?}", checked.diagnostics);
        let module = lower(&checked);
        let violations = verify::verify(&module);
        assert!(violations.is_ok(), "IR violations: {:?}", violations);
        let printed = module.pretty_print();
        assert!(!printed.contains("__syla_internal_await_future"), "raw await leaked:\n{}", printed);
        assert!(printed.contains("__async_make_future"));
        assert!(printed.contains("__async_poll_"));
    }
}
