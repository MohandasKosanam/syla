//! Semantic analysis, deterministic type inference, scope resolution, and capability checking.

use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;
use syle_ast::*;
use syle_diagnostics::{Diagnostic, Span};
use syle_types::{Capability, ChoiceDef, ChoiceVariantDef, RecordDef, Type, TypeCtx};

/// Resolved variable binding metadata.
#[derive(Debug, Clone)]
pub struct VarInfo {
    pub ty: Type,
    pub mutable: bool,
    pub is_const: bool,
    pub decl_span: Span,
}

/// Resolved function signature.
#[derive(Debug, Clone)]
pub struct FnSig {
    pub name: String,
    pub type_params: Vec<String>,
    pub params: Vec<(String, OwnershipMode, Type)>,
    pub ret: Type,
    pub required_cap: Option<Capability>,
    pub is_builtin: bool,
    pub span: Span,
}

/// Output of semantic analysis for a single Syle program.
#[derive(Debug, Clone)]
pub struct CheckedProgram {
    pub program: Program,
    pub declared_capabilities: HashSet<Capability>,
    pub records: HashMap<String, RecordDef>,
    pub choices: HashMap<String, ChoiceDef>,
    pub functions: HashMap<String, FnSig>,
    pub extern_functions: HashMap<String, FnSig>,
    pub extern_libraries: HashMap<String, (String, Option<String>)>,
    pub methods: HashMap<(String, String), FnSig>,
    /// Maps AST node byte span `(start, end)` -> resolved static type.
    pub expr_types: HashMap<(usize, usize), Type>,
    /// Marks conventional `x = val` statements that resolved to mutating an existing variable.
    pub reassignments: HashSet<(usize, usize)>,
    pub diagnostics: Vec<Diagnostic>,
}

static BUILTIN_FN_TABLE: OnceLock<HashMap<String, FnSig>> = OnceLock::new();

/// Looks up a built-in standard-library function signature from the single
/// authoritative `syle_sema` registry (shared across sema, LSP, and CLI tools).
pub fn lookup_builtin_function(name: &str) -> Option<&'static FnSig> {
    let table = BUILTIN_FN_TABLE.get_or_init(|| {
        SemanticAnalyzer::new(Program {
            edition: None,
            module_name: None,
            statements: Vec::new(),
        })
        .functions
    });
    table.get(name)
}

pub fn analyze(program: &Program) -> CheckedProgram {
    let mut analyzer = SemanticAnalyzer::new(program.clone());
    analyzer.run();
    CheckedProgram {
        program: analyzer.program,
        declared_capabilities: analyzer.declared_capabilities,
        records: analyzer.records,
        choices: analyzer.choices,
        functions: analyzer.functions,
        extern_functions: analyzer.extern_functions,
        extern_libraries: analyzer.extern_libraries,
        methods: analyzer.methods,
        expr_types: analyzer.expr_types,
        reassignments: analyzer.reassignments,
        diagnostics: analyzer.diagnostics,
    }
}

struct SemanticAnalyzer {
    program: Program,
    tctx: TypeCtx,
    scopes: Vec<HashMap<String, VarInfo>>,
    declared_capabilities: HashSet<Capability>,
    records: HashMap<String, RecordDef>,
    choices: HashMap<String, ChoiceDef>,
    functions: HashMap<String, FnSig>,
    extern_functions: HashMap<String, FnSig>,
    extern_libraries: HashMap<String, (String, Option<String>)>,
    methods: HashMap<(String, String), FnSig>,
    expr_types: HashMap<(usize, usize), Type>,
    reassignments: HashSet<(usize, usize)>,
    diagnostics: Vec<Diagnostic>,
    current_return_type: Option<Type>,
    loop_depth: usize,
    lambda_counter: usize,
}

impl SemanticAnalyzer {
    fn new(program: Program) -> Self {
        let mut s = Self {
            program,
            tctx: TypeCtx::new(),
            scopes: vec![HashMap::new()],
            declared_capabilities: HashSet::from([Capability::Console]),
            records: HashMap::new(),
            choices: HashMap::new(),
            functions: HashMap::new(),
            extern_functions: HashMap::new(),
            extern_libraries: HashMap::new(),
            methods: HashMap::new(),
            expr_types: HashMap::new(),
            reassignments: HashSet::new(),
            diagnostics: Vec::new(),
            current_return_type: None,
            loop_depth: 0,
            lambda_counter: 0,
        };
        s.register_builtins();
        s
    }

    fn span_key(span: Span) -> (usize, usize) {
        (span.start, span.end)
    }

    fn record_expr_type(&mut self, span: Span, ty: &Type) {
        let resolved = self.tctx.resolve(ty);
        self.expr_types.insert(Self::span_key(span), resolved);
    }

    fn error(&mut self, code: &str, title: &str, msg: impl Into<String>, span: Span, help: Option<&str>) {
        let mut d = Diagnostic::error(code, title, msg, span);
        if let Some(h) = help {
            d = d.with_help(h);
        }
        self.diagnostics.push(d);
    }

    fn push_scope(&mut self) {
        self.scopes.push(HashMap::new());
    }

    fn pop_scope(&mut self) {
        self.scopes.pop();
    }

    fn lookup_var(&self, name: &str) -> Option<&VarInfo> {
        for scope in self.scopes.iter().rev() {
            if let Some(info) = scope.get(name) {
                return Some(info);
            }
        }
        None
    }

    fn define_var(&mut self, name: String, info: VarInfo) {
        if let Some(top) = self.scopes.last_mut() {
            top.insert(name, info);
        }
    }

    fn register_builtins(&mut self) {
        // Prelude Choices: Option<T>, Result<T, E>
        self.choices.insert(
            "Option".into(),
            ChoiceDef {
                name: "Option".into(),
                type_params: vec!["T".into()],
                variants: vec![
                    ChoiceVariantDef {
                        name: "Some".into(),
                        payload: vec![Type::GenericParam("T".into())],
                    },
                    ChoiceVariantDef {
                        name: "None".into(),
                        payload: vec![],
                    },
                ],
            },
        );
        self.choices.insert(
            "Result".into(),
            ChoiceDef {
                name: "Result".into(),
                type_params: vec!["T".into(), "E".into()],
                variants: vec![
                    ChoiceVariantDef {
                        name: "Ok".into(),
                        payload: vec![Type::GenericParam("T".into())],
                    },
                    ChoiceVariantDef {
                        name: "Err".into(),
                        payload: vec![Type::GenericParam("E".into())],
                    },
                ],
            },
        );

        let add_fn = |funcs: &mut HashMap<String, FnSig>, name: &str, params: Vec<(&str, OwnershipMode, Type)>, ret: Type, cap: Option<Capability>| {
            funcs.insert(
                name.to_string(),
                FnSig {
                    name: name.to_string(),
                    type_params: Vec::new(),
                    params: params
                        .into_iter()
                        .map(|(n, o, t)| (n.to_string(), o, t))
                        .collect(),
                    ret,
                    required_cap: cap,
                    is_builtin: true,
                    span: Span::dummy(),
                },
            );
        };
        let add_generic_fn = |funcs: &mut HashMap<String, FnSig>, name: &str, type_params: Vec<&str>, params: Vec<(&str, OwnershipMode, Type)>, ret: Type, cap: Option<Capability>| {
            funcs.insert(
                name.to_string(),
                FnSig {
                    name: name.to_string(),
                    type_params: type_params.into_iter().map(|s| s.to_string()).collect(),
                    params: params
                        .into_iter()
                        .map(|(n, o, t)| (n.to_string(), o, t))
                        .collect(),
                    ret,
                    required_cap: cap,
                    is_builtin: true,
                    span: Span::dummy(),
                },
            );
        };

        // Core helpers
        let funcs = &mut self.functions;
        add_fn(funcs, "len", vec![("value", OwnershipMode::Borrow, Type::Any)], Type::Integer, None);
        add_fn(funcs, "str", vec![("value", OwnershipMode::Borrow, Type::Any)], Type::String, None);
        add_fn(funcs, "to_string", vec![("value", OwnershipMode::Borrow, Type::Any)], Type::String, None);
        add_fn(funcs, "to_int", vec![("value", OwnershipMode::Borrow, Type::Any)], Type::Integer, None);
        add_fn(funcs, "to_float", vec![("value", OwnershipMode::Borrow, Type::Any)], Type::Float, None);
        add_fn(funcs, "parse_int", vec![("text", OwnershipMode::Borrow, Type::String)], Type::Result(Box::new(Type::Integer), Box::new(Type::String)), None);
        add_fn(funcs, "parse_float", vec![("text", OwnershipMode::Borrow, Type::String)], Type::Result(Box::new(Type::Float), Box::new(Type::String)), None);
        add_fn(funcs, "range", vec![("start", OwnershipMode::Default, Type::Integer), ("end", OwnershipMode::Default, Type::Integer)], Type::List(Box::new(Type::Integer)), None);
        add_fn(funcs, "type_of", vec![("value", OwnershipMode::Borrow, Type::Any)], Type::String, None);
        add_fn(funcs, "join", vec![("task", OwnershipMode::Owned, Type::Task(Box::new(Type::Any)))], Type::Any, None);
        add_fn(funcs, "channel", vec![], Type::Channel(Box::new(Type::Any)), None);
        add_fn(funcs, "Channel::new", vec![], Type::Channel(Box::new(Type::Any)), None);
        add_fn(funcs, "Some", vec![("value", OwnershipMode::Default, Type::Any)], Type::Option(Box::new(Type::Any)), None);
        add_fn(funcs, "Option::Some", vec![("value", OwnershipMode::Default, Type::Any)], Type::Option(Box::new(Type::Any)), None);
        add_fn(funcs, "Ok", vec![("value", OwnershipMode::Default, Type::Any)], Type::Result(Box::new(Type::Any), Box::new(Type::String)), None);
        add_fn(funcs, "Result::Ok", vec![("value", OwnershipMode::Default, Type::Any)], Type::Result(Box::new(Type::Any), Box::new(Type::String)), None);
        add_fn(funcs, "Err", vec![("error", OwnershipMode::Default, Type::Any)], Type::Result(Box::new(Type::Any), Box::new(Type::Any)), None);
        add_fn(funcs, "Result::Err", vec![("error", OwnershipMode::Default, Type::Any)], Type::Result(Box::new(Type::Any), Box::new(Type::Any)), None);

        // std::math
        add_fn(funcs, "math::abs", vec![("x", OwnershipMode::Default, Type::Float)], Type::Float, None);
        add_fn(funcs, "math::abs_int", vec![("x", OwnershipMode::Default, Type::Integer)], Type::Integer, None);
        add_fn(funcs, "math::sqrt", vec![("x", OwnershipMode::Default, Type::Float)], Type::Float, None);
        add_fn(funcs, "math::pow", vec![("base", OwnershipMode::Default, Type::Float), ("exp", OwnershipMode::Default, Type::Float)], Type::Float, None);
        add_fn(funcs, "math::sin", vec![("x", OwnershipMode::Default, Type::Float)], Type::Float, None);
        add_fn(funcs, "math::cos", vec![("x", OwnershipMode::Default, Type::Float)], Type::Float, None);
        add_fn(funcs, "math::tan", vec![("x", OwnershipMode::Default, Type::Float)], Type::Float, None);
        add_fn(funcs, "math::floor", vec![("x", OwnershipMode::Default, Type::Float)], Type::Float, None);
        add_fn(funcs, "math::ceil", vec![("x", OwnershipMode::Default, Type::Float)], Type::Float, None);
        add_fn(funcs, "math::round", vec![("x", OwnershipMode::Default, Type::Float)], Type::Float, None);
        add_fn(funcs, "math::log", vec![("x", OwnershipMode::Default, Type::Float)], Type::Float, None);
        add_fn(funcs, "math::min", vec![("a", OwnershipMode::Default, Type::Integer), ("b", OwnershipMode::Default, Type::Integer)], Type::Integer, None);
        add_fn(funcs, "math::max", vec![("a", OwnershipMode::Default, Type::Integer), ("b", OwnershipMode::Default, Type::Integer)], Type::Integer, None);

        // std::text
        add_fn(funcs, "text::len", vec![("s", OwnershipMode::Borrow, Type::String)], Type::Integer, None);
        add_fn(funcs, "text::upper", vec![("s", OwnershipMode::Borrow, Type::String)], Type::String, None);
        add_fn(funcs, "text::lower", vec![("s", OwnershipMode::Borrow, Type::String)], Type::String, None);
        add_fn(funcs, "text::trim", vec![("s", OwnershipMode::Borrow, Type::String)], Type::String, None);
        add_fn(funcs, "text::split", vec![("s", OwnershipMode::Borrow, Type::String), ("sep", OwnershipMode::Borrow, Type::String)], Type::List(Box::new(Type::String)), None);
        add_fn(funcs, "text::join", vec![("items", OwnershipMode::Borrow, Type::List(Box::new(Type::String))), ("sep", OwnershipMode::Borrow, Type::String)], Type::String, None);
        add_fn(funcs, "text::contains", vec![("s", OwnershipMode::Borrow, Type::String), ("sub", OwnershipMode::Borrow, Type::String)], Type::Boolean, None);
        add_fn(funcs, "text::replace", vec![("s", OwnershipMode::Borrow, Type::String), ("from", OwnershipMode::Borrow, Type::String), ("to", OwnershipMode::Borrow, Type::String)], Type::String, None);
        add_fn(funcs, "text::starts_with", vec![("s", OwnershipMode::Borrow, Type::String), ("prefix", OwnershipMode::Borrow, Type::String)], Type::Boolean, None);
        add_fn(funcs, "text::ends_with", vec![("s", OwnershipMode::Borrow, Type::String), ("suffix", OwnershipMode::Borrow, Type::String)], Type::Boolean, None);
        add_fn(funcs, "text::substring", vec![("s", OwnershipMode::Borrow, Type::String), ("start", OwnershipMode::Default, Type::Integer), ("end", OwnershipMode::Default, Type::Integer)], Type::String, None);
        add_fn(funcs, "text::chars", vec![("s", OwnershipMode::Borrow, Type::String)], Type::List(Box::new(Type::Character)), None);
        add_fn(funcs, "text::pad_left", vec![("s", OwnershipMode::Borrow, Type::String), ("width", OwnershipMode::Default, Type::Integer), ("pad", OwnershipMode::Borrow, Type::String)], Type::String, None);
        add_fn(funcs, "text::pad_right", vec![("s", OwnershipMode::Borrow, Type::String), ("width", OwnershipMode::Default, Type::Integer), ("pad", OwnershipMode::Borrow, Type::String)], Type::String, None);
        add_fn(funcs, "text::repeat", vec![("s", OwnershipMode::Borrow, Type::String), ("count", OwnershipMode::Default, Type::Integer)], Type::String, None);
        add_fn(funcs, "text::lines", vec![("s", OwnershipMode::Borrow, Type::String)], Type::List(Box::new(Type::String)), None);
        add_fn(funcs, "text::index_of", vec![("s", OwnershipMode::Borrow, Type::String), ("sub", OwnershipMode::Borrow, Type::String)], Type::Option(Box::new(Type::Integer)), None);
        add_fn(funcs, "text::parse_int", vec![("s", OwnershipMode::Borrow, Type::String)], Type::Result(Box::new(Type::Integer), Box::new(Type::String)), None);

        // std::collections
        let set_t = Type::Set(Box::new(Type::GenericParam("T".to_string())));
        add_generic_fn(funcs, "Set::new", vec!["T"], vec![], set_t.clone(), None);
        add_generic_fn(funcs, "collections::set_new", vec!["T"], vec![], set_t.clone(), None);
        add_generic_fn(funcs, "collections::union", vec!["T"], vec![("a", OwnershipMode::Borrow, set_t.clone()), ("b", OwnershipMode::Borrow, set_t.clone())], set_t.clone(), None);
        add_generic_fn(funcs, "collections::intersection", vec!["T"], vec![("a", OwnershipMode::Borrow, set_t.clone()), ("b", OwnershipMode::Borrow, set_t.clone())], set_t, None);
        add_fn(funcs, "collections::sort", vec![("list", OwnershipMode::Borrow, Type::List(Box::new(Type::Any)))], Type::List(Box::new(Type::Any)), None);
        add_fn(funcs, "collections::reverse", vec![("list", OwnershipMode::Borrow, Type::List(Box::new(Type::Any)))], Type::List(Box::new(Type::Any)), None);
        add_fn(funcs, "collections::sum", vec![("list", OwnershipMode::Borrow, Type::List(Box::new(Type::Integer)))], Type::Integer, None);

        // std::fs (capability-gated!)
        add_fn(funcs, "fs::read_file", vec![("path", OwnershipMode::Borrow, Type::String)], Type::Result(Box::new(Type::String), Box::new(Type::String)), Some(Capability::FileRead));
        add_fn(funcs, "fs::write_file", vec![("path", OwnershipMode::Borrow, Type::String), ("content", OwnershipMode::Borrow, Type::String)], Type::Result(Box::new(Type::Unit), Box::new(Type::String)), Some(Capability::FileWrite));
        add_fn(funcs, "fs::exists", vec![("path", OwnershipMode::Borrow, Type::String)], Type::Boolean, Some(Capability::FileRead));
        add_fn(funcs, "fs::remove_file", vec![("path", OwnershipMode::Borrow, Type::String)], Type::Result(Box::new(Type::Unit), Box::new(Type::String)), Some(Capability::FileWrite));

        // std::json
        add_fn(funcs, "json::stringify", vec![("value", OwnershipMode::Borrow, Type::Any)], Type::String, None);
        add_fn(funcs, "json::parse", vec![("text", OwnershipMode::Borrow, Type::String)], Type::Result(Box::new(Type::Any), Box::new(Type::String)), None);

        // std::time (capability-gated!)
        add_fn(funcs, "time::now_millis", vec![], Type::Integer, Some(Capability::Time));
        add_fn(funcs, "time::sleep_ms", vec![("ms", OwnershipMode::Default, Type::Integer)], Type::Unit, Some(Capability::Time));

        // std::sys
        add_fn(funcs, "sys::platform", vec![], Type::String, None);
        add_fn(funcs, "sys::env", vec![("key", OwnershipMode::Borrow, Type::String)], Type::Option(Box::new(Type::String)), Some(Capability::SystemEnv));
        add_fn(funcs, "sys::args", vec![], Type::List(Box::new(Type::String)), Some(Capability::SystemEnv));
        add_fn(funcs, "sys::read_line", vec![("prompt", OwnershipMode::Borrow, Type::String)], Type::String, Some(Capability::Console));
        add_fn(funcs, "sys::exec", vec![("cmd", OwnershipMode::Borrow, Type::String), ("args", OwnershipMode::Borrow, Type::List(Box::new(Type::String)))], Type::Result(Box::new(Type::String), Box::new(Type::String)), Some(Capability::Process));

        // std::net
        add_fn(funcs, "net::http_get", vec![("url", OwnershipMode::Borrow, Type::String)], Type::Result(Box::new(Type::String), Box::new(Type::String)), Some(Capability::Network));

        // std::py (capability-gated Python stdio JSON bridge)
        add_fn(funcs, "py::eval_json", vec![("code", OwnershipMode::Borrow, Type::String), ("input_json", OwnershipMode::Borrow, Type::String)], Type::Result(Box::new(Type::String), Box::new(Type::String)), Some(Capability::PythonHost));
        add_fn(funcs, "py::call", vec![("module", OwnershipMode::Borrow, Type::String), ("func", OwnershipMode::Borrow, Type::String), ("args_json", OwnershipMode::Borrow, Type::String)], Type::Result(Box::new(Type::String), Box::new(Type::String)), Some(Capability::PythonHost));

        // Built-in constants
        self.define_var("math::PI".into(), VarInfo { ty: Type::Float, mutable: false, is_const: true, decl_span: Span::dummy() });
        self.define_var("math::E".into(), VarInfo { ty: Type::Float, mutable: false, is_const: true, decl_span: Span::dummy() });
        self.define_var("None".into(), VarInfo { ty: Type::Option(Box::new(Type::Any)), mutable: false, is_const: true, decl_span: Span::dummy() });
        self.define_var("Option::None".into(), VarInfo { ty: Type::Option(Box::new(Type::Any)), mutable: false, is_const: true, decl_span: Span::dummy() });
    }

    fn run(&mut self) {
        // First pass: collect capabilities, record/choice declarations, externs, and function headers
        let stmts = self.program.statements.clone();
        for stmt in &stmts {
            match &stmt.kind {
                StmtKind::RequireCapability { capabilities } => {
                    for cap_name in capabilities {
                        if let Some(cap) = Capability::from_name(cap_name) {
                            self.declared_capabilities.insert(cap);
                        } else {
                            self.error(
                                "E0402",
                                "Unknown security capability",
                                format!("Capability `{}` is not a recognized Syle capability.", cap_name),
                                stmt.span,
                                Some("Valid capabilities: FileRead, FileWrite, Network, SystemEnv, Process, Time, Concurrency, Ffi."),
                            );
                        }
                    }
                }
                StmtKind::RecordDecl { name, type_params, fields } => {
                    if is_reserved_builtin_type_name(name) {
                        self.error(
                            "E0210",
                            "Reserved built-in type name",
                            format!("Cannot declare record `{}` because `{}` is a built-in type.", name, name),
                            stmt.span,
                            Some("Choose a non-reserved record name."),
                        );
                        continue;
                    }
                    let mut resolved_fields = Vec::new();
                    for f in fields {
                        let fty = self.resolve_type_expr(&f.ty, type_params);
                        resolved_fields.push((f.name.clone(), fty));
                    }
                    self.records.insert(
                        name.clone(),
                        RecordDef {
                            name: name.clone(),
                            type_params: type_params.clone(),
                            fields: resolved_fields,
                        },
                    );
                }
                StmtKind::ChoiceDecl { name, type_params, variants } => {
                    if is_reserved_builtin_type_name(name) {
                        self.error(
                            "E0210",
                            "Reserved built-in type name",
                            format!("Cannot declare choice `{}` because `{}` is a built-in type.", name, name),
                            stmt.span,
                            Some("Choose a non-reserved choice name."),
                        );
                        continue;
                    }
                    let mut resolved_variants = Vec::new();
                    for v in variants {
                        let payload = v
                            .payload
                            .iter()
                            .map(|t| self.resolve_type_expr(t, type_params))
                            .collect();
                        resolved_variants.push(ChoiceVariantDef {
                            name: v.name.clone(),
                            payload,
                        });
                    }
                    self.choices.insert(
                        name.clone(),
                        ChoiceDef {
                            name: name.clone(),
                            type_params: type_params.clone(),
                            variants: resolved_variants,
                        },
                    );
                }
                StmtKind::FnDecl(f) => {
                    let sig = self.build_fn_sig(f, None);
                    self.functions.insert(f.name.clone(), sig);
                }
                StmtKind::ExternFn { abi, library, name, params, return_type } => {
                    let mut sig_params = Vec::new();
                    for p in params {
                        let pty = p
                            .ty
                            .as_ref()
                            .map(|t| self.resolve_type_expr(t, &[]))
                            .unwrap_or_else(|| self.tctx.fresh_var());
                        sig_params.push((p.name.clone(), p.ownership, pty));
                    }
                    let ret = return_type
                        .as_ref()
                        .map(|t| self.resolve_type_expr(t, &[]))
                        .unwrap_or(Type::Unit);
                    let sig = FnSig {
                        name: name.clone(),
                        type_params: Vec::new(),
                        params: sig_params,
                        ret,
                        required_cap: Some(Capability::Ffi),
                        is_builtin: false,
                        span: stmt.span,
                    };
                    self.extern_libraries
                        .insert(name.clone(), (abi.clone(), library.clone()));
                    self.extern_functions.insert(name.clone(), sig.clone());
                    self.functions.insert(name.clone(), sig);
                }
                StmtKind::ImplBlock { target, methods } => {
                    for m in methods {
                        let sig = self.build_fn_sig(m, Some(target));
                        self.methods.insert((target.clone(), m.name.clone()), sig);
                    }
                }
                _ => {}
            }
        }

        // Second pass: analyze all statements sequentially
        for stmt in &stmts {
            self.check_stmt(stmt);
        }
    }

    fn build_fn_sig(&mut self, f: &FnDecl, self_record: Option<&str>) -> FnSig {
        let owner_type_params: Vec<String> = self_record
            .and_then(|name| {
                self.records
                    .get(name)
                    .map(|r| r.type_params.clone())
                    .or_else(|| self.choices.get(name).map(|c| c.type_params.clone()))
            })
            .unwrap_or_default();
        let mut all_type_params = owner_type_params.clone();
        for tp in &f.type_params {
            if !all_type_params.contains(tp) {
                all_type_params.push(tp.clone());
            }
        }
        let owner_args: Vec<Type> = owner_type_params
            .iter()
            .map(|tp| Type::GenericParam(tp.clone()))
            .collect();

        let mut params = Vec::new();
        for p in &f.params {
            let ty = if p.name == "self" && p.ty.is_none() {
                if let Some(rec) = self_record {
                    if self.choices.contains_key(rec) {
                        Type::Choice {
                            name: rec.to_string(),
                            type_args: owner_args.clone(),
                        }
                    } else {
                        Type::Record {
                            name: rec.to_string(),
                            type_args: owner_args.clone(),
                        }
                    }
                } else {
                    self.tctx.fresh_var()
                }
            } else {
                p.ty
                    .as_ref()
                    .map(|t| self.resolve_type_expr(t, &all_type_params))
                    .unwrap_or_else(|| self.tctx.fresh_var())
            };
            params.push((p.name.clone(), p.ownership, ty));
        }
        let ret = f
            .return_type
            .as_ref()
            .map(|t| self.resolve_type_expr(t, &all_type_params))
            .unwrap_or(Type::Unit);
        FnSig {
            name: f.name.clone(),
            type_params: all_type_params,
            params,
            ret,
            required_cap: None,
            is_builtin: false,
            span: f.span,
        }
    }

    fn resolve_type_expr(&mut self, ty: &TypeExpr, type_params: &[String]) -> Type {
        match ty {
            TypeExpr::Unit(_) => Type::Unit,
            TypeExpr::Reference { mutable, inner, .. } => Type::Reference {
                mutable: *mutable,
                inner: Box::new(self.resolve_type_expr(inner, type_params)),
            },
            TypeExpr::Tuple { elements, .. } => Type::Tuple(
                elements
                    .iter()
                    .map(|e| self.resolve_type_expr(e, type_params))
                    .collect(),
            ),
            TypeExpr::Function { params, ret, .. } => Type::Function {
                params: params
                    .iter()
                    .map(|p| self.resolve_type_expr(p, type_params))
                    .collect(),
                ret: Box::new(self.resolve_type_expr(ret, type_params)),
            },
            TypeExpr::Named { name, generics, span } => {
                if type_params.iter().any(|tp| tp == name) {
                    return Type::GenericParam(name.clone());
                }
                match name.as_str() {
                    "Integer" => Type::Integer,
                    "Float" => Type::Float,
                    "Boolean" => Type::Boolean,
                    "Character" => Type::Character,
                    "String" => Type::String,
                    "Unit" => Type::Unit,
                    "Any" => Type::Any,
                    "List" => {
                        let inner = generics
                            .first()
                            .map(|g| self.resolve_type_expr(g, type_params))
                            .unwrap_or_else(|| self.tctx.fresh_var());
                        Type::List(Box::new(inner))
                    }
                    "Map" => {
                        let k = generics
                            .first()
                            .map(|g| self.resolve_type_expr(g, type_params))
                            .unwrap_or_else(|| self.tctx.fresh_var());
                        let v = generics
                            .get(1)
                            .map(|g| self.resolve_type_expr(g, type_params))
                            .unwrap_or_else(|| self.tctx.fresh_var());
                        Type::Map(Box::new(k), Box::new(v))
                    }
                    "Set" => {
                        let inner = generics
                            .first()
                            .map(|g| self.resolve_type_expr(g, type_params))
                            .unwrap_or_else(|| self.tctx.fresh_var());
                        Type::Set(Box::new(inner))
                    }
                    "Option" => {
                        let inner = generics
                            .first()
                            .map(|g| self.resolve_type_expr(g, type_params))
                            .unwrap_or_else(|| self.tctx.fresh_var());
                        Type::Option(Box::new(inner))
                    }
                    "Result" => {
                        let ok = generics
                            .first()
                            .map(|g| self.resolve_type_expr(g, type_params))
                            .unwrap_or_else(|| self.tctx.fresh_var());
                        let err = generics
                            .get(1)
                            .map(|g| self.resolve_type_expr(g, type_params))
                            .unwrap_or(Type::String);
                        Type::Result(Box::new(ok), Box::new(err))
                    }
                    "Task" => {
                        let inner = generics
                            .first()
                            .map(|g| self.resolve_type_expr(g, type_params))
                            .unwrap_or_else(|| self.tctx.fresh_var());
                        Type::Task(Box::new(inner))
                    }
                    "Channel" => {
                        let inner = generics
                            .first()
                            .map(|g| self.resolve_type_expr(g, type_params))
                            .unwrap_or_else(|| self.tctx.fresh_var());
                        Type::Channel(Box::new(inner))
                    }
                    _ => {
                        let resolved_args: Vec<Type> = generics
                            .iter()
                            .map(|g| self.resolve_type_expr(g, type_params))
                            .collect();
                        if self.records.contains_key(name) {
                            Type::Record {
                                name: name.clone(),
                                type_args: resolved_args,
                            }
                        } else if self.choices.contains_key(name) {
                            Type::Choice {
                                name: name.clone(),
                                type_args: resolved_args,
                            }
                        } else {
                            self.error(
                                "E0210",
                                "Unknown type",
                                format!("Type `{}` is not defined in this scope.", name),
                                *span,
                                Some("Check the spelling or declare the record/choice before referencing it."),
                            );
                            Type::Error
                        }
                    }
                }
            }
        }
    }

    fn check_stmt(&mut self, stmt: &Stmt) {
        match &stmt.kind {
            StmtKind::EditionDecl(_)
            | StmtKind::ModuleDecl(_)
            | StmtKind::UseModule { .. }
            | StmtKind::RequireCapability { .. }
            | StmtKind::UseExtension { .. }
            | StmtKind::GrammarRule { .. }
            | StmtKind::ExternFn { .. }
            | StmtKind::RecordDecl { .. }
            | StmtKind::ChoiceDecl { .. } => {}

            StmtKind::ConstDecl { name, ty, value } => {
                let val_ty = self.check_expr(value);
                let final_ty = if let Some(ann) = ty {
                    let ann_ty = self.resolve_type_expr(ann, &[]);
                    self.expect_type(&val_ty, &ann_ty, value.span, "constant declaration")
                } else {
                    val_ty
                };
                self.define_var(
                    name.clone(),
                    VarInfo {
                        ty: final_ty,
                        mutable: false,
                        is_const: true,
                        decl_span: stmt.span,
                    },
                );
            }

            StmtKind::VarDecl {
                name,
                mutable,
                ty,
                value,
                style,
            } => {
                let val_ty = self.check_expr(value);
                // If conventional `x = expr.` and `x` already exists in scope:
                if *style == SyntaxStyle::Conventional && !*mutable && ty.is_none()
                    && let Some(existing) = self.lookup_var(name).cloned() {
                        if existing.is_const {
                            self.error(
                                "E0206",
                                "Cannot reassign constant",
                                format!("Constant `{}` cannot be modified.", name),
                                stmt.span,
                                Some("Use a mutable variable instead of a constant."),
                            );
                            return;
                        }
                        if !existing.mutable {
                            self.error(
                                "E0205",
                                "Cannot reassign immutable variable",
                                format!(
                                    "Variable `{}` is immutable and cannot be reassigned.",
                                    name
                                ),
                                stmt.span,
                                Some(&format!(
                                    "Declare `{}` as mutable (`Let mutable {} be ...` or `mutable {} = ...`), or use `Let` to shadow.",
                                    name, name, name
                                )),
                            ) ;
                            return;
                        }
                        self.expect_type(&val_ty, &existing.ty, value.span, "reassignment");
                        self.reassignments.insert(Self::span_key(stmt.span));
                        return;
                    }

                let final_ty = if let Some(ann) = ty {
                    let ann_ty = self.resolve_type_expr(ann, &[]);
                    self.expect_type(&val_ty, &ann_ty, value.span, "variable declaration")
                } else {
                    val_ty
                };
                self.define_var(
                    name.clone(),
                    VarInfo {
                        ty: final_ty,
                        mutable: *mutable,
                        is_const: false,
                        decl_span: stmt.span,
                    },
                );
            }

            StmtKind::Assign { target, op, value } => {
                let val_ty = self.check_expr(value);
                match target {
                    AssignTarget::Ident(name, span) => {
                        let Some(info) = self.lookup_var(name).cloned() else {
                            self.error(
                                "E0201",
                                "Undefined variable",
                                format!("The variable `{}` has no accessible declaration.", name),
                                *span,
                                Some(&format!("Declare `{}` before assigning to it.", name)),
                            );
                            return;
                        };
                        if info.is_const {
                            self.error(
                                "E0206",
                                "Cannot assign to constant",
                                format!("Constant `{}` cannot be reassigned.", name),
                                *span,
                                None,
                            );
                            return;
                        }
                        if !info.mutable {
                            self.error(
                                "E0205",
                                "Cannot reassign immutable variable",
                                format!("Variable `{}` is immutable.", name),
                                *span,
                                Some(&format!("Declare `{}` with `mutable` to allow reassignment.", name)),
                            );
                            return;
                        }
                        if let Some(bop) = op {
                            let res = self.check_binary_types(*bop, &info.ty, &val_ty, stmt.span);
                            self.expect_type(&res, &info.ty, stmt.span, "compound assignment");
                        } else {
                            self.expect_type(&val_ty, &info.ty, value.span, "assignment");
                        }
                    }
                    AssignTarget::Field { object, field, span } => {
                        let obj_ty = self.check_expr(object);
                        let inner = self.deref_type(&obj_ty);
                        if let Type::Record { name, .. } = inner
                            && let Some(rec) = self.records.get(&name).cloned() {
                                if let Some((_, fty)) = rec.fields.iter().find(|(n, _)| n == field) {
                                    self.expect_type(&val_ty, fty, value.span, "field assignment");
                                } else {
                                    self.error(
                                        "E0211",
                                        "Unknown record field",
                                        format!("Record `{}` has no field named `{}`.", name, field),
                                        *span,
                                        None,
                                    );
                                }
                            }
                    }
                    AssignTarget::Index { object, index, span } => {
                        let obj_ty = self.check_expr(object);
                        let idx_ty = self.check_expr(index);
                        match self.tctx.resolve(&obj_ty) {
                            Type::List(elem) => {
                                self.expect_type(&idx_ty, &Type::Integer, index.span, "list index");
                                self.expect_type(&val_ty, &elem, value.span, "list element assignment");
                            }
                            Type::Map(k, v) => {
                                self.expect_type(&idx_ty, &k, index.span, "map key");
                                self.expect_type(&val_ty, &v, value.span, "map value assignment");
                            }
                            other if other != Type::Error => {
                                self.error(
                                    "E0212",
                                    "Cannot index into type",
                                    format!("Type `{}` does not support indexed assignment.", other),
                                    *span,
                                    None,
                                );
                            }
                            _ => {}
                        }
                    }
                }
            }

            StmtKind::FnDecl(f) => {
                let sig = self.functions.get(&f.name).cloned().unwrap();
                self.check_fn_body(f, &sig);
            }

            StmtKind::ImplBlock { target, methods } => {
                if !self.records.contains_key(target) && !self.choices.contains_key(target) {
                    self.error(
                        "E0210",
                        "Unknown `impl` target type",
                        format!("Type `{}` is not defined.", target),
                        stmt.span,
                        None,
                    );
                }
                for m in methods {
                    if let Some(sig) = self.methods.get(&(target.clone(), m.name.clone())).cloned() {
                        self.check_fn_body(m, &sig);
                    }
                }
            }

            StmtKind::Yield(expr) => {
                self.check_expr(expr);
            }

            StmtKind::Return(opt_expr) => {
                let val_ty = match opt_expr {
                    Some(e) => self.check_expr(e),
                    None => Type::Unit,
                };
                if let Some(expected) = self.current_return_type.clone() {
                    let span = opt_expr.as_ref().map(|e| e.span).unwrap_or(stmt.span);
                    self.expect_type(&val_ty, &expected, span, "return value");
                } else {
                    self.error(
                        "E0213",
                        "`Return` outside of function",
                        "`Return` statements can only appear inside a function body.",
                        stmt.span,
                        Some("Use `Yield` at the top level to produce program output."),
                    );
                }
            }

            StmtKind::If {
                cond,
                then_branch,
                else_branch,
            } => {
                let cond_ty = self.check_expr(cond);
                self.expect_type(&cond_ty, &Type::Boolean, cond.span, "`If` condition");
                self.push_scope();
                for s in then_branch {
                    self.check_stmt(s);
                }
                self.pop_scope();
                if let Some(else_b) = else_branch {
                    self.push_scope();
                    for s in else_b {
                        self.check_stmt(s);
                    }
                    self.pop_scope();
                }
            }

            StmtKind::While { cond, body } => {
                let cond_ty = self.check_expr(cond);
                self.expect_type(&cond_ty, &Type::Boolean, cond.span, "`While` condition");
                self.loop_depth += 1;
                self.push_scope();
                for s in body {
                    self.check_stmt(s);
                }
                self.pop_scope();
                self.loop_depth -= 1;
            }

            StmtKind::Repeat { count, body } => {
                let c_ty = self.check_expr(count);
                self.expect_type(&c_ty, &Type::Integer, count.span, "`Repeat` count");
                self.loop_depth += 1;
                self.push_scope();
                for s in body {
                    self.check_stmt(s);
                }
                self.pop_scope();
                self.loop_depth -= 1;
            }

            StmtKind::ForEach {
                var,
                iterable,
                body,
            } => {
                let it_ty = self.check_expr(iterable);
                let elem_ty = match self.tctx.resolve(&it_ty) {
                    Type::List(t) => *t,
                    Type::Set(t) => *t,
                    Type::String => Type::Character,
                    Type::Error => Type::Error,
                    other => {
                        self.error(
                            "E0214",
                            "Expression is not iterable",
                            format!("Cannot iterate over value of type `{}`.", other),
                            iterable.span,
                            Some("`For each` expects a `List`, `Set`, `Range` (`a..b`), or `String`."),
                        );
                        Type::Error
                    }
                };
                self.loop_depth += 1;
                self.push_scope();
                self.define_var(
                    var.clone(),
                    VarInfo {
                        ty: elem_ty,
                        mutable: false,
                        is_const: false,
                        decl_span: stmt.span,
                    },
                );
                for s in body {
                    self.check_stmt(s);
                }
                self.pop_scope();
                self.loop_depth -= 1;
            }

            StmtKind::ForRange {
                var,
                start,
                end,
                body,
                ..
            } => {
                let st_ty = self.check_expr(start);
                let en_ty = self.check_expr(end);
                self.expect_type(&st_ty, &Type::Integer, start.span, "range start");
                self.expect_type(&en_ty, &Type::Integer, end.span, "range end");
                self.loop_depth += 1;
                self.push_scope();
                self.define_var(
                    var.clone(),
                    VarInfo {
                        ty: Type::Integer,
                        mutable: false,
                        is_const: false,
                        decl_span: stmt.span,
                    },
                );
                for s in body {
                    self.check_stmt(s);
                }
                self.pop_scope();
                self.loop_depth -= 1;
            }

            StmtKind::Break | StmtKind::Continue => {
                if self.loop_depth == 0 {
                    self.error(
                        "E0215",
                        "Loop control outside loop",
                        "`Break` and `Continue` can only be used inside a loop.",
                        stmt.span,
                        None,
                    );
                }
            }

            StmtKind::TestBlock { body, .. } => {
                self.push_scope();
                for s in body {
                    self.check_stmt(s);
                }
                self.pop_scope();
            }

            StmtKind::Assert { cond, .. } => {
                let c_ty = self.check_expr(cond);
                self.expect_type(&c_ty, &Type::Boolean, cond.span, "`Assert` condition");
            }

            StmtKind::Expr(expr) => {
                self.check_expr(expr);
            }
        }
    }

    fn check_fn_body(&mut self, f: &FnDecl, sig: &FnSig) {
        let prev_ret = self.current_return_type.clone();
        self.current_return_type = Some(sig.ret.clone());
        self.push_scope();
        for (pname, ownership, pty) in &sig.params {
            let final_pty = match ownership {
                OwnershipMode::Borrow => Type::Reference {
                    mutable: false,
                    inner: Box::new(pty.clone()),
                },
                OwnershipMode::BorrowMut => Type::Reference {
                    mutable: true,
                    inner: Box::new(pty.clone()),
                },
                OwnershipMode::Default | OwnershipMode::Owned => pty.clone(),
            };
            self.define_var(
                pname.clone(),
                VarInfo {
                    ty: final_pty,
                    mutable: matches!(ownership, OwnershipMode::BorrowMut),
                    is_const: false,
                    decl_span: f.span,
                },
            );
        }
        for s in &f.body {
            self.check_stmt(s);
        }
        self.pop_scope();
        self.current_return_type = prev_ret;
    }

    fn check_expr(&mut self, expr: &Expr) -> Type {
        let ty = match &expr.kind {
            ExprKind::Literal(lit) => match lit {
                Literal::Int(_) => Type::Integer,
                Literal::Float(_) => Type::Float,
                Literal::String(_) => Type::String,
                Literal::Char(_) => Type::Character,
                Literal::Bool(_) => Type::Boolean,
                Literal::Nothing => Type::Unit,
            },
            ExprKind::Ident(name) => {
                if let Some(info) = self.lookup_var(name) {
                    info.ty.clone()
                } else if let Some(sig) = self.functions.get(name) {
                    Type::Function {
                        params: sig.params.iter().map(|p| p.2.clone()).collect(),
                        ret: Box::new(sig.ret.clone()),
                    }
                } else {
                    self.error(
                        "E0201",
                        "Undefined variable",
                        format!("The variable `{}` has no accessible declaration.", name),
                        expr.span,
                        Some(&format!("Declare `{}` before referencing it in this expression.", name)),
                    );
                    Type::Error
                }
            }
            ExprKind::Path(segments) => {
                let joined = segments.join("::");
                if let Some(info) = self.lookup_var(&joined) {
                    info.ty.clone()
                } else if let Some(sig) = self.functions.get(&joined) {
                    Type::Function {
                        params: sig.params.iter().map(|p| p.2.clone()).collect(),
                        ret: Box::new(sig.ret.clone()),
                    }
                } else if segments.len() == 2 {
                    let choice_name = &segments[0];
                    let var_name = &segments[1];
                    if let Some(choice) = self.choices.get(choice_name).cloned() {
                        if let Some(v) = choice.variants.iter().find(|v| &v.name == var_name) {
                            let subst: HashMap<String, Type> = choice
                                .type_params
                                .iter()
                                .map(|tp| (tp.clone(), self.tctx.fresh_var()))
                                .collect();
                            let choice_ty = Type::Choice {
                                name: choice_name.clone(),
                                type_args: choice
                                    .type_params
                                    .iter()
                                    .map(|tp| subst[tp].clone())
                                    .collect(),
                            };
                            if v.payload.is_empty() {
                                choice_ty
                            } else {
                                Type::Function {
                                    params: v.payload.iter().map(|t| t.substitute(&subst)).collect(),
                                    ret: Box::new(choice_ty),
                                }
                            }
                        } else {
                            self.error(
                                "E0216",
                                "Unknown choice variant",
                                format!("Choice `{}` has no variant `{}`.", choice_name, var_name),
                                expr.span,
                                None,
                            );
                            Type::Error
                        }
                    } else {
                        self.error(
                            "E0201",
                            "Undefined symbol path",
                            format!("Symbol `{}` could not be resolved.", joined),
                            expr.span,
                            None,
                        );
                        Type::Error
                    }
                } else {
                    self.error(
                        "E0201",
                        "Undefined symbol path",
                        format!("Symbol `{}` could not be resolved.", joined),
                        expr.span,
                        None,
                    );
                    Type::Error
                }
            }
            ExprKind::Binary { op, left, right } => {
                let lt = self.check_expr(left);
                let rt = self.check_expr(right);
                self.check_binary_types(*op, &lt, &rt, expr.span)
            }
            ExprKind::Unary { op, expr: inner } => {
                let it = self.check_expr(inner);
                let resolved = self.tctx.resolve(&it);
                match op {
                    UnaryOp::Neg => {
                        if matches!(resolved, Type::Integer | Type::Float | Type::Error | Type::TypeVar(_)) {
                            resolved
                        } else {
                            self.error(
                                "E0202",
                                "Invalid negation operand",
                                format!("Cannot negate value of type `{}`.", resolved),
                                expr.span,
                                None,
                            );
                            Type::Error
                        }
                    }
                    UnaryOp::Not => {
                        self.expect_type(&resolved, &Type::Boolean, inner.span, "`not` operand");
                        Type::Boolean
                    }
                }
            }
            ExprKind::IfExpr {
                cond,
                then_expr,
                else_expr,
            } => {
                let ct = self.check_expr(cond);
                self.expect_type(&ct, &Type::Boolean, cond.span, "`if` condition");
                let tt = self.check_expr(then_expr);
                let et = self.check_expr(else_expr);
                self.expect_type(&et, &tt, else_expr.span, "`if/else` branch")
            }
            ExprKind::Call { callee, args } => self.check_call(callee, args, expr.span),
            ExprKind::MethodCall {
                receiver,
                method,
                args,
            } => self.check_method_call(receiver, method, args, expr.span),
            ExprKind::FieldAccess { object, field } => {
                let ot = self.check_expr(object);
                let inner = self.deref_type(&ot);
                match inner {
                    Type::Set(_) => {
                        self.error(
                            "E0211",
                            "Unknown field",
                            format!("Type `Set` has no field `{}`.", field),
                            expr.span,
                            None,
                        );
                        Type::Error
                    }
                    Type::Record { name, type_args } => {
                        if let Some(rec) = self.records.get(&name).cloned() {
                            let subst: HashMap<String, Type> = rec
                                .type_params
                                .iter()
                                .zip(type_args.iter())
                                .map(|(p, a)| (p.clone(), a.clone()))
                                .collect();
                            if let Some((_, fty)) = rec.fields.iter().find(|(n, _)| n == field) {
                                fty.substitute(&subst)
                            } else {
                                self.error(
                                    "E0211",
                                    "Unknown field",
                                    format!("Record `{}` has no field `{}`.", name, field),
                                    expr.span,
                                    None,
                                );
                                Type::Error
                            }
                        } else {
                            Type::Error
                        }
                    }
                    Type::Tuple(elems) => {
                        if let Ok(idx) = field.parse::<usize>() {
                            if idx < elems.len() {
                                elems[idx].clone()
                            } else {
                                self.error(
                                    "E0211",
                                    "Tuple index out of bounds",
                                    format!("Tuple of length {} has no field `.{}`.", elems.len(), idx),
                                    expr.span,
                                    None,
                                );
                                Type::Error
                            }
                        } else {
                            self.error(
                                "E0211",
                                "Invalid tuple field",
                                format!("Expected numeric tuple index, found `.{}`.", field),
                                expr.span,
                                None,
                            );
                            Type::Error
                        }
                    }
                    Type::Error => Type::Error,
                    other => {
                        self.error(
                            "E0211",
                            "Invalid field access",
                            format!("Cannot access field `.{}` on type `{}`.", field, other),
                            expr.span,
                            None,
                        );
                        Type::Error
                    }
                }
            }
            ExprKind::Index { object, index } => {
                let ot = self.check_expr(object);
                let it = self.check_expr(index);
                match self.tctx.resolve(&ot) {
                    Type::List(elem) => {
                        self.expect_type(&it, &Type::Integer, index.span, "list index");
                        *elem
                    }
                    Type::Map(k, v) => {
                        self.expect_type(&it, &k, index.span, "map key");
                        *v
                    }
                    Type::String => {
                        self.expect_type(&it, &Type::Integer, index.span, "string index");
                        Type::Character
                    }
                    Type::Any => Type::Any,
                    Type::Error => Type::Error,
                    other => {
                        self.error(
                            "E0212",
                            "Type is not indexable",
                            format!("Cannot index into value of type `{}`.", other),
                            expr.span,
                            None,
                        );
                        Type::Error
                    }
                }
            }
            ExprKind::List(items) => {
                let elem_ty = self.tctx.fresh_var();
                let mut cur = elem_ty;
                for item in items {
                    let t = self.check_expr(item);
                    cur = self.expect_type(&t, &cur, item.span, "list element");
                }
                Type::List(Box::new(self.tctx.resolve(&cur)))
            }
            ExprKind::Map(pairs) => {
                let mut kt = self.tctx.fresh_var();
                let mut vt = self.tctx.fresh_var();
                for (k, v) in pairs {
                    let k_ty = self.check_expr(k);
                    let v_ty = self.check_expr(v);
                    kt = self.expect_type(&k_ty, &kt, k.span, "map key");
                    vt = self.expect_type(&v_ty, &vt, v.span, "map value");
                }
                Type::Map(
                    Box::new(self.tctx.resolve(&kt)),
                    Box::new(self.tctx.resolve(&vt)),
                )
            }
            ExprKind::Tuple(items) => {
                let types = items.iter().map(|i| self.check_expr(i)).collect();
                Type::Tuple(types)
            }
            ExprKind::RecordLit { name, fields } => {
                if let Some(rec) = self.records.get(name).cloned() {
                    let subst: HashMap<String, Type> = rec
                        .type_params
                        .iter()
                        .map(|tp| (tp.clone(), self.tctx.fresh_var()))
                        .collect();
                    let mut provided = HashSet::new();
                    for (fname, fexpr) in fields {
                        provided.insert(fname.clone());
                        let vty = self.check_expr(fexpr);
                        if let Some((_, expected)) = rec.fields.iter().find(|(n, _)| n == fname) {
                            let expected_sub = expected.substitute(&subst);
                            self.expect_type(&vty, &expected_sub, fexpr.span, "record field");
                        } else {
                            self.error(
                                "E0211",
                                "Unknown record field",
                                format!("Record `{}` has no field `{}`.", name, fname),
                                fexpr.span,
                                None,
                            );
                        }
                    }
                    for (rfield, _) in &rec.fields {
                        if !provided.contains(rfield) {
                            self.error(
                                "E0217",
                                "Missing record field",
                                format!("Missing required field `{}` in `{}` literal.", rfield, name),
                                expr.span,
                                None,
                            );
                        }
                    }
                    Type::Record {
                        name: name.clone(),
                        type_args: rec
                            .type_params
                            .iter()
                            .map(|tp| self.tctx.resolve(&subst[tp]))
                            .collect(),
                    }
                } else {
                    self.error(
                        "E0210",
                        "Undefined record type",
                        format!("Record `{}` is not defined.", name),
                        expr.span,
                        None,
                    );
                    Type::Error
                }
            }
            ExprKind::Range { start, end, .. } => {
                let st = self.check_expr(start);
                let en = self.check_expr(end);
                self.expect_type(&st, &Type::Integer, start.span, "range start");
                self.expect_type(&en, &Type::Integer, end.span, "range end");
                Type::List(Box::new(Type::Integer))
            }
            ExprKind::Lambda {
                params,
                return_type,
                body,
            } => self.check_lambda(params, return_type.as_ref(), body, None),
            ExprKind::Match { scrutinee, arms } => {
                let scr_ty = self.check_expr(scrutinee);
                let mut result_ty = self.tctx.fresh_var();
                if arms.is_empty() {
                    self.error(
                        "E0218",
                        "Empty `match` expression",
                        "`match` expression must contain at least one arm.",
                        expr.span,
                        None,
                    );
                    return Type::Error;
                }
                for arm in arms {
                    self.push_scope();
                    self.check_pattern(&arm.pattern, &scr_ty);
                    let arm_ty = self.check_expr(&arm.body);
                    result_ty = self.expect_type(&arm_ty, &result_ty, arm.span, "`match` arm");
                    self.pop_scope();
                }
                self.check_match_exhaustiveness(&scr_ty, arms, expr.span);
                self.tctx.resolve(&result_ty)
            }
            ExprKind::Block { stmts, tail } => {
                self.push_scope();
                for s in stmts {
                    self.check_stmt(s);
                }
                let ty = tail.as_ref().map(|e| self.check_expr(e)).unwrap_or(Type::Unit);
                self.pop_scope();
                ty
            }
            ExprKind::Borrow { expr: inner, mutable } => {
                let it = self.check_expr(inner);
                Type::Reference {
                    mutable: *mutable,
                    inner: Box::new(it),
                }
            }
            ExprKind::Move(inner) | ExprKind::Clone(inner) => self.check_expr(inner),
            ExprKind::Try(inner) => {
                let it = self.check_expr(inner);
                match self.tctx.resolve(&it) {
                    Type::Result(ok, _) => *ok,
                    Type::Option(some) => *some,
                    Type::Error => Type::Error,
                    other => {
                        self.error(
                            "E0219",
                            "Invalid `?` propagation target",
                            format!("Operator `?` expects `Result` or `Option`, found `{}`.", other),
                            expr.span,
                            None,
                        );
                        Type::Error
                    }
                }
            }
            ExprKind::Spawn(stmts) => {
                let prev_ret = self.current_return_type.clone();
                let task_ret = self.tctx.fresh_var();
                self.current_return_type = Some(task_ret.clone());
                self.push_scope();
                let mut last_ty = Type::Unit;
                for s in stmts {
                    self.check_stmt(s);
                    if let StmtKind::Return(Some(e)) | StmtKind::Yield(e) | StmtKind::Expr(e) = &s.kind {
                        last_ty = self.expr_types.get(&Self::span_key(e.span)).cloned().unwrap_or(Type::Unit);
                    }
                }
                self.pop_scope();
                self.current_return_type = prev_ret;
                let resolved_ret = match self.tctx.resolve(&task_ret) {
                    Type::TypeVar(_) => last_ty,
                    other => other,
                };
                Type::Task(Box::new(resolved_ret))
            }
            ExprKind::Await(inner) => {
                let it = self.check_expr(inner);
                match self.tctx.resolve(&it) {
                    Type::Task(res) => *res,
                    Type::Error => Type::Error,
                    other => {
                        self.error(
                            "E0220",
                            "Invalid `await` target",
                            format!("`await` expects `Task<T>`, found `{}`.", other),
                            expr.span,
                            None,
                        );
                        Type::Error
                    }
                }
            }
            ExprKind::Cast {
                expr: inner,
                target_type,
            } => {
                let src_ty = self.check_expr(inner);
                let tgt_ty = self.resolve_type_expr(target_type, &[]);
                let src_resolved = self.deref_type(&src_ty);
                let tgt_resolved = self.tctx.resolve(&tgt_ty);
                if !is_valid_cast(&src_resolved, &tgt_resolved) {
                    self.error(
                        "E0202",
                        "Invalid type cast",
                        format!("Cannot cast value of type `{}` to `{}`.", src_resolved, tgt_resolved),
                        expr.span,
                        Some("Supported casts target `Integer`, `Float`, `Boolean`, `Character`, or `String` from compatible types."),
                    );
                    Type::Error
                } else {
                    tgt_resolved
                }
            }
        };

        self.record_expr_type(expr.span, &ty);
        ty
    }

    fn check_pattern(&mut self, pat: &Pattern, scrutinee_ty: &Type) {
        let resolved = self.tctx.resolve(scrutinee_ty);
        match pat {
            Pattern::Wildcard(_) => {}
            Pattern::Ident(name, span) => {
                self.define_var(
                    name.clone(),
                    VarInfo {
                        ty: resolved,
                        mutable: false,
                        is_const: false,
                        decl_span: *span,
                    },
                );
            }
            Pattern::Literal(lit, span) => {
                let lit_ty = match lit {
                    Literal::Int(_) => Type::Integer,
                    Literal::Float(_) => Type::Float,
                    Literal::String(_) => Type::String,
                    Literal::Char(_) => Type::Character,
                    Literal::Bool(_) => Type::Boolean,
                    Literal::Nothing => Type::Unit,
                };
                self.expect_type(&lit_ty, &resolved, *span, "match literal pattern");
            }
            Pattern::Variant { path, bindings, span } => {
                let var_name = path.last().cloned().unwrap_or_default();
                let (choice_name, type_args) = if path.len() >= 2 {
                    (path[0].clone(), vec![])
                } else {
                    match &resolved {
                        Type::Choice { name, type_args } => (name.clone(), type_args.clone()),
                        Type::Option(t) => ("Option".to_string(), vec![(**t).clone()]),
                        Type::Result(o, e) => ("Result".to_string(), vec![(**o).clone(), (**e).clone()]),
                        _ => ("".to_string(), vec![]),
                    }
                };
                if let Some(choice) = self.choices.get(&choice_name).cloned() {
                    let subst: HashMap<String, Type> = choice
                        .type_params
                        .iter()
                        .zip(type_args.iter())
                        .map(|(p, a)| (p.clone(), a.clone()))
                        .collect();
                    if let Some(variant) = choice.variants.iter().find(|v| v.name == var_name) {
                        if variant.payload.len() != bindings.len() {
                            self.error(
                                "E0221",
                                "Pattern arity mismatch",
                                format!(
                                    "Variant `{}` expects {} binding(s), found {}.",
                                    var_name,
                                    variant.payload.len(),
                                    bindings.len()
                                ),
                                *span,
                                None,
                            );
                        } else {
                            for (b, pty) in bindings.iter().zip(variant.payload.iter()) {
                                let sub_pty = pty.substitute(&subst);
                                self.check_pattern(b, &sub_pty);
                            }
                        }
                    } else {
                        self.error(
                            "E0216",
                            "Unknown choice variant in pattern",
                            format!("Choice `{}` has no variant `{}`.", choice_name, var_name),
                            *span,
                            None,
                        );
                    }
                } else if resolved != Type::Error {
                    self.error(
                        "E0221",
                        "Invalid variant pattern",
                        format!("Cannot match variant `{}` against type `{}`.", var_name, resolved),
                        *span,
                        None,
                    );
                }
            }
        }
    }

    fn check_call(&mut self, callee: &Expr, args: &[Expr], span: Span) -> Type {
        let arg_types: Vec<Type> = args.iter().map(|a| self.check_expr(a)).collect();

        // Direct named function or path
        let direct_name = match &callee.kind {
            ExprKind::Ident(n) => Some(n.clone()),
            ExprKind::Path(p) => Some(p.join("::")),
            _ => None,
        };

        if let Some(fname) = direct_name
            && let Some(sig) = self.functions.get(&fname).cloned() {
                // Capability enforcement!
                if let Some(cap) = sig.required_cap
                    && !self.declared_capabilities.contains(&cap) {
                        self.error(
                            "E0401",
                            "Capability violation",
                            format!(
                                "Calling `{}` requires capability `{}` which has not been declared.",
                                fname,
                                cap.canonical_name()
                            ),
                            span,
                            Some(&format!(
                                "Add `Require capability {}.` at the top of the program if this access is intended.",
                                cap.canonical_name()
                            )),
                        );
                    }

                if sig.params.len() != arg_types.len() {
                    self.error(
                        "E0208",
                        "Wrong number of arguments",
                        format!(
                            "Function `{}` expects {} argument(s), but {} were supplied.",
                            fname,
                            sig.params.len(),
                            arg_types.len()
                        ),
                        span,
                        None,
                    );
                    return sig.ret;
                }

                let mut subst: HashMap<String, Type> = sig
                    .type_params
                    .iter()
                    .map(|tp| (tp.clone(), self.tctx.fresh_var()))
                    .collect();
                for ((_, param_mode, expected), (arg_expr, arg_ty)) in
                    sig.params.iter().zip(args.iter().zip(arg_types.iter()))
                {
                    let resolved_arg = self.tctx.resolve(arg_ty);
                    let effective_arg = match (param_mode, &resolved_arg) {
                        (
                            OwnershipMode::Borrow,
                            Type::Reference { inner, .. },
                        ) if !matches!(expected, Type::Reference { .. }) => inner.as_ref().clone(),
                        (
                            OwnershipMode::BorrowMut,
                            Type::Reference {
                                mutable: true,
                                inner,
                            },
                        ) if !matches!(expected, Type::Reference { .. }) => inner.as_ref().clone(),
                        _ => resolved_arg,
                    };
                    let exp_sub = expected.substitute(&subst);
                    let unified = self.expect_type(
                        &effective_arg,
                        &exp_sub,
                        arg_expr.span,
                        &format!("argument to `{}`", fname),
                    );
                    if let Type::GenericParam(gp) = expected {
                        subst.insert(gp.clone(), unified);
                    }
                }
                // Handle special polymorphic builtins accurately
                return match fname.as_str() {
                    "Some" | "Option::Some" if !arg_types.is_empty() => {
                        Type::Option(Box::new(self.tctx.resolve(&arg_types[0])))
                    }
                    "Ok" | "Result::Ok" if !arg_types.is_empty() => {
                        Type::Result(Box::new(self.tctx.resolve(&arg_types[0])), Box::new(self.tctx.fresh_var()))
                    }
                    "Err" | "Result::Err" if !arg_types.is_empty() => {
                        Type::Result(Box::new(self.tctx.fresh_var()), Box::new(self.tctx.resolve(&arg_types[0])))
                    }
                    "collections::sort" | "collections::reverse" if !arg_types.is_empty() => {
                        self.tctx.resolve(&arg_types[0])
                    }
                    "join" => match self.tctx.resolve(&arg_types[0]) {
                        Type::Task(inner) => *inner,
                        _ => Type::Any,
                    },
                    _ => self.tctx.resolve(&sig.ret.substitute(&subst)),
                };
            }

        // Fallback: call via function-typed variable/closure
        let callee_ty = self.check_expr(callee);
        match self.tctx.resolve(&callee_ty) {
            Type::Function { params, ret } => {
                if params.len() != arg_types.len() {
                    self.error(
                        "E0208",
                        "Wrong number of arguments",
                        format!(
                            "Function value expects {} argument(s), got {}.",
                            params.len(),
                            arg_types.len()
                        ),
                        span,
                        None,
                    );
                    return *ret;
                }
                for (exp, (aexpr, aty)) in params.iter().zip(args.iter().zip(arg_types.iter())) {
                    self.expect_type(aty, exp, aexpr.span, "function argument");
                }
                *ret
            }
            Type::Error => Type::Error,
            other => {
                self.error(
                    "E0209",
                    "Uncallable expression",
                    format!("Expression of type `{}` cannot be called as a function.", other),
                    callee.span,
                    None,
                );
                Type::Error
            }
        }
    }

    fn check_lambda(
        &mut self,
        params: &[Param],
        return_type: Option<&TypeExpr>,
        body: &Expr,
        param_hints: Option<&[Type]>,
    ) -> Type {
        self.lambda_counter += 1;
        let prev_ret = self.current_return_type.clone();
        let mut p_types = Vec::new();
        self.push_scope();
        for (i, p) in params.iter().enumerate() {
            let pt = p
                .ty
                .as_ref()
                .map(|t| self.resolve_type_expr(t, &[]))
                .unwrap_or_else(|| {
                    param_hints
                        .and_then(|hs| hs.get(i))
                        .cloned()
                        .unwrap_or_else(|| self.tctx.fresh_var())
                });
            p_types.push(pt.clone());
            self.define_var(
                p.name.clone(),
                VarInfo {
                    ty: pt,
                    mutable: false,
                    is_const: false,
                    decl_span: p.span,
                },
            );
        }
        let expected_ret = return_type.map(|t| self.resolve_type_expr(t, &[]));
        self.current_return_type = expected_ret.clone();
        let body_ty = self.check_expr(body);
        self.pop_scope();
        self.current_return_type = prev_ret;
        let final_ret = if let Some(exp) = expected_ret {
            self.expect_type(&body_ty, &exp, body.span, "lambda body")
        } else {
            body_ty
        };
        Type::Function {
            params: p_types.into_iter().map(|t| self.tctx.resolve(&t)).collect(),
            ret: Box::new(self.tctx.resolve(&final_ret)),
        }
    }

    fn expect_method_arity(
        &mut self,
        type_name: &str,
        method: &str,
        expected: usize,
        actual: usize,
        span: Span,
    ) -> bool {
        if expected != actual {
            self.error(
                "E0208",
                "Wrong number of method arguments",
                format!(
                    "Method `{}.{}` expects {} argument(s), got {}.",
                    type_name, method, expected, actual
                ),
                span,
                None,
            );
            false
        } else {
            true
        }
    }

    fn check_method_call(
        &mut self,
        receiver: &Expr,
        method: &str,
        args: &[Expr],
        span: Span,
    ) -> Type {
        let recv_ty = self.check_expr(receiver);
        let inner = self.deref_type(&recv_ty);

        let lambda_hint: Option<Vec<Type>> = match (&inner, method) {
            (Type::List(elem), "map" | "filter") => Some(vec![(**elem).clone()]),
            (Type::Option(elem), "map" | "and_then") => Some(vec![(**elem).clone()]),
            (Type::Result(ok, _), "map" | "and_then") => Some(vec![(**ok).clone()]),
            (Type::Result(_, err), "map_err") => Some(vec![(**err).clone()]),
            _ => None,
        };

        let arg_types: Vec<Type> = args
            .iter()
            .enumerate()
            .map(|(i, a)| {
                if i == 0
                    && let (Some(hints), ExprKind::Lambda { params, return_type, body }) =
                        (&lambda_hint, &a.kind)
                    {
                        let ty = self.check_lambda(params, return_type.as_ref(), body, Some(hints));
                        self.record_expr_type(a.span, &ty);
                        return ty;
                    }
                self.check_expr(a)
            })
            .collect();

        if let Type::Record { name, type_args } | Type::Choice { name, type_args } = &inner
            && let Some(sig) = self.methods.get(&(name.clone(), method.to_string())).cloned() {
                let owner_tp: Vec<String> = self
                    .records
                    .get(name)
                    .map(|r| r.type_params.clone())
                    .or_else(|| self.choices.get(name).map(|c| c.type_params.clone()))
                    .unwrap_or_default();
                let mut subst: HashMap<String, Type> = owner_tp
                    .iter()
                    .zip(type_args.iter())
                    .map(|(p, a)| (p.clone(), a.clone()))
                    .collect();
                for tp in &sig.type_params {
                    subst.entry(tp.clone()).or_insert_with(|| self.tctx.fresh_var());
                }

                // First param `self` is implicit
                let explicit_params: Vec<_> = sig
                    .params
                    .iter()
                    .filter(|(n, _, _)| n != "self")
                    .collect();
                if explicit_params.len() != arg_types.len() {
                    self.error(
                        "E0208",
                        "Wrong number of method arguments",
                        format!(
                            "Method `{}.{}` expects {} argument(s), got {}.",
                            name,
                            method,
                            explicit_params.len(),
                            arg_types.len()
                        ),
                        span,
                        None,
                    );
                    return self.tctx.resolve(&sig.ret.substitute(&subst));
                }
                for ((_, param_mode, exp), (aexpr, aty)) in
                    explicit_params.iter().zip(args.iter().zip(arg_types.iter()))
                {
                    let resolved_arg = self.tctx.resolve(aty);
                    let exp_sub = exp.substitute(&subst);
                    let effective_arg = match (param_mode, &resolved_arg) {
                        (OwnershipMode::Borrow, Type::Reference { inner, .. })
                            if !matches!(exp_sub, Type::Reference { .. }) =>
                        {
                            inner.as_ref().clone()
                        }
                        (OwnershipMode::BorrowMut, Type::Reference { mutable: true, inner })
                            if !matches!(exp_sub, Type::Reference { .. }) =>
                        {
                            inner.as_ref().clone()
                        }
                        _ => resolved_arg,
                    };
                    let unified =
                        self.expect_type(&effective_arg, &exp_sub, aexpr.span, "method argument");
                    if let Type::GenericParam(gp) = exp {
                        subst.insert(gp.clone(), unified);
                    }
                }
                return self.tctx.resolve(&sig.ret.substitute(&subst));
            }

        match inner {
            Type::Set(elem) => {
                match method {
                    "insert" | "contains" | "remove" => {
                        if self.expect_method_arity("Set", method, 1, arg_types.len(), span) {
                            self.expect_type(
                                &arg_types[0],
                                &elem,
                                args[0].span,
                                &format!("`Set.{}` element", method),
                            );
                        }
                        Type::Boolean
                    }
                    "len" => {
                        self.expect_method_arity("Set", method, 0, arg_types.len(), span);
                        Type::Integer
                    }
                    "is_empty" => {
                        self.expect_method_arity("Set", method, 0, arg_types.len(), span);
                        Type::Boolean
                    }
                    "to_list" => {
                        self.expect_method_arity("Set", method, 0, arg_types.len(), span);
                        Type::List(Box::new(self.tctx.resolve(&elem)))
                    }
                    _ => {
                        self.error("E0211", "Unknown Set method", format!("`Set` has no method `{}`.", method), span, None);
                        Type::Error
                    }
                }
            }
            Type::String => match method {
                "len" => {
                    self.expect_method_arity("String", method, 0, arg_types.len(), span);
                    Type::Integer
                }
                "uppercase" | "upper" | "lowercase" | "lower" | "trim" => {
                    self.expect_method_arity("String", method, 0, arg_types.len(), span);
                    Type::String
                }
                "lines" => {
                    self.expect_method_arity("String", method, 0, arg_types.len(), span);
                    Type::List(Box::new(Type::String))
                }
                "contains" | "starts_with" | "ends_with" => {
                    if self.expect_method_arity("String", method, 1, arg_types.len(), span) {
                        self.expect_type(&arg_types[0], &Type::String, args[0].span, "string argument");
                    }
                    Type::Boolean
                }
                "split" => {
                    if self.expect_method_arity("String", method, 1, arg_types.len(), span) {
                        self.expect_type(&arg_types[0], &Type::String, args[0].span, "split separator");
                    }
                    Type::List(Box::new(Type::String))
                }
                "replace" => {
                    if self.expect_method_arity("String", method, 2, arg_types.len(), span) {
                        self.expect_type(&arg_types[0], &Type::String, args[0].span, "replace pattern");
                        self.expect_type(&arg_types[1], &Type::String, args[1].span, "replace value");
                    }
                    Type::String
                }
                "repeat" => {
                    if self.expect_method_arity("String", method, 1, arg_types.len(), span) {
                        self.expect_type(&arg_types[0], &Type::Integer, args[0].span, "repeat count");
                    }
                    Type::String
                }
                "pad_left" | "pad_right" => {
                    if self.expect_method_arity("String", method, 2, arg_types.len(), span) {
                        self.expect_type(&arg_types[0], &Type::Integer, args[0].span, "pad width");
                        self.expect_type(&arg_types[1], &Type::String, args[1].span, "pad string");
                    }
                    Type::String
                }
                "index_of" => {
                    if self.expect_method_arity("String", method, 1, arg_types.len(), span) {
                        self.expect_type(&arg_types[0], &Type::String, args[0].span, "search substring");
                    }
                    Type::Option(Box::new(Type::Integer))
                }
                _ => {
                    self.error("E0211", "Unknown String method", format!("`String` has no method `{}`.", method), span, None);
                    Type::Error
                }
            },
            Type::List(elem) => match method {
                "len" => Type::Integer,
                "is_empty" => Type::Boolean,
                "push" => {
                    if let Some(arg) = arg_types.first() {
                        self.expect_type(arg, &elem, args[0].span, "`push` element");
                    }
                    Type::Unit
                }
                "pop" => Type::Option(elem),
                "contains" => Type::Boolean,
                "reverse" | "sort" => Type::List(elem),
                "join" => Type::String,
                "map" => {
                    let out_ty = self.tctx.fresh_var();
                    if self.expect_method_arity("List", method, 1, arg_types.len(), span) {
                        let expected_fn = Type::Function {
                            params: vec![*elem],
                            ret: Box::new(out_ty.clone()),
                        };
                        self.expect_type(&arg_types[0], &expected_fn, args[0].span, "`List.map` callback");
                    }
                    Type::List(Box::new(self.tctx.resolve(&out_ty)))
                }
                "filter" => {
                    if self.expect_method_arity("List", method, 1, arg_types.len(), span) {
                        let expected_fn = Type::Function {
                            params: vec![(*elem).clone()],
                            ret: Box::new(Type::Boolean),
                        };
                        self.expect_type(&arg_types[0], &expected_fn, args[0].span, "`List.filter` predicate");
                    }
                    Type::List(elem)
                }
                _ => {
                    self.error("E0211", "Unknown List method", format!("`List` has no method `{}`.", method), span, None);
                    Type::Error
                }
            },
            Type::Map(k, v) => match method {
                "len" => {
                    self.expect_method_arity("Map", method, 0, arg_types.len(), span);
                    Type::Integer
                }
                "is_empty" => {
                    self.expect_method_arity("Map", method, 0, arg_types.len(), span);
                    Type::Boolean
                }
                "contains_key" => {
                    if self.expect_method_arity("Map", method, 1, arg_types.len(), span) {
                        self.expect_type(&arg_types[0], &k, args[0].span, "map key");
                    }
                    Type::Boolean
                }
                "get" | "remove" => {
                    if self.expect_method_arity("Map", method, 1, arg_types.len(), span) {
                        self.expect_type(&arg_types[0], &k, args[0].span, "map key");
                    }
                    Type::Option(v)
                }
                "insert" => {
                    if self.expect_method_arity("Map", method, 2, arg_types.len(), span) {
                        self.expect_type(&arg_types[0], &k, args[0].span, "map key");
                        self.expect_type(&arg_types[1], &v, args[1].span, "map value");
                    }
                    Type::Unit
                }
                "keys" => {
                    self.expect_method_arity("Map", method, 0, arg_types.len(), span);
                    Type::List(k)
                }
                "values" => {
                    self.expect_method_arity("Map", method, 0, arg_types.len(), span);
                    Type::List(v)
                }
                "entries" => {
                    self.expect_method_arity("Map", method, 0, arg_types.len(), span);
                    Type::List(Box::new(Type::Tuple(vec![*k, *v])))
                }
                _ => {
                    self.error("E0211", "Unknown Map method", format!("`Map` has no method `{}`.", method), span, None);
                    Type::Error
                }
            },
            Type::Channel(elem) => match method {
                "send" => {
                    if let Some(arg) = arg_types.first() {
                        self.expect_type(arg, &elem, args[0].span, "channel send");
                    }
                    Type::Unit
                }
                "recv" => *elem,
                _ => {
                    self.error("E0211", "Unknown Channel method", format!("`Channel` has no method `{}`.", method), span, None);
                    Type::Error
                }
            },
            Type::Option(inner) => match method {
                "is_some" | "is_none" => {
                    self.expect_method_arity("Option", method, 0, arg_types.len(), span);
                    Type::Boolean
                }
                "unwrap" => {
                    self.expect_method_arity("Option", method, 0, arg_types.len(), span);
                    *inner
                }
                "unwrap_or" => {
                    if self.expect_method_arity("Option", method, 1, arg_types.len(), span) {
                        let res = self.expect_type(&arg_types[0], &inner, args[0].span, "unwrap_or default");
                        if *inner == Type::Any {
                            return res;
                        }
                    }
                    *inner
                }
                "map" => {
                    let out_ty = self.tctx.fresh_var();
                    if self.expect_method_arity("Option", method, 1, arg_types.len(), span) {
                        let expected_fn = Type::Function {
                            params: vec![*inner],
                            ret: Box::new(out_ty.clone()),
                        };
                        self.expect_type(&arg_types[0], &expected_fn, args[0].span, "`Option.map` callback");
                    }
                    Type::Option(Box::new(self.tctx.resolve(&out_ty)))
                }
                "and_then" => {
                    let out_inner = self.tctx.fresh_var();
                    if self.expect_method_arity("Option", method, 1, arg_types.len(), span) {
                        let expected_fn = Type::Function {
                            params: vec![*inner],
                            ret: Box::new(Type::Option(Box::new(out_inner.clone()))),
                        };
                        self.expect_type(&arg_types[0], &expected_fn, args[0].span, "`Option.and_then` callback");
                    }
                    Type::Option(Box::new(self.tctx.resolve(&out_inner)))
                }
                _ => {
                    self.error("E0211", "Unknown Option method", format!("`Option` has no method `{}`.", method), span, None);
                    Type::Error
                }
            },
            Type::Result(ok, err) => match method {
                "is_ok" | "is_err" => {
                    self.expect_method_arity("Result", method, 0, arg_types.len(), span);
                    Type::Boolean
                }
                "unwrap" => {
                    self.expect_method_arity("Result", method, 0, arg_types.len(), span);
                    *ok
                }
                "unwrap_or" => {
                    if self.expect_method_arity("Result", method, 1, arg_types.len(), span) {
                        let res = self.expect_type(&arg_types[0], &ok, args[0].span, "unwrap_or default");
                        if *ok == Type::Any {
                            return res;
                        }
                    }
                    *ok
                }
                "map" => {
                    let out_ok = self.tctx.fresh_var();
                    if self.expect_method_arity("Result", method, 1, arg_types.len(), span) {
                        let expected_fn = Type::Function {
                            params: vec![*ok],
                            ret: Box::new(out_ok.clone()),
                        };
                        self.expect_type(&arg_types[0], &expected_fn, args[0].span, "`Result.map` callback");
                    }
                    Type::Result(Box::new(self.tctx.resolve(&out_ok)), err)
                }
                "map_err" => {
                    let out_err = self.tctx.fresh_var();
                    if self.expect_method_arity("Result", method, 1, arg_types.len(), span) {
                        let expected_fn = Type::Function {
                            params: vec![*err],
                            ret: Box::new(out_err.clone()),
                        };
                        self.expect_type(&arg_types[0], &expected_fn, args[0].span, "`Result.map_err` callback");
                    }
                    Type::Result(ok, Box::new(self.tctx.resolve(&out_err)))
                }
                "and_then" => {
                    let out_ok = self.tctx.fresh_var();
                    if self.expect_method_arity("Result", method, 1, arg_types.len(), span) {
                        let expected_fn = Type::Function {
                            params: vec![*ok],
                            ret: Box::new(Type::Result(Box::new(out_ok.clone()), err.clone())),
                        };
                        self.expect_type(&arg_types[0], &expected_fn, args[0].span, "`Result.and_then` callback");
                    }
                    Type::Result(Box::new(self.tctx.resolve(&out_ok)), err)
                }
                _ => {
                    self.error("E0211", "Unknown Result method", format!("`Result` has no method `{}`.", method), span, None);
                    Type::Error
                }
            },
            Type::Error => Type::Error,
            other => {
                self.error(
                    "E0211",
                    "Unknown method",
                    format!("Type `{}` has no method named `{}`.", other, method),
                    span,
                    None,
                );
                Type::Error
            }
        }
    }

    fn check_binary_types(&mut self, op: BinaryOp, left: &Type, right: &Type, span: Span) -> Type {
        let l = self.tctx.resolve(left);
        let r = self.tctx.resolve(right);
        if l == Type::Error || r == Type::Error {
            return Type::Error;
        }
        match op {
            BinaryOp::Add => {
                if l == Type::String && r == Type::String {
                    return Type::String;
                }
                if l == Type::Integer && r == Type::Integer {
                    return Type::Integer;
                }
                if l == Type::Float && r == Type::Float {
                    return Type::Float;
                }
                if matches!(l, Type::TypeVar(_)) || matches!(r, Type::TypeVar(_)) || l == Type::Any || r == Type::Any {
                    return self.expect_type(&l, &r, span, "`+`");
                }
                self.error(
                    "E0202",
                    "Incompatible operand types",
                    format!("Cannot add `{}` and `{}`.", l, r),
                    span,
                    Some("Ensure both operands have the same numeric or String type (use `as Float` or `to_string(...)` to convert explicitly)."),
                );
                Type::Error
            }
            BinaryOp::Sub | BinaryOp::Mul | BinaryOp::Div | BinaryOp::Mod | BinaryOp::Pow => {
                if l == Type::Integer && r == Type::Integer {
                    return Type::Integer;
                }
                if l == Type::Float && r == Type::Float {
                    return Type::Float;
                }
                if matches!(l, Type::TypeVar(_)) || matches!(r, Type::TypeVar(_)) || l == Type::Any || r == Type::Any {
                    return self.expect_type(&l, &r, span, "arithmetic operation");
                }
                self.error(
                    "E0202",
                    "Incompatible arithmetic operand types",
                    format!("Cannot apply `{}` to `{}` and `{}`.", op.symbol(), l, r),
                    span,
                    Some("Arithmetic operators require two matching `Integer` or two matching `Float` operands."),
                );
                Type::Error
            }
            BinaryOp::Eq | BinaryOp::NotEq => {
                let _ = self.expect_type(&l, &r, span, "equality comparison");
                Type::Boolean
            }
            BinaryOp::Lt | BinaryOp::LtEq | BinaryOp::Gt | BinaryOp::GtEq => {
                let unified = self.expect_type(&l, &r, span, "ordering comparison");
                if !matches!(
                    unified,
                    Type::Integer | Type::Float | Type::Character | Type::String | Type::Error | Type::TypeVar(_) | Type::Any
                ) {
                    self.error(
                        "E0202",
                        "Unorderable type",
                        format!("Type `{}` cannot be ordered with `{}`.", unified, op.symbol()),
                        span,
                        None,
                    );
                }
                Type::Boolean
            }
            BinaryOp::And | BinaryOp::Or => {
                self.expect_type(&l, &Type::Boolean, span, "logical operator");
                self.expect_type(&r, &Type::Boolean, span, "logical operator");
                Type::Boolean
            }
        }
    }

    fn expect_type(&mut self, actual: &Type, expected: &Type, span: Span, context: &str) -> Type {
        match self.tctx.unify(actual, expected) {
            Ok(t) => t,
            Err((a, e)) => {
                self.error(
                    "E0202",
                    "Type mismatch",
                    format!("Type mismatch in {}: expected `{}`, found `{}`.", context, e, a),
                    span,
                    None,
                );
                Type::Error
            }
        }
    }

    fn check_match_exhaustiveness(&mut self, scr_ty: &Type, arms: &[MatchArm], span: Span) {
        let pats: Vec<&Pattern> = arms.iter().map(|a| &a.pattern).collect();
        if let Err(missing) = self.patterns_cover_type(scr_ty, &pats) {
            let resolved = self.deref_type(scr_ty);
            self.error(
                "E0222",
                "Non-exhaustive `match` expression",
                format!(
                    "`match` on type `{}` does not cover all cases: missing {}.",
                    resolved, missing
                ),
                span,
                Some("Add arms for every variant/value or add a wildcard `_` catch-all arm."),
            );
        }
    }

    fn patterns_cover_type(&self, ty: &Type, pats: &[&Pattern]) -> Result<(), String> {
        if pats.iter().any(|p| is_irrefutable_pattern(p)) {
            return Ok(());
        }
        let resolved = self.deref_type(ty);
        match &resolved {
            Type::Error | Type::TypeVar(_) | Type::Any | Type::GenericParam(_) => Ok(()),
            Type::Unit => {
                if pats
                    .iter()
                    .any(|p| matches!(p, Pattern::Literal(Literal::Nothing, _)))
                {
                    Ok(())
                } else {
                    Err("`nothing` or `_`".to_string())
                }
            }
            Type::Boolean => {
                let has_true = pats
                    .iter()
                    .any(|p| matches!(p, Pattern::Literal(Literal::Bool(true), _)));
                let has_false = pats
                    .iter()
                    .any(|p| matches!(p, Pattern::Literal(Literal::Bool(false), _)));
                match (has_true, has_false) {
                    (true, true) => Ok(()),
                    (false, true) => Err("`true`".to_string()),
                    (true, false) => Err("`false`".to_string()),
                    (false, false) => Err("`true`, `false`".to_string()),
                }
            }
            Type::Choice { name, type_args } => {
                self.choice_patterns_cover(name, type_args, pats)
            }
            Type::Option(inner) => self.choice_patterns_cover("Option", &[(**inner).clone()], pats),
            Type::Result(ok, err) => {
                self.choice_patterns_cover("Result", &[(**ok).clone(), (**err).clone()], pats)
            }
            _ => Err("a wildcard `_` or catch-all binding arm".to_string()),
        }
    }

    fn choice_patterns_cover(
        &self,
        choice_name: &str,
        type_args: &[Type],
        pats: &[&Pattern],
    ) -> Result<(), String> {
        let Some(choice) = self.choices.get(choice_name) else {
            return Ok(());
        };
        let subst: HashMap<String, Type> = choice
            .type_params
            .iter()
            .zip(type_args.iter())
            .map(|(p, a)| (p.clone(), a.clone()))
            .collect();
        let mut missing = Vec::new();
        for variant in &choice.variants {
            let matching_bindings: Vec<&[Pattern]> = pats
                .iter()
                .filter_map(|p| match p {
                    Pattern::Variant { path, bindings, .. }
                        if path.last().is_some_and(|n| n == &variant.name)
                            && bindings.len() == variant.payload.len() =>
                    {
                        Some(bindings.as_slice())
                    }
                    _ => None,
                })
                .collect();
            if matching_bindings.is_empty() {
                missing.push(variant.name.clone());
            } else if variant.payload.is_empty()
                || matching_bindings
                    .iter()
                    .any(|bs| bs.iter().all(is_irrefutable_pattern))
            {
                continue;
            } else if variant.payload.len() == 1 {
                let sub_ty = variant.payload[0].substitute(&subst);
                let sub_pats: Vec<&Pattern> = matching_bindings.iter().map(|bs| &bs[0]).collect();
                if let Err(sub_missing) = self.patterns_cover_type(&sub_ty, &sub_pats) {
                    missing.push(format!("{}({})", variant.name, sub_missing));
                }
            } else {
                missing.push(format!("{}(...)", variant.name));
            }
        }
        if missing.is_empty() {
            Ok(())
        } else {
            Err(missing.join(", "))
        }
    }

    fn deref_type(&self, ty: &Type) -> Type {
        match self.tctx.resolve(ty) {
            Type::Reference { inner, .. } => self.deref_type(&inner),
            other => other,
        }
    }
}

fn is_irrefutable_pattern(pat: &Pattern) -> bool {
    matches!(pat, Pattern::Wildcard(_) | Pattern::Ident(_, _))
}

fn is_valid_cast(src: &Type, target: &Type) -> bool {
    if src == target {
        return true;
    }
    let unknown_src = matches!(
        src,
        Type::Error | Type::TypeVar(_) | Type::Any | Type::GenericParam(_)
    );
    let unknown_tgt = matches!(
        target,
        Type::Error | Type::TypeVar(_) | Type::Any | Type::GenericParam(_)
    );
    if unknown_tgt {
        return true;
    }
    if unknown_src {
        return matches!(
            target,
            Type::Integer | Type::Float | Type::Boolean | Type::Character | Type::String
        );
    }
    match target {
        Type::String => true,
        Type::Integer => matches!(
            src,
            Type::Integer | Type::Float | Type::Boolean | Type::Character | Type::String
        ),
        Type::Float => matches!(src, Type::Float | Type::Integer | Type::String),
        Type::Boolean => matches!(src, Type::Boolean | Type::Integer),
        Type::Character => matches!(src, Type::Character | Type::Integer),
        _ => false,
    }
}

fn is_reserved_builtin_type_name(name: &str) -> bool {
    matches!(
        name,
        "Integer"
            | "Float"
            | "Boolean"
            | "Character"
            | "String"
            | "Unit"
            | "List"
            | "Map"
            | "Set"
            | "Option"
            | "Result"
            | "Task"
            | "Channel"
            | "Any"
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use syle_diagnostics::SourceMap;
    use syle_lexer::tokenize;
    use syle_parser::parse;

    fn check_src(src: &str) -> CheckedProgram {
        let mut sm = SourceMap::new();
        let fid = sm.add_file("test.syl", src);
        let (toks, _) = tokenize(fid, src);
        let parsed = parse(&toks);
        assert!(parsed.diagnostics.is_empty(), "{:?}", parsed.diagnostics);
        analyze(&parsed.program)
    }

    #[test]
    fn infers_types_for_spec_examples() {
        let checked = check_src("age = 19.\nprice = 99.50.\nname = \"Syle\".\n");
        assert!(checked.diagnostics.is_empty());
    }

    #[test]
    fn catches_undefined_variable() {
        let checked = check_src("price = 10.\ntotal = price * quantity.\n");
        assert_eq!(checked.diagnostics[0].code, "E0201");
        assert!(checked.diagnostics[0].message.contains("quantity"));
    }

    #[test]
    fn enforces_capability_security() {
        let bad = check_src("data = fs::read_file(\"secret.txt\").\n");
        assert_eq!(bad.diagnostics[0].code, "E0401");

        let good = check_src("Require capability FileRead.\ndata = fs::read_file(\"secret.txt\").\n");
        assert!(good.diagnostics.is_empty());
    }

    #[test]
    fn typechecks_set_map_text_and_combinators() {
        let src = "\
Let mutable s: Set<Integer> be Set::new().
let _a = s.insert(10).
let _b = s.contains(10).
let _c = s.remove(10).
let _l = s.len().
let _e = s.is_empty().
let _xs = s.to_list().
let s2 = collections::set_new().
let u = collections::union(s, s2).
let inter = collections::intersection(s, s2).
For each item in inter do:
    Yield item.
End.

Let mutable m be {\"a\": 1}.
let _r = m.remove(\"a\").
let _me = m.is_empty().
let _ents = m.entries().

let p1 = text::pad_left(\"7\", 3, \"0\").
let p2 = text::pad_right(\"7\", 3, \"0\").
let rep = \"ha\".repeat(3).
let ls = \"a\\nb\".lines().
let idx = text::index_of(\"hello\", \"ll\").

let o1 = Some(\"hello\").map(|x| x.len()).
let o2 = o1.and_then(|n| if n > 0 then Some(n) else None).
let o3 = o2.unwrap().

let r1: Result<Integer, Integer> = Err(404).
let r2 = r1.map(|x| x + 1).map_err(|e| to_string(e)).
let r3 = r2.and_then(|x| Ok(x * 2)).
let _v = r3.unwrap_or(0).
";
        let checked = check_src(src);
        assert!(checked.diagnostics.is_empty(), "{:?}", checked.diagnostics);

        let bad_set = check_src("Let mutable s: Set<Integer> be Set::new().\nlet _ = s.insert(\"bad\").\n");
        assert_eq!(bad_set.diagnostics[0].code, "E0202");

        let bad_and_then = check_src("let _ = Some(1).and_then(|x| x + 1).\n");
        assert_eq!(bad_and_then.diagnostics[0].code, "E0202");

        let bad_redecl = check_src("Define record List with x: Integer End.\n");
        assert_eq!(bad_redecl.diagnostics[0].code, "E0210");
    }

    #[test]
    fn enforces_cast_validity_match_exhaustiveness_and_generic_impl() {
        // Invalid casts -> E0202
        let bad_cast_list = check_src("x = 10 as List<Integer>.\n");
        assert_eq!(bad_cast_list.diagnostics[0].code, "E0202");

        let bad_cast_bool = check_src("x = \"hello\" as Boolean.\n");
        assert_eq!(bad_cast_bool.diagnostics[0].code, "E0202");

        // Valid casts pass
        let ok_casts = check_src(
            "a = 10 as Float.\nb = '9' as Integer.\nc = 1 as Boolean.\nd = 42 as String.\n",
        );
        assert!(ok_casts.diagnostics.is_empty(), "{:?}", ok_casts.diagnostics);

        // Non-exhaustive Option -> E0222
        let bad_opt = check_src(
            "x = Some(10).\n\
             y = match x { Some(v) => v }.\n",
        );
        assert_eq!(bad_opt.diagnostics[0].code, "E0222");

        // Non-exhaustive Boolean -> E0222
        let bad_bool = check_src("b = true.\ny = match b { true => 1 }.\n");
        assert_eq!(bad_bool.diagnostics[0].code, "E0222");

        // Non-exhaustive user Choice -> E0222
        let bad_choice = check_src(
            "Define choice Color with Red, Green, Blue End.\n\
             c = Color::Red.\n\
             n = match c { Red => 1, Green => 2 }.\n",
        );
        assert_eq!(bad_choice.diagnostics[0].code, "E0222");

        // Non-exhaustive Integer without wildcard -> E0222
        let bad_int = check_src("n = match 5 { 1 => 10, 2 => 20 }.\n");
        assert_eq!(bad_int.diagnostics[0].code, "E0222");

        // Exhaustive Choice & nested Option<Boolean> pass
        let ok_nested = check_src(
            "o = Some(true).\n\
             n = match o { Some(true) => 1, Some(false) => 0, None => -1 }.\n",
        );
        assert!(ok_nested.diagnostics.is_empty(), "{:?}", ok_nested.diagnostics);

        // Generic impl block substitutes record type args cleanly
        let ok_gen_impl = check_src(
            "Define record Box<T> with value: T End.\n\
             impl Box { fn get(self) -> T { return self.value. } }\n\
             b = Box { value: 42 }.\n\
             let v: Integer = b.get().\n",
        );
        assert!(ok_gen_impl.diagnostics.is_empty(), "{:?}", ok_gen_impl.diagnostics);

        let bad_gen_impl = check_src(
            "Define record Box<T> with value: T End.\n\
             impl Box { fn get(self) -> T { return self.value. } }\n\
             b = Box { value: 42 }.\n\
             let v: String = b.get().\n",
        );
        assert_eq!(bad_gen_impl.diagnostics[0].code, "E0202");
    }
}
