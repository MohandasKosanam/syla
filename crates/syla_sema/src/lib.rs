//! Semantic analysis, deterministic type inference, scope resolution, and capability checking.

use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;
use syla_ast::*;
use syla_diagnostics::{Diagnostic, Span};
use syla_types::{Capability, ChoiceDef, ChoiceVariantDef, RecordDef, Type, TypeCtx};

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

/// Resolved trait metadata stored in semantic analysis.
#[derive(Debug, Clone)]
pub struct TraitDef {
    pub name: String,
    pub type_params: Vec<String>,
    pub generic_bounds: GenericBounds,
    pub methods: HashMap<String, FnSig>,
    pub default_bodies: HashMap<String, Vec<Stmt>>,
    pub span: Span,
}

/// A generic trait implementation `impl<T, ...> Trait<Args> for Target<Args>`.
/// The concrete trait identity is produced by unifying `target_args` against
/// the receiver's type arguments and substituting into `trait_args`.
#[derive(Debug, Clone)]
pub struct GenericTraitImpl {
    pub target: String,
    pub impl_params: Vec<String>,
    pub target_args: Vec<Type>,
    pub trait_name: String,
    pub trait_args: Vec<Type>,
    pub bounds: GenericBounds,
}

#[derive(Debug, Clone)]
struct ModuleSymMeta {
    visibility: Visibility,
    canonical_name: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum ModuleLookup {
    Found(String),
    PrivateError,
    AmbiguousError,
    MissingInModule(String),
    NotModuleSymbol,
}

/// Output of semantic analysis for a single SYLA program.
#[derive(Debug, Clone)]
pub struct CheckedProgram {
    pub program: Program,
    pub declared_capabilities: HashSet<Capability>,
    pub records: HashMap<String, RecordDef>,
    pub choices: HashMap<String, ChoiceDef>,
    pub traits: HashMap<String, TraitDef>,
    pub trait_impls: HashSet<(String, String)>,
    /// Canonical exact trait identities of every impl:
    /// `(target_type, trait_identity)` where `trait_identity` is
    /// `Trait<Arg, ...>` with target type parameters instantiated.
    pub trait_impl_identities: HashSet<(String, String)>,
    /// Generic impl blocks whose trait identity depends on type arguments.
    pub generic_trait_impls: Vec<GenericTraitImpl>,
    pub functions: HashMap<String, FnSig>,
    pub extern_functions: HashMap<String, FnSig>,
    pub extern_libraries: HashMap<String, (String, Option<String>)>,
    pub methods: HashMap<(String, String), FnSig>,
    /// Maps AST node byte span `(start, end)` -> resolved static type.
    pub expr_types: HashMap<(usize, usize), Type>,
    /// Marks conventional `x = val` statements that resolved to mutating an existing variable.
    pub reassignments: HashSet<(usize, usize)>,
    /// Maps top-level declaration span `(file_id, start, end)` -> canonical IR symbol name.
    pub decl_canonical_names: HashMap<(u32, usize, usize), String>,
    /// Maps qualified/resolved reference span `(file_id, start, end)` -> canonical IR symbol name.
    pub resolved_symbols: HashMap<(u32, usize, usize), String>,
    pub diagnostics: Vec<Diagnostic>,
}

static BUILTIN_FN_TABLE: OnceLock<HashMap<String, FnSig>> = OnceLock::new();

/// Looks up a built-in standard-library function signature from the single
/// authoritative `syla_sema` registry (shared across sema, LSP, and CLI tools).
pub fn lookup_builtin_function(name: &str) -> Option<&'static FnSig> {
    let table = BUILTIN_FN_TABLE.get_or_init(|| {
        SemanticAnalyzer::new(Program::default()).functions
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
        traits: analyzer.traits,
        trait_impls: analyzer.trait_impls,
        trait_impl_identities: analyzer.trait_impl_identities,
        generic_trait_impls: analyzer.generic_trait_impls,
        functions: analyzer.functions,
        extern_functions: analyzer.extern_functions,
        extern_libraries: analyzer.extern_libraries,
        methods: analyzer.methods,
        expr_types: analyzer.expr_types,
        reassignments: analyzer.reassignments,
        decl_canonical_names: analyzer.decl_canonical_names,
        resolved_symbols: analyzer.resolved_symbols,
        diagnostics: analyzer.diagnostics,
    }
}

/// `(impl type parameters, target argument pattern, impl parameter bounds)`
/// recorded for methods declared in a generic impl block.
type MethodReceiverInfo = (Vec<String>, Vec<Type>, GenericBounds);

struct SemanticAnalyzer {
    program: Program,
    tctx: TypeCtx,
    scopes: Vec<HashMap<String, VarInfo>>,
    declared_capabilities: HashSet<Capability>,
    records: HashMap<String, RecordDef>,
    choices: HashMap<String, ChoiceDef>,
    traits: HashMap<String, TraitDef>,
    trait_impls: HashSet<(String, String)>,
    trait_impl_identities: HashSet<(String, String)>,
    generic_trait_impls: Vec<GenericTraitImpl>,
    /// Receiver type-argument patterns for methods declared in generic impls.
    /// `(target, method) -> (impl type parameters, target argument types,
    /// impl parameter bounds)`.
    method_receiver_args: HashMap<(String, String), MethodReceiverInfo>,
    record_bounds: HashMap<String, GenericBounds>,
    choice_bounds: HashMap<String, GenericBounds>,
    fn_bounds: HashMap<String, GenericBounds>,
    method_bounds: HashMap<(String, String), GenericBounds>,
    functions: HashMap<String, FnSig>,
    extern_functions: HashMap<String, FnSig>,
    extern_libraries: HashMap<String, (String, Option<String>)>,
    methods: HashMap<(String, String), FnSig>,
    expr_types: HashMap<(usize, usize), Type>,
    reassignments: HashSet<(usize, usize)>,
    module_defs: HashMap<(u32, String), ModuleSymMeta>,
    all_defs_by_name: HashMap<String, Vec<u32>>,
    decl_canonical_names: HashMap<(u32, usize, usize), String>,
    resolved_symbols: HashMap<(u32, usize, usize), String>,
    diagnostics: Vec<Diagnostic>,
    current_return_type: Option<Type>,
    current_generic_bounds: HashMap<String, Vec<String>>,
    /// Declared bounds of the function being checked, keyed by type
    /// parameter. Values are canonical bound identities; `self` refers to
    /// the declaring function's type parameter.
    active_generic_bounds: HashMap<String, Vec<TraitBound>>,
    /// Type parameters of the function whose body is being checked, so body
    /// annotations such as `List<T>` resolve instead of reporting `T` unknown.
    active_type_params: Vec<String>,
    current_self_type: Option<Type>,
    current_file_id: u32,
    loop_depth: usize,
    lambda_counter: usize,
    in_async_depth: usize,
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
            traits: HashMap::new(),
            trait_impls: HashSet::new(),
            trait_impl_identities: HashSet::new(),
            generic_trait_impls: Vec::new(),
            method_receiver_args: HashMap::new(),
            record_bounds: HashMap::new(),
            choice_bounds: HashMap::new(),
            fn_bounds: HashMap::new(),
            method_bounds: HashMap::new(),
            functions: HashMap::new(),
            extern_functions: HashMap::new(),
            extern_libraries: HashMap::new(),
            methods: HashMap::new(),
            expr_types: HashMap::new(),
            reassignments: HashSet::new(),
            module_defs: HashMap::new(),
            all_defs_by_name: HashMap::new(),
            decl_canonical_names: HashMap::new(),
            resolved_symbols: HashMap::new(),
            diagnostics: Vec::new(),
            current_return_type: None,
            current_generic_bounds: HashMap::new(),
            active_generic_bounds: HashMap::new(),
            active_type_params: Vec::new(),
            current_self_type: None,
            current_file_id: 0,
            loop_depth: 0,
            lambda_counter: 0,
            in_async_depth: 0,
        };
        s.register_builtins();
        s
    }

    fn span_key(span: Span) -> (usize, usize) {
        (span.start, span.end)
    }

    fn span_key3(span: Span) -> (u32, usize, usize) {
        (span.file_id.0, span.start, span.end)
    }

    fn module_display_name(&self, fid: u32) -> String {
        self.program
            .file_modules
            .get(&fid)
            .cloned()
            .unwrap_or_else(|| format!("module#{}", fid))
    }

    fn collect_decl_names(stmt: &Stmt, out: &mut Vec<String>) {
        match &stmt.kind {
            StmtKind::RecordDecl { name, .. }
            | StmtKind::ChoiceDecl { name, .. }
            | StmtKind::TraitDecl { name, .. }
            | StmtKind::ConstDecl { name, .. }
            | StmtKind::VarDecl { name, .. }
            | StmtKind::ExternFn { name, .. } => out.push(name.clone()),
            StmtKind::FnDecl(f) => out.push(f.name.clone()),
            StmtKind::LetPattern { pattern, .. } => Self::collect_pattern_names(pattern, out),
            _ => {}
        }
    }

    fn collect_pattern_names(pat: &Pattern, out: &mut Vec<String>) {
        match pat {
            Pattern::Ident(n, _) => out.push(n.clone()),
            Pattern::Tuple(elems, _) => {
                for p in elems {
                    Self::collect_pattern_names(p, out);
                }
            }
            Pattern::Record { fields, .. } => {
                for (_, p) in fields {
                    Self::collect_pattern_names(p, out);
                }
            }
            Pattern::Variant { bindings, .. } => {
                for p in bindings {
                    Self::collect_pattern_names(p, out);
                }
            }
            Pattern::Wildcard(_) | Pattern::Literal(_, _) => {}
        }
    }

    fn decl_name_for(&self, span: Span, raw: &str) -> String {
        self.module_defs
            .get(&(span.file_id.0, raw.to_string()))
            .map(|m| m.canonical_name.clone())
            .unwrap_or_else(|| raw.to_string())
    }

    fn is_imported_module_qualifier(&self, qual: &str) -> bool {
        self.program
            .module_imports
            .iter()
            .any(|e| e.importer_file_id == self.current_file_id && e.qualifier == qual)
    }

    fn resolve_module_symbol(
        &mut self,
        qualifier: Option<&str>,
        sym: &str,
        span: Span,
    ) -> ModuleLookup {
        if let Some(qual) = qualifier {
            let matching_edges: Vec<(u32, String)> = self
                .program
                .module_imports
                .iter()
                .filter(|e| e.importer_file_id == self.current_file_id && e.qualifier == qual)
                .map(|e| (e.target_file_id, e.target_module_name.clone()))
                .collect();
            if matching_edges.is_empty() {
                if self.program.file_modules.get(&self.current_file_id).map(|s| s.as_str()) == Some(qual)
                    && let Some(meta) = self.module_defs.get(&(self.current_file_id, sym.to_string()))
                {
                    let canon = meta.canonical_name.clone();
                    self.resolved_symbols.insert(Self::span_key3(span), canon.clone());
                    return ModuleLookup::Found(canon);
                }
                return ModuleLookup::NotModuleSymbol;
            }
            for (target_fid, target_name) in &matching_edges {
                if let Some(meta) = self.module_defs.get(&(*target_fid, sym.to_string())).cloned() {
                    if meta.visibility == Visibility::Private && *target_fid != self.current_file_id {
                        self.error(
                            "E0225",
                            "Private module item is inaccessible",
                            format!(
                                "Item `{}` in module `{}` is marked `private` and cannot be accessed outside its defining module.",
                                sym, target_name
                            ),
                            span,
                            Some(&format!("Mark `{}` as `public` in module `{}` to export it.", sym, target_name)),
                        );
                        return ModuleLookup::PrivateError;
                    }
                    self.resolved_symbols
                        .insert(Self::span_key3(span), meta.canonical_name.clone());
                    return ModuleLookup::Found(meta.canonical_name);
                }
            }
            return ModuleLookup::MissingInModule(
                matching_edges
                    .first()
                    .map(|(_, n)| n.clone())
                    .unwrap_or_else(|| qual.to_string()),
            );
        }

        // Unqualified lookup: 1. current file's own declarations
        if let Some(meta) = self.module_defs.get(&(self.current_file_id, sym.to_string())).cloned() {
            if meta.canonical_name != sym {
                self.resolved_symbols
                    .insert(Self::span_key3(span), meta.canonical_name.clone());
            }
            return ModuleLookup::Found(meta.canonical_name);
        }

        // 2. Direct imports from current file (deduplicated by target_file_id for diamonds)
        let mut seen_targets = HashSet::new();
        let mut direct_matches: Vec<(u32, ModuleSymMeta, String)> = Vec::new();
        for edge in &self.program.module_imports {
            if edge.importer_file_id != self.current_file_id {
                continue;
            }
            if !seen_targets.insert(edge.target_file_id) {
                continue;
            }
            if let Some(meta) = self.module_defs.get(&(edge.target_file_id, sym.to_string())) {
                direct_matches.push((
                    edge.target_file_id,
                    meta.clone(),
                    edge.qualifier.clone(),
                ));
            }
        }
        if direct_matches.len() == 1 {
            let (target_fid, meta, _) = &direct_matches[0];
            if meta.visibility == Visibility::Private && *target_fid != self.current_file_id {
                let mname = self.module_display_name(*target_fid);
                self.error(
                    "E0225",
                    "Private module item is inaccessible",
                    format!(
                        "Item `{}` in module `{}` is marked `private` and cannot be accessed outside its defining module.",
                        sym, mname
                    ),
                    span,
                    Some(&format!("Mark `{}` as `public` in module `{}` to export it.", sym, mname)),
                );
                return ModuleLookup::PrivateError;
            }
            if meta.canonical_name != sym {
                self.resolved_symbols
                    .insert(Self::span_key3(span), meta.canonical_name.clone());
            }
            return ModuleLookup::Found(meta.canonical_name.clone());
        } else if direct_matches.len() > 1 {
            let pub_matches: Vec<_> = direct_matches
                .iter()
                .filter(|(_, m, _)| m.visibility != Visibility::Private)
                .collect();
            if pub_matches.is_empty() {
                let (target_fid, _, _) = &direct_matches[0];
                let mname = self.module_display_name(*target_fid);
                self.error(
                    "E0225",
                    "Private module item is inaccessible",
                    format!(
                        "Item `{}` in module `{}` is marked `private` and cannot be accessed outside its defining module.",
                        sym, mname
                    ),
                    span,
                    None,
                );
                return ModuleLookup::PrivateError;
            }
            let choices: Vec<String> = pub_matches
                .iter()
                .map(|(_, _, q)| format!("`{}::{}`", q, sym))
                .collect();
            self.error(
                "E0201",
                "Ambiguous imported symbol",
                format!(
                    "Symbol `{}` is exported by multiple imported modules ({}).",
                    sym,
                    choices.join(", ")
                ),
                span,
                Some("Qualify the reference with its module or alias name."),
            );
            return ModuleLookup::AmbiguousError;
        }

        // 3. Program-wide fallback (blocks private items in other files; preserves backward compat for non-private transitive defs)
        if let Some(fids) = self.all_defs_by_name.get(sym).cloned()
            && fids.len() == 1
        {
            let fid = fids[0];
            if let Some(meta) = self.module_defs.get(&(fid, sym.to_string())).cloned() {
                if meta.visibility == Visibility::Private && fid != self.current_file_id {
                    let mname = self.module_display_name(fid);
                    self.error(
                        "E0225",
                        "Private module item is inaccessible",
                        format!(
                            "Item `{}` in module `{}` is marked `private` and cannot be accessed outside its defining module.",
                            sym, mname
                        ),
                        span,
                        Some(&format!("Mark `{}` as `public` in module `{}` to export it.", sym, mname)),
                    );
                    return ModuleLookup::PrivateError;
                }
                if meta.canonical_name != sym {
                    self.resolved_symbols
                        .insert(Self::span_key3(span), meta.canonical_name.clone());
                }
                return ModuleLookup::Found(meta.canonical_name);
            }
        }

        ModuleLookup::NotModuleSymbol
    }

    fn lookup_local_var(&self, name: &str) -> Option<&VarInfo> {
        for scope in self.scopes.iter().skip(1).rev() {
            if let Some(info) = scope.get(name) {
                return Some(info);
            }
        }
        None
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

    /// Resolves the element type produced when iterating a value. A shared or
    /// exclusive reference is read through, so `for each` can consume a borrowed
    /// collection without forcing `Clone`.
    fn iterable_element_type(&mut self, ty: &Type) -> Type {
        let mut current = self.tctx.resolve(ty);
        loop {
            match current {
                Type::Reference { inner, .. } => current = self.tctx.resolve(&inner),
                other => return other,
            }
        }
    }

    /// Map keys are compared through their canonical scalar form at runtime, so
    /// only scalar key types are sound. Rejecting unsupported keys here prevents a
    /// program that type-checks from failing only when it executes.
    fn check_map_key_type(&mut self, key: &Type, span: Span) {
        let resolved = self.tctx.resolve(key);
        let supported = matches!(
            resolved,
            Type::Integer
                | Type::Boolean
                | Type::Character
                | Type::String
                | Type::Any
                | Type::Error
                | Type::TypeVar(_)
                | Type::GenericParam(_)
        );
        if !supported {
            self.error(
                "E0227",
                "Unsupported map key type",
                format!(
                    "Type `{}` cannot be used as a map key; keys must be `String`, `Integer`, `Boolean` or `Character`.",
                    resolved
                ),
                span,
                Some("Use `Set` for other element types, or encode the key as a `String`."),
            );
        }
    }

    fn push_scope(&mut self) {
        self.scopes.push(HashMap::new());
    }

    fn pop_scope(&mut self) {
        self.scopes.pop();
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
        self.choices.insert(
            "Poll".into(),
            ChoiceDef {
                name: "Poll".into(),
                type_params: vec!["T".into()],
                variants: vec![
                    ChoiceVariantDef {
                        name: "Ready".into(),
                        payload: vec![Type::GenericParam("T".into())],
                    },
                    ChoiceVariantDef {
                        name: "Pending".into(),
                        payload: vec![],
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
        // Channel constructors are generic in their element type. Each call site
        // receives a fresh element type variable, so the first `send` (or an
        // explicit annotation, or a declared parameter type) fixes the element
        // type and every later send/recv is checked against it. Without this the
        // constructor produced `Channel<Any>`, which silently accepted payloads
        // of any type and made `recv` untyped.
        let chan_of_t = || Type::Channel(Box::new(Type::GenericParam("T".into())));
        add_generic_fn(funcs, "channel", vec!["T"], vec![], chan_of_t(), None);
        add_generic_fn(funcs, "Channel::new", vec!["T"], vec![], chan_of_t(), None);
        add_generic_fn(
            funcs,
            "Channel::bounded",
            vec!["T"],
            vec![("capacity", OwnershipMode::Default, Type::Integer)],
            chan_of_t(),
            None,
        );
        add_generic_fn(
            funcs,
            "TaskScope::run",
            vec!["R"],
            vec![(
                "body",
                OwnershipMode::Default,
                Type::Function {
                    params: vec![Type::TaskScope],
                    ret: Box::new(Type::GenericParam("R".into())),
                },
            )],
            Type::Result(Box::new(Type::GenericParam("R".into())), Box::new(Type::String)),
            None,
        );
        add_generic_fn(
            funcs,
            "TaskScope::run_limited",
            vec!["R"],
            vec![
                ("max_tasks", OwnershipMode::Default, Type::Integer),
                (
                    "body",
                    OwnershipMode::Default,
                    Type::Function {
                        params: vec![Type::TaskScope],
                        ret: Box::new(Type::GenericParam("R".into())),
                    },
                ),
            ],
            Type::Result(Box::new(Type::GenericParam("R".into())), Box::new(Type::String)),
            None,
        );
        add_fn(funcs, "CancellationToken::new", vec![], Type::CancellationToken, None);
        add_fn(funcs, "Concurrency::active_tasks", vec![], Type::Integer, None);
        add_fn(funcs, "Concurrency::max_tasks", vec![], Type::Integer, None);
        add_fn(funcs, "Concurrency::max_channel_capacity", vec![], Type::Integer, None);
        add_fn(funcs, "Concurrency::is_cancelled", vec![], Type::Boolean, None);
        add_fn(
            funcs,
            "Concurrency::check_cancelled",
            vec![],
            Type::Result(Box::new(Type::Unit), Box::new(Type::String)),
            None,
        );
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
        add_fn(funcs, "text::split_once", vec![("s", OwnershipMode::Borrow, Type::String), ("sep", OwnershipMode::Borrow, Type::String)], Type::Option(Box::new(Type::Tuple(vec![Type::String, Type::String]))), None);
        add_fn(funcs, "text::parse_int", vec![("s", OwnershipMode::Borrow, Type::String)], Type::Result(Box::new(Type::Integer), Box::new(Type::String)), None);

        // std::path (pure deterministic string path operations)
        add_fn(funcs, "path::join", vec![("base", OwnershipMode::Borrow, Type::String), ("part", OwnershipMode::Borrow, Type::String)], Type::String, None);
        add_fn(funcs, "path::basename", vec![("p", OwnershipMode::Borrow, Type::String)], Type::String, None);
        add_fn(funcs, "path::dirname", vec![("p", OwnershipMode::Borrow, Type::String)], Type::String, None);
        add_fn(funcs, "path::extension", vec![("p", OwnershipMode::Borrow, Type::String)], Type::Option(Box::new(Type::String)), None);
        add_fn(funcs, "path::normalize", vec![("p", OwnershipMode::Borrow, Type::String)], Type::String, None);

        // std::collections
        let set_t = Type::Set(Box::new(Type::GenericParam("T".to_string())));
        let map_kv = Type::Map(
            Box::new(Type::GenericParam("K".to_string())),
            Box::new(Type::GenericParam("V".to_string())),
        );
        add_generic_fn(funcs, "Set::new", vec!["T"], vec![], set_t.clone(), None);
        add_generic_fn(funcs, "collections::set_new", vec!["T"], vec![], set_t.clone(), None);
        add_generic_fn(funcs, "Map::new", vec!["K", "V"], vec![], map_kv.clone(), None);
        add_generic_fn(funcs, "collections::map_new", vec!["K", "V"], vec![], map_kv, None);
        add_generic_fn(funcs, "collections::union", vec!["T"], vec![("a", OwnershipMode::Borrow, set_t.clone()), ("b", OwnershipMode::Borrow, set_t.clone())], set_t.clone(), None);
        add_generic_fn(funcs, "collections::intersection", vec!["T"], vec![("a", OwnershipMode::Borrow, set_t.clone()), ("b", OwnershipMode::Borrow, set_t.clone())], set_t, None);
        add_fn(funcs, "collections::sort", vec![("list", OwnershipMode::Borrow, Type::List(Box::new(Type::Any)))], Type::List(Box::new(Type::Any)), None);
        add_fn(funcs, "collections::reverse", vec![("list", OwnershipMode::Borrow, Type::List(Box::new(Type::Any)))], Type::List(Box::new(Type::Any)), None);
        add_fn(funcs, "collections::sum", vec![("list", OwnershipMode::Borrow, Type::List(Box::new(Type::Integer)))], Type::Integer, None);

        // std::reactive (generic dynamic cycle-checked signals across all backends)
        let rt = Type::GenericParam("T".into());
        let ru = Type::GenericParam("U".into());
        let signal_t = Type::Signal(Box::new(rt.clone()));
        let signal_u = Type::Signal(Box::new(ru.clone()));
        add_generic_fn(funcs, "reactive::cell", vec!["T"], vec![("initial", OwnershipMode::Default, rt.clone())], signal_t.clone(), None);
        add_generic_fn(funcs, "reactive::get", vec!["T"], vec![("signal", OwnershipMode::Borrow, signal_t.clone())], rt.clone(), None);
        add_generic_fn(
            funcs,
            "reactive::set",
            vec!["T"],
            vec![
                ("signal", OwnershipMode::BorrowMut, signal_t.clone()),
                ("value", OwnershipMode::Default, rt.clone()),
            ],
            Type::Unit,
            None,
        );
        add_generic_fn(
            funcs,
            "reactive::derive",
            vec!["T", "U"],
            vec![
                ("signal", OwnershipMode::Borrow, signal_t.clone()),
                (
                    "compute",
                    OwnershipMode::Default,
                    Type::Function {
                        params: vec![rt.clone()],
                        ret: Box::new(ru),
                    },
                ),
            ],
            signal_u,
            None,
        );
        add_generic_fn(
            funcs,
            "reactive::computed",
            vec!["T"],
            vec![(
                "compute",
                OwnershipMode::Default,
                Type::Function {
                    params: vec![],
                    ret: Box::new(rt),
                },
            )],
            signal_t.clone(),
            None,
        );
        add_generic_fn(
            funcs,
            "reactive::dispose",
            vec!["T"],
            vec![("signal", OwnershipMode::Borrow, signal_t)],
            Type::Unit,
            None,
        );

        // Cooperative async primitives (Future<T>, Poll<T>, FutureExecutor, Waker)
        let at = Type::GenericParam("T".into());
        let aa = Type::GenericParam("A".into());
        let ab = Type::GenericParam("B".into());
        let fut_t = Type::Future(Box::new(at.clone()));
        let fut_a = Type::Future(Box::new(aa.clone()));
        let fut_b = Type::Future(Box::new(ab.clone()));
        let poll_t = Type::Choice {
            name: "Poll".into(),
            type_args: vec![at.clone()],
        };
        add_generic_fn(
            funcs,
            "Poll::Ready",
            vec!["T"],
            vec![("value", OwnershipMode::Default, at.clone())],
            poll_t.clone(),
            None,
        );
        add_fn(funcs, "FutureExecutor::new", vec![], Type::FutureExecutor, None);
        add_fn(funcs, "Waker::noop", vec![], Type::Waker, None);
        add_fn(
            funcs,
            "async::yield_now",
            vec![],
            Type::Future(Box::new(Type::Unit)),
            None,
        );
        add_generic_fn(
            funcs,
            "async::ready",
            vec!["T"],
            vec![("value", OwnershipMode::Default, at.clone())],
            fut_t.clone(),
            None,
        );
        add_generic_fn(
            funcs,
            "async::from_poll",
            vec!["T"],
            vec![(
                "poll_fn",
                OwnershipMode::Default,
                Type::Function {
                    params: vec![Type::Waker],
                    ret: Box::new(poll_t),
                },
            )],
            fut_t.clone(),
            None,
        );
        add_generic_fn(
            funcs,
            "async::block_on",
            vec!["T"],
            vec![("future", OwnershipMode::Owned, fut_t.clone())],
            at.clone(),
            None,
        );
        add_generic_fn(
            funcs,
            "async::spawn",
            vec!["T"],
            vec![("future", OwnershipMode::Owned, fut_t.clone())],
            fut_t.clone(),
            None,
        );
        add_generic_fn(
            funcs,
            "async::join",
            vec!["A", "B"],
            vec![
                ("first", OwnershipMode::Owned, fut_a),
                ("second", OwnershipMode::Owned, fut_b),
            ],
            Type::Future(Box::new(Type::Tuple(vec![aa, ab]))),
            None,
        );
        add_generic_fn(
            funcs,
            "async::join_all",
            vec!["T"],
            vec![("futures", OwnershipMode::Owned, Type::List(Box::new(fut_t.clone())))],
            Type::Future(Box::new(Type::List(Box::new(at.clone())))),
            None,
        );
        add_generic_fn(
            funcs,
            "async::select",
            vec!["T"],
            vec![
                ("first", OwnershipMode::Owned, fut_t.clone()),
                ("second", OwnershipMode::Owned, fut_t.clone()),
            ],
            fut_t.clone(),
            None,
        );
        add_generic_fn(
            funcs,
            "async::with_cancel",
            vec!["T"],
            vec![
                ("future", OwnershipMode::Owned, fut_t),
                ("token", OwnershipMode::Borrow, Type::CancellationToken),
            ],
            Type::Future(Box::new(Type::Result(Box::new(at), Box::new(Type::String)))),
            None,
        );

        // std::fs (capability-gated!)
        add_fn(funcs, "fs::read_file", vec![("path", OwnershipMode::Borrow, Type::String)], Type::Result(Box::new(Type::String), Box::new(Type::String)), Some(Capability::FileRead));
        // Binary file access: reads arbitrary bytes (including NUL and invalid
        // UTF-8) and never decodes them as text.
        add_fn(funcs, "fs::read_bytes", vec![("path", OwnershipMode::Borrow, Type::String)], Type::Result(Box::new(Type::Bytes), Box::new(Type::String)), Some(Capability::FileRead));
        add_fn(funcs, "fs::write_bytes", vec![("path", OwnershipMode::Borrow, Type::String), ("content", OwnershipMode::Borrow, Type::Bytes)], Type::Result(Box::new(Type::Unit), Box::new(Type::String)), Some(Capability::FileWrite));
        // Binary-data standard library. Text <-> bytes conversion is explicit and
        // fallible in the decoding direction; no silent replacement occurs.
        add_fn(funcs, "bytes::from_text", vec![("text", OwnershipMode::Borrow, Type::String)], Type::Bytes, None);
        add_fn(funcs, "bytes::to_text", vec![("data", OwnershipMode::Borrow, Type::Bytes)], Type::Result(Box::new(Type::String), Box::new(Type::String)), None);
        add_fn(funcs, "bytes::hex", vec![("data", OwnershipMode::Borrow, Type::Bytes)], Type::String, None);
        add_fn(funcs, "bytes::from_hex", vec![("hex", OwnershipMode::Borrow, Type::String)], Type::Result(Box::new(Type::Bytes), Box::new(Type::String)), None);
        add_fn(funcs, "bytes::to_list", vec![("data", OwnershipMode::Borrow, Type::Bytes)], Type::List(Box::new(Type::Integer)), None);
        add_fn(funcs, "bytes::from_list", vec![("values", OwnershipMode::Borrow, Type::List(Box::new(Type::Integer)))], Type::Result(Box::new(Type::Bytes), Box::new(Type::String)), None);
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
        add_fn(funcs, "sys::read_line_opt", vec![("prompt", OwnershipMode::Borrow, Type::String)], Type::Option(Box::new(Type::String)), Some(Capability::Console));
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

    fn resolve_target_name_in_scope(&mut self, raw: &str, span: Span) -> String {
        let lookup = if let Some((q, sym)) = raw.split_once("::") {
            self.resolve_module_symbol(Some(q), sym, span)
        } else {
            self.resolve_module_symbol(None, raw, span)
        };
        match lookup {
            ModuleLookup::Found(canon) => canon,
            _ => raw.to_string(),
        }
    }

    fn run(&mut self) {
        // Pre-pass: index module-level declarations, compute canonical IR names, and record visibility metadata.
        let stmts = self.program.statements.clone();
        let mut name_files: HashMap<String, HashSet<u32>> = HashMap::new();
        for stmt in &stmts {
            let mut names = Vec::new();
            Self::collect_decl_names(stmt, &mut names);
            for n in names {
                name_files.entry(n).or_default().insert(stmt.span.file_id.0);
            }
        }
        for stmt in &stmts {
            let fid = stmt.span.file_id.0;
            let mut names = Vec::new();
            Self::collect_decl_names(stmt, &mut names);
            for raw in names {
                let collides = name_files.get(&raw).is_some_and(|fids| fids.len() > 1);
                let canonical = if fid == 0 || !collides {
                    raw.clone()
                } else {
                    format!("__m{}__{}", fid, raw)
                };
                self.module_defs.insert(
                    (fid, raw.clone()),
                    ModuleSymMeta {
                        visibility: stmt.visibility,
                        canonical_name: canonical.clone(),
                    },
                );
                let fids = self.all_defs_by_name.entry(raw).or_default();
                if !fids.contains(&fid) {
                    fids.push(fid);
                }
                self.decl_canonical_names
                    .entry(Self::span_key3(stmt.span))
                    .or_insert(canonical);
            }
        }

        // First pass: collect capabilities, record/choice declarations, externs, and function headers
        for stmt in &stmts {
            self.current_file_id = stmt.span.file_id.0;
            match &stmt.kind {
                StmtKind::RequireCapability { capabilities } => {
                    for cap_name in capabilities {
                        if let Some(cap) = Capability::from_name(cap_name) {
                            self.declared_capabilities.insert(cap);
                        } else {
                            self.error(
                                "E0402",
                                "Unknown security capability",
                                format!("Capability `{}` is not a recognized SYLA capability.", cap_name),
                                stmt.span,
                                Some("Valid capabilities: FileRead, FileWrite, Network, SystemEnv, Process, Time, Concurrency, Ffi."),
                            );
                        }
                    }
                }
                StmtKind::RecordDecl {
                    name,
                    type_params,
                    generic_bounds,
                    fields,
                } => {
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
                    let canon = self.decl_name_for(stmt.span, name);
                    if self.records.contains_key(&canon)
                        || self.choices.contains_key(&canon)
                        || self.traits.contains_key(&canon)
                    {
                        self.error(
                            "E0226",
                            "Duplicate type or trait declaration",
                            format!("Type or trait `{}` is already declared in this module.", name),
                            stmt.span,
                            None,
                        );
                        continue;
                    }
                    self.record_bounds.insert(canon.clone(), generic_bounds.clone());
                    let mut resolved_fields = Vec::new();
                    for f in fields {
                        let fty = self.resolve_type_expr(&f.ty, type_params);
                        resolved_fields.push((f.name.clone(), fty));
                    }
                    self.records.insert(
                        canon.clone(),
                        RecordDef {
                            name: canon,
                            type_params: type_params.clone(),
                            fields: resolved_fields,
                        },
                    );
                }
                StmtKind::ChoiceDecl {
                    name,
                    type_params,
                    generic_bounds,
                    variants,
                } => {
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
                    let canon = self.decl_name_for(stmt.span, name);
                    if self.records.contains_key(&canon)
                        || self.choices.contains_key(&canon)
                        || self.traits.contains_key(&canon)
                    {
                        self.error(
                            "E0226",
                            "Duplicate type or trait declaration",
                            format!("Type or trait `{}` is already declared in this module.", name),
                            stmt.span,
                            None,
                        );
                        continue;
                    }
                    self.choice_bounds.insert(canon.clone(), generic_bounds.clone());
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
                        canon.clone(),
                        ChoiceDef {
                            name: canon,
                            type_params: type_params.clone(),
                            variants: resolved_variants,
                        },
                    );
                }
                StmtKind::TraitDecl {
                    name,
                    type_params,
                    generic_bounds: _,
                    methods,
                } => {
                    if is_reserved_builtin_type_name(name) {
                        self.error(
                            "E0210",
                            "Reserved built-in trait name",
                            format!("Cannot declare trait `{}` because `{}` is a built-in type.", name, name),
                            stmt.span,
                            None,
                        );
                        continue;
                    }
                    let canon = self.decl_name_for(stmt.span, name);
                    if self.traits.contains_key(&canon)
                        || self.records.contains_key(&canon)
                        || self.choices.contains_key(&canon)
                    {
                        self.error(
                            "E0226",
                            "Duplicate trait or type declaration",
                            format!("Trait or type `{}` is already declared in this module.", name),
                            stmt.span,
                            None,
                        );
                        continue;
                    }
                    let prev_self = self.current_self_type.replace(Type::GenericParam("Self".to_string()));
                    let mut tp_with_self = type_params.clone();
                    if !tp_with_self.iter().any(|p| p == "Self") {
                        tp_with_self.push("Self".to_string());
                    }
                    let mut trait_methods = HashMap::new();
                    let mut default_bodies = HashMap::new();
                    for tm in methods {
                        let temp_fn = FnDecl {
                            name: tm.name.clone(),
                            is_async: false,
                            type_params: {
                                let mut all = tp_with_self.clone();
                                for tp in &tm.type_params {
                                    if !all.contains(tp) {
                                        all.push(tp.clone());
                                    }
                                }
                                all
                            },
                            generic_bounds: tm.generic_bounds.clone(),
                            params: tm.params.clone(),
                            return_type: tm.return_type.clone(),
                            body: tm.default_body.clone().unwrap_or_default(),
                            span: tm.span,
                        };
                        let mut sig = self.build_fn_sig(&temp_fn, None, &[]);
                        for (pn, _, pty) in &mut sig.params {
                            if pn == "self" {
                                *pty = Type::GenericParam("Self".to_string());
                            }
                        }
                        trait_methods.insert(tm.name.clone(), sig);
                        if let Some(body) = &tm.default_body {
                            default_bodies.insert(tm.name.clone(), body.clone());
                        }
                    }
                    self.current_self_type = prev_self;
                    self.traits.insert(
                        canon.clone(),
                        TraitDef {
                            name: canon,
                            type_params: type_params.clone(),
                            generic_bounds: Vec::new(),
                            methods: trait_methods,
                            default_bodies,
                            span: stmt.span,
                        },
                    );
                }
                StmtKind::FnDecl(f) => {
                    let canon = self.decl_name_for(stmt.span, &f.name);
                    self.fn_bounds.insert(canon.clone(), f.generic_bounds.clone());
                    let mut sig = self.build_fn_sig(f, None, &[]);
                    sig.name = canon.clone();
                    self.functions.insert(canon, sig);
                }
                StmtKind::ExternFn { abi, library, name, params, return_type } => {
                    let canon = self.decl_name_for(stmt.span, name);
                    // Foreign declarations are a trust boundary whose calling
                    // convention must be fully specified. Validate the ABI, the
                    // library path confinement and every parameter/return type
                    // here: previously an unsupported type (for example
                    // `List<Integer>`) lowered silently to `i64` and produced a
                    // call with a mismatched machine-level signature.
                    self.validate_foreign_decl(abi, library, name, params, return_type.as_ref(), stmt.span);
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
                        name: canon.clone(),
                        type_params: Vec::new(),
                        params: sig_params,
                        ret,
                        required_cap: Some(Capability::Ffi),
                        is_builtin: false,
                        span: stmt.span,
                    };
                    self.extern_libraries
                        .insert(canon.clone(), (abi.clone(), library.clone()));
                    self.extern_functions.insert(canon.clone(), sig.clone());
                    self.functions.insert(canon, sig);
                }
                StmtKind::ImplBlock {
                    type_params,
                    generic_bounds,
                    trait_name,
                    trait_args,
                    target,
                    target_args,
                    methods,
                } => {
                    let impl_type_params: Vec<String> = type_params.clone();
                    let impl_generic_bounds: GenericBounds = generic_bounds.clone();
                    let canon_target = self.resolve_target_name_in_scope(target, stmt.span);
                    if canon_target != *target {
                        self.resolved_symbols
                            .insert(Self::span_key3(stmt.span), canon_target.clone());
                    }
                    // Generic impl: `impl<T> Tr<A> for T<B>` declares type
                    // parameters (with optional bounds) that are in scope for
                    // the target arguments, trait arguments and method types.
                    let target_type_params: Vec<String> = self
                        .records
                        .get(&canon_target)
                        .map(|r| r.type_params.clone())
                        .or_else(|| self.choices.get(&canon_target).map(|c| c.type_params.clone()))
                        .unwrap_or_default();
                    let type_scope: Vec<String> = target_type_params
                        .iter()
                        .chain(impl_type_params.iter())
                        .cloned()
                        .collect();
                    let resolved_targs: Vec<Type> = target_args
                        .iter()
                        .map(|a| self.resolve_type_expr(a, &type_scope))
                        .collect();
                    let target_subst: HashMap<String, Type> = target_type_params
                        .iter()
                        .zip(resolved_targs.iter())
                        .map(|(p, a)| (p.clone(), a.clone()))
                        .collect();
                    let target_self = if target_args.is_empty() {
                        self.make_self_type_for_target(&canon_target)
                    } else if self.choices.contains_key(&canon_target) {
                        Type::Choice {
                            name: canon_target.clone(),
                            type_args: resolved_targs.clone(),
                        }
                    } else {
                        Type::Record {
                            name: canon_target.clone(),
                            type_args: resolved_targs.clone(),
                        }
                    };
                    let prev_self = self.current_self_type.replace(target_self.clone());
                    let owner_bounds = self
                        .record_bounds
                        .get(&canon_target)
                        .or_else(|| self.choice_bounds.get(&canon_target))
                        .cloned()
                        .unwrap_or_default();
                    let mut seen_methods = HashSet::new();
                    for m in methods {
                        seen_methods.insert(m.name.clone());
                        let mut mbounds = owner_bounds.clone();
                        mbounds.extend(impl_generic_bounds.clone());
                        for (tp, bs) in &m.generic_bounds {
                            mbounds.push((tp.clone(), bs.clone()));
                        }
                        self.method_bounds
                            .insert((canon_target.clone(), m.name.clone()), mbounds);
                        let mut sig = self.build_fn_sig(m, Some(&canon_target), &impl_type_params);
                        if !target_subst.is_empty() {
                            sig.params = sig
                                .params
                                .iter()
                                .map(|(pn, own, pty)| {
                                    (pn.clone(), *own, pty.substitute(&target_subst))
                                })
                                .collect();
                            sig.ret = sig.ret.substitute(&target_subst);
                        }
                        if !impl_type_params.is_empty() {
                            self.method_receiver_args.insert(
                                (canon_target.clone(), m.name.clone()),
                                (
                                    impl_type_params.clone(),
                                    resolved_targs.clone(),
                                    impl_generic_bounds.clone(),
                                ),
                            );
                        }
                        if let std::collections::hash_map::Entry::Vacant(entry) =
                            self.methods.entry((canon_target.clone(), m.name.clone()))
                        {
                            entry.insert(sig);
                        } else {
                            self.error(
                                "E0226",
                                "Duplicate method implementation",
                                format!(
                                    "Method `{}` is already defined for `{}` (conflicting `impl` or trait method).",
                                    m.name, target
                                ),
                                m.span,
                                Some("Rename one of the conflicting methods so dispatch on this type remains unambiguous."),
                            );
                        }
                    }
                    if let Some(tr_name) = trait_name {
                        let canon_tr = self.resolve_target_name_in_scope(tr_name, stmt.span);
                        let identity_subst: HashMap<String, Type> = {
                            let mut m: HashMap<String, Type> = HashMap::new();
                            let trait_tparams: Vec<String> = self
                                .traits
                                .get(&canon_tr)
                                .map(|d| d.type_params.clone())
                                .unwrap_or_default();
                            for (tp, ta) in trait_tparams.iter().zip(trait_args.iter()) {
                                m.insert(tp.clone(), self.resolve_type_expr(ta, &type_scope));
                            }
                            m
                        };
                        if impl_type_params.is_empty() {
                            let exact_identity = {
                                let mut base = canon_tr.clone();
                                if !trait_args.is_empty() {
                                    let mut parts: Vec<String> = Vec::new();
                                    for a in trait_args.iter() {
                                        let arg_ty = self.resolve_type_expr(a, &type_scope);
                                        let subbed = arg_ty.substitute(&identity_subst);
                                        parts.push(self.tctx.resolve(&subbed).to_string());
                                    }
                                    base = format!("{}<{}>", canon_tr, parts.join(", "));
                                }
                                base
                            };
                            self.trait_impl_identities
                                .insert((canon_target.clone(), exact_identity.clone()));
                        } else {
                            let trait_ident_args: Vec<Type> = trait_args
                                .iter()
                                .map(|a| self.resolve_type_expr(a, &type_scope))
                                .collect();
                            self.generic_trait_impls.push(GenericTraitImpl {
                                target: canon_target.clone(),
                                impl_params: impl_type_params.clone(),
                                target_args: resolved_targs.clone(),
                                trait_name: canon_tr.clone(),
                                trait_args: trait_ident_args,
                                bounds: impl_generic_bounds.clone(),
                            });
                        }
                        if !self.trait_impls.insert((canon_target.clone(), canon_tr.clone())) {
                            self.error(
                                "E0226",
                                "Duplicate trait implementation",
                                format!("Trait `{}` is already implemented for `{}`.", tr_name, target),
                                stmt.span,
                                None,
                            );
                        }
                        if let Some(tr_def) = self.traits.get(&canon_tr).cloned() {
                            for (dm_name, def_body) in &tr_def.default_bodies {
                                if !seen_methods.contains(dm_name)
                                    && let Some(req_sig) = tr_def.methods.get(dm_name)
                                {
                                    let self_concrete = target_self.clone();
                                    let mut subst = HashMap::from([(
                                        "Self".to_string(),
                                        self_concrete.clone(),
                                    )]);
                                    for (tp, ta) in tr_def.type_params.iter().zip(trait_args.iter()) {
                                        subst.insert(
                                            tp.clone(),
                                            self.resolve_type_expr(ta, &type_scope),
                                        );
                                    }
                                    let def_fn = FnDecl {
                                        name: dm_name.clone(),
                                        is_async: false,
                                        type_params: req_sig.type_params.clone(),
                                        generic_bounds: Vec::new(),
                                        params: req_sig
                                            .params
                                            .iter()
                                            .map(|(pn, own, _)| Param {
                                                name: pn.clone(),
                                                ownership: *own,
                                                ty: None,
                                                span: req_sig.span,
                                            })
                                            .collect(),
                                        return_type: None,
                                        body: def_body.clone(),
                                        span: stmt.span,
                                    };
                                    let mut concrete_sig = req_sig.clone();
                                    concrete_sig.params = req_sig
                                        .params
                                        .iter()
                                        .map(|(pn, own, pty)| (pn.clone(), *own, pty.substitute(&subst)))
                                        .collect();
                                    concrete_sig.ret = req_sig.ret.substitute(&subst);
                                    let _ = def_fn;
                                    if !impl_type_params.is_empty() {
                                        self.method_receiver_args.insert(
                                            (canon_target.clone(), dm_name.clone()),
                                            (
                                                impl_type_params.clone(),
                                                resolved_targs.clone(),
                                                impl_generic_bounds.clone(),
                                            ),
                                        );
                                    }
                                    self.methods.insert((canon_target.clone(), dm_name.clone()), concrete_sig);
                                }
                            }
                        }
                    }
                    self.current_self_type = prev_self;
                }
                _ => {}
            }
        }

        // Second pass: analyze all statements sequentially
        for stmt in &stmts {
            self.current_file_id = stmt.span.file_id.0;
            self.check_stmt(stmt);
        }
    }

    /// Validates the explicitly trusted boundary of a foreign declaration.
    ///
    /// A foreign call is not made safe by the declaration merely type-checking:
    /// the machine-level signature must exist, the library must be named by an
    /// explicit confined path, and every exchanged value must have a defined C
    /// representation. Unsupported signatures are rejected at compile time
    /// instead of being silently coerced to an integer word.
    fn validate_foreign_decl(
        &mut self,
        abi: &str,
        library: &Option<String>,
        name: &str,
        params: &[Param],
        return_type: Option<&TypeExpr>,
        span: Span,
    ) {
        const SUPPORTED: &str =
            "`Integer`, `Float`, `Boolean`, `Text`/`String`, borrowed `Bytes` as a read-only pointer-length span `(const uint8_t*, size_t)`, mutable caller-owned `Bytes` as an output buffer `(uint8_t*, size_t capacity)`, opaque `Handle` (and `Unit` as a return type)";
        if !abi.eq_ignore_ascii_case("C") {
            self.error(
                "E0413",
                "Unsupported foreign ABI",
                format!(
                    "Foreign function `{}` declares ABI `{}`, which has no defined contract.",
                    name, abi
                ),
                span,
                Some("Only the `C` ABI is currently supported: declare `Extern \"C\" ...`."),
            );
        }
        if let Some(path) = library {
            let explicit = path.starts_with('/')
                || path.starts_with('\\')
                || path.chars().nth(1) == Some(':')
                || path.starts_with("./")
                || path.starts_with(".\\")
                || path.starts_with("../")
                || path.starts_with("..\\");
            let traversal = path
                .split(['/', '\\'])
                .any(|component| component == "..");
            if path.trim().is_empty() || !explicit || traversal {
                self.error(
                    "E0415",
                    "Unconfined foreign library path",
                    format!(
                        "Foreign function `{}` names library `{}`, which is not an explicit confined path.",
                        name, path
                    ),
                    span,
                    Some(
                        "Use an absolute path or a path relative to the program directory (for example `./lib/libmath.so`). Bare names rely on the host loader search path, which can resolve to an unintended library, and `..` segments are rejected.",
                    ),
                );
            }
        }
        let abi_ok = |ty: &Type| ty.is_ffi_scalar();
        // `Bytes` is accepted as a parameter only. A read-only borrowed
        // parameter (`borrow x: Bytes`) expands to two physical arguments
        // (`const unsigned char*`, `size_t`); a mutable caller-owned parameter
        // (`mutably borrow x: Bytes`) expands to a mutable pointer plus its
        // capacity and is updated in place, with the returned count validated
        // against that capacity.
        let abi_param_ok = |ty: &Type| abi_ok(ty) || matches!(ty, Type::Bytes);
        let mut mutable_buffer_count = 0usize;
        for p in params {
            let Some(ty_expr) = p.ty.as_ref() else {
                continue;
            };
            let ty = self.resolve_type_expr(ty_expr, &[]);
            if !abi_param_ok(&ty) {
                self.error(
                    "E0414",
                    "Unsupported foreign ABI type",
                    format!(
                        "Foreign parameter `{}` of `{}` has type `{}`, which has no defined C ABI representation.",
                        p.name, name, ty
                    ),
                    span,
                    Some(&format!(
                        "Supported foreign types are {}. Convert values explicitly before the call; ownership is never transferred implicitly.",
                        SUPPORTED
                    )),
                );
                continue;
            }
            if matches!(ty, Type::Bytes) {
                match p.ownership {
                    OwnershipMode::Borrow => {}
                    OwnershipMode::BorrowMut => {
                        mutable_buffer_count += 1;
                        if mutable_buffer_count > 1 {
                            self.error(
                                "E0414",
                                "Unsupported foreign ABI type",
                                format!(
                                    "Foreign function `{}` declares more than one mutable `Bytes` output buffer; only one is supported.",
                                    name
                                ),
                                span,
                                Some("Pass a single mutable `Bytes` buffer and combine outputs in the caller if needed."),
                            );
                        }
                    }
                    _ => {
                        self.error(
                            "E0414",
                            "Unsupported foreign ABI type",
                            format!(
                                "Foreign parameter `{}` of `{}` has type `Bytes`, which must be `borrow` (read-only span) or `mutably borrow` (output buffer).",
                                p.name, name
                            ),
                            span,
                            Some("Declare it as `borrow x: Bytes` or `mutably borrow x: Bytes`."),
                        );
                    }
                }
            }
        }
        if mutable_buffer_count > 0 {
            if let Some(ret_expr) = return_type {
                let ty = self.resolve_type_expr(ret_expr, &[]);
                if !matches!(ty, Type::Integer) {
                    self.error(
                        "E0414",
                        "Unsupported foreign ABI type",
                        format!(
                            "Foreign function `{}` has a mutable `Bytes` output buffer but returns `{}`, which cannot report the initialized length.",
                            name, ty
                        ),
                        span,
                        Some("A mutable output buffer requires an `Integer` return reporting the number of bytes written."),
                    );
                }
            } else {
                self.error(
                    "E0414",
                    "Unsupported foreign ABI type",
                    format!(
                        "Foreign function `{}` has a mutable `Bytes` output buffer but no return type to report the initialized length.",
                        name
                    ),
                    span,
                    Some("Declare the return type as `-> Integer`."),
                );
            }
        }
        if let Some(ret_expr) = return_type {
            let ty = self.resolve_type_expr(ret_expr, &[]);
            if !abi_ok(&ty) && !matches!(ty, Type::Unit) {
                self.error(
                    "E0414",
                    "Unsupported foreign ABI type",
                    format!(
                        "Foreign return type of `{}` is `{}`, which has no defined C ABI representation.",
                        name, ty
                    ),
                    span,
                    Some(&format!("Supported foreign types are {}.", SUPPORTED)),
                );
            }
        }
    }

    fn build_fn_sig(
        &mut self,
        f: &FnDecl,
        self_record: Option<&str>,
        impl_type_params: &[String],
    ) -> FnSig {
        let owner_type_params: Vec<String> = self_record
            .and_then(|name| {
                self.records
                    .get(name)
                    .map(|r| r.type_params.clone())
                    .or_else(|| self.choices.get(name).map(|c| c.type_params.clone()))
            })
            .unwrap_or_default();
        let mut all_type_params = owner_type_params.clone();
        for tp in impl_type_params {
            if !all_type_params.contains(tp) {
                all_type_params.push(tp.clone());
            }
        }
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
        let base_ret = f
            .return_type
            .as_ref()
            .map(|t| self.resolve_type_expr(t, &all_type_params))
            .unwrap_or(Type::Unit);
        let ret = if f.is_async {
            Type::Future(Box::new(base_ret))
        } else {
            base_ret
        };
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
                if name == "Self"
                    && let Some(self_ty) = &self.current_self_type
                {
                    return self_ty.clone();
                }
                if type_params.iter().any(|tp| tp == name) {
                    return Type::GenericParam(name.clone());
                }
                match name.as_str() {
                    "Integer" => Type::Integer,
                    "Float" => Type::Float,
                    "Boolean" => Type::Boolean,
                    "Character" => Type::Character,
                    "String" => Type::String,
                    "Bytes" => Type::Bytes,
                    "Handle" => Type::Handle,
                    "Signal" => {
                        let inner = generics
                            .first()
                            .map(|g| self.resolve_type_expr(g, type_params))
                            .unwrap_or_else(|| self.tctx.fresh_var());
                        Type::Signal(Box::new(inner))
                    }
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
                        self.check_map_key_type(&k, *span);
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
                    "TaskScope" => Type::TaskScope,
                    "CancellationToken" => Type::CancellationToken,
                    "Future" => {
                        let inner = generics
                            .first()
                            .map(|g| self.resolve_type_expr(g, type_params))
                            .unwrap_or_else(|| self.tctx.fresh_var());
                        Type::Future(Box::new(inner))
                    }
                    "FutureExecutor" => Type::FutureExecutor,
                    "Waker" => Type::Waker,
                    _ => {
                        let resolved_args: Vec<Type> = generics
                            .iter()
                            .map(|g| self.resolve_type_expr(g, type_params))
                            .collect();
                        let lookup = if let Some((qual, sym)) = name.split_once("::") {
                            self.resolve_module_symbol(Some(qual), sym, *span)
                        } else {
                            self.resolve_module_symbol(None, name, *span)
                        };
                        match lookup {
                            ModuleLookup::PrivateError | ModuleLookup::AmbiguousError => Type::Error,
                            ModuleLookup::MissingInModule(m) => {
                                self.error(
                                    "E0210",
                                    "Unknown type in module",
                                    format!("Type `{}` is not defined in module `{}`.", name, m),
                                    *span,
                                    None,
                                );
                                Type::Error
                            }
                            ModuleLookup::Found(canon) => {
                                if self.records.contains_key(&canon) {
                                    Type::Record {
                                        name: canon,
                                        type_args: resolved_args,
                                    }
                                } else if self.choices.contains_key(&canon) {
                                    Type::Choice {
                                        name: canon,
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
                            ModuleLookup::NotModuleSymbol => {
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
            | StmtKind::ChoiceDecl { .. }
            | StmtKind::TraitDecl { .. } => {}

            StmtKind::ConstDecl { name, ty, value } => {
                let val_ty = self.check_expr(value);
                let final_ty = if let Some(ann) = ty {
                    let active = self.active_type_params.clone();
                    let ann_ty = self.resolve_type_expr(ann, &active);
                    self.expect_type(&val_ty, &ann_ty, value.span, "constant declaration")
                } else {
                    val_ty
                };
                let canon = if self.scopes.len() == 1 {
                    self.decl_name_for(stmt.span, name)
                } else {
                    name.clone()
                };
                self.define_var(
                    canon,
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
                if *style == SyntaxStyle::Conventional && !*mutable && ty.is_none() {
                    let existing_opt = if let Some(info) = self.lookup_local_var(name).cloned() {
                        Some(info)
                    } else if let ModuleLookup::Found(canon) = self.resolve_module_symbol(None, name, stmt.span) {
                        self.scopes.first().and_then(|g| g.get(&canon)).cloned()
                    } else {
                        None
                    };
                    if let Some(existing) = existing_opt {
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
                }

                let final_ty = if let Some(ann) = ty {
                    let active = self.active_type_params.clone();
                    let ann_ty = self.resolve_type_expr(ann, &active);
                    let unified = self.expect_type(&val_ty, &ann_ty, value.span, "variable declaration");
                    self.verify_resolved_type_bounds(&unified, stmt.span);
                    unified
                } else {
                    val_ty
                };
                let canon = if self.scopes.len() == 1 {
                    self.decl_name_for(stmt.span, name)
                } else {
                    name.clone()
                };
                self.define_var(
                    canon,
                    VarInfo {
                        ty: final_ty,
                        mutable: *mutable,
                        is_const: false,
                        decl_span: stmt.span,
                    },
                );
            }

            StmtKind::LetPattern { pattern, ty, value } => {
                let val_ty = self.check_expr(value);
                let final_ty = if let Some(ann) = ty {
                    let active = self.active_type_params.clone();
                    let ann_ty = self.resolve_type_expr(ann, &active);
                    let unified = self.expect_type(&val_ty, &ann_ty, value.span, "destructuring binding");
                    self.verify_resolved_type_bounds(&unified, stmt.span);
                    unified
                } else {
                    val_ty
                };
                self.check_pattern(pattern, &final_ty);
            }

            StmtKind::Assign { target, op, value } => {
                let val_ty = self.check_expr(value);
                match target {
                    AssignTarget::Ident(name, span) => {
                        let existing_opt = if let Some(info) = self.lookup_local_var(name).cloned() {
                            Some(info)
                        } else {
                            match self.resolve_module_symbol(None, name, *span) {
                                ModuleLookup::PrivateError | ModuleLookup::AmbiguousError => {
                                    return;
                                }
                                ModuleLookup::Found(canon) => {
                                    self.scopes.first().and_then(|g| g.get(&canon)).cloned()
                                }
                                ModuleLookup::NotModuleSymbol | ModuleLookup::MissingInModule(_) => {
                                    self.scopes.first().and_then(|g| g.get(name)).cloned()
                                }
                            }
                        };
                        let Some(info) = existing_opt else {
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
                let canon = self.decl_name_for(stmt.span, &f.name);
                let sig = self.functions.get(&canon).cloned().unwrap();
                let bounds = f.generic_bounds.clone();
                let prev_fid = self.current_file_id;
                self.current_file_id = stmt.span.file_id.0;
                self.check_fn_body(f, &sig, &bounds);
                self.current_file_id = prev_fid;
            }

            StmtKind::ImplBlock {
                type_params,
                generic_bounds,
                trait_name,
                trait_args,
                target,
                target_args,
                methods,
            } => {
                let prev_fid = self.current_file_id;
                self.current_file_id = stmt.span.file_id.0;
                let impl_type_params: Vec<String> = type_params.clone();
                let impl_generic_bounds: GenericBounds = generic_bounds.clone();
                let canon_target = self.resolve_target_name_in_scope(target, stmt.span);
                let target_type_params: Vec<String> = self
                    .records
                    .get(&canon_target)
                    .map(|r| r.type_params.clone())
                    .or_else(|| self.choices.get(&canon_target).map(|c| c.type_params.clone()))
                    .unwrap_or_default();
                let type_scope: Vec<String> = target_type_params
                    .iter()
                    .chain(impl_type_params.iter())
                    .cloned()
                    .collect();
                let resolved_targs: Vec<Type> = target_args
                    .iter()
                    .map(|a| self.resolve_type_expr(a, &type_scope))
                    .collect();
                let target_self_concrete = if target_args.is_empty() {
                    self.make_self_type_for_target(&canon_target)
                } else if self.choices.contains_key(&canon_target) {
                    Type::Choice {
                        name: canon_target.clone(),
                        type_args: resolved_targs.clone(),
                    }
                } else {
                    Type::Record {
                        name: canon_target.clone(),
                        type_args: resolved_targs.clone(),
                    }
                };
                if !self.records.contains_key(&canon_target) && !self.choices.contains_key(&canon_target) {
                    self.error(
                        "E0210",
                        "Unknown `impl` target type",
                        format!("Type `{}` is not defined.", target),
                        stmt.span,
                        None,
                    );
                }
                let self_concrete = target_self_concrete.clone();
                let prev_self = self.current_self_type.replace(self_concrete.clone());
                let owner_bounds = self
                    .record_bounds
                    .get(&canon_target)
                    .or_else(|| self.choice_bounds.get(&canon_target))
                    .cloned()
                    .unwrap_or_default();

                if let Some(tr_name) = trait_name {
                    let canon_tr = self.resolve_target_name_in_scope(tr_name, stmt.span);
                    if let Some(tr_def) = self.traits.get(&canon_tr).cloned() {
                        let impl_names: HashSet<&str> =
                            methods.iter().map(|m| m.name.as_str()).collect();
                        let mut self_subst =
                            HashMap::from([("Self".to_string(), self_concrete.clone())]);
                        for (tp, ta) in tr_def.type_params.iter().zip(trait_args.iter()) {
                            self_subst.insert(
                                tp.clone(),
                                self.resolve_type_expr(ta, &type_scope),
                            );
                        }

                        for req_name in tr_def.methods.keys() {
                            if !impl_names.contains(req_name.as_str()) {
                                if let Some(def_body) = tr_def.default_bodies.get(req_name) {
                                    if let Some(sig) =
                                        self.methods.get(&(canon_target.clone(), req_name.clone())).cloned()
                                    {
                                        let def_fn = FnDecl {
                                            name: req_name.clone(),
                                            is_async: false,
                                            type_params: sig.type_params.clone(),
                                            generic_bounds: Vec::new(),
                                            params: sig
                                                .params
                                                .iter()
                                                .map(|(pn, own, _)| Param {
                                                    name: pn.clone(),
                                                    ownership: *own,
                                                    ty: None,
                                                    span: stmt.span,
                                                })
                                                .collect(),
                                            return_type: None,
                                            body: def_body.clone(),
                                            span: stmt.span,
                                        };
                                        let mut def_bounds = owner_bounds.clone();
                                        def_bounds.extend(impl_generic_bounds.clone());
                                        let mut def_body_fn = def_fn.clone();
                                        let mut def_tps = target_type_params.clone();
                                        for tp in &impl_type_params {
                                            if !def_tps.contains(tp) {
                                                def_tps.push(tp.clone());
                                            }
                                        }
                                        for tp in &sig.type_params {
                                            if !def_tps.contains(tp) {
                                                def_tps.push(tp.clone());
                                            }
                                        }
                                        def_body_fn.type_params = def_tps;
                                        self.check_fn_body(&def_body_fn, &sig, &def_bounds);
                                    }
                                } else {
                                    self.error(
                                        "E0223",
                                        "Missing required trait method",
                                        format!(
                                            "Implementation of trait `{}` for `{}` is missing required method `{}`.",
                                            tr_name, target, req_name
                                        ),
                                        stmt.span,
                                        Some(&format!("Implement `fn {}(...)` inside `impl {} for {}`.", req_name, tr_name, target)),
                                    );
                                }
                            }
                        }

                        for m in methods {
                            let Some(req_sig) = tr_def.methods.get(&m.name) else {
                                self.error(
                                    "E0223",
                                    "Method is not a member of trait",
                                    format!("Method `{}` is not declared in trait `{}`.", m.name, tr_name),
                                    m.span,
                                    None,
                                );
                                continue;
                            };
                            let Some(impl_sig) =
                                self.methods.get(&(canon_target.clone(), m.name.clone())).cloned()
                            else {
                                continue;
                            };
                            if impl_sig.params.len() != req_sig.params.len() {
                                self.error(
                                    "E0223",
                                    "Incompatible trait method arity",
                                    format!(
                                        "Method `{}` in `impl {} for {}` has {} parameter(s), expected {}.",
                                        m.name,
                                        tr_name,
                                        target,
                                        impl_sig.params.len(),
                                        req_sig.params.len()
                                    ),
                                    m.span,
                                    None,
                                );
                                continue;
                            }
                            for ((_, im_own, im_ty), (_, rq_own, rq_ty)) in
                                impl_sig.params.iter().zip(req_sig.params.iter())
                            {
                                if im_own != rq_own {
                                    self.error(
                                        "E0223",
                                        "Incompatible parameter ownership in trait method",
                                        format!(
                                            "Parameter ownership mismatch for method `{}` in `impl {} for {}`.",
                                            m.name, tr_name, target
                                        ),
                                        m.span,
                                        None,
                                    );
                                }
                                let req_sub = rq_ty.substitute(&self_subst);
                                if !types_signature_compatible(&self.tctx, im_ty, &req_sub) {
                                    self.error(
                                        "E0223",
                                        "Incompatible parameter type in trait method",
                                        format!(
                                            "Method `{}` in `impl {} for {}` has parameter type `{}`, expected `{}`.",
                                            m.name, tr_name, target, im_ty, req_sub
                                        ),
                                        m.span,
                                        None,
                                    );
                                }
                            }
                            let req_ret = req_sig.ret.substitute(&self_subst);
                            if !types_signature_compatible(&self.tctx, &impl_sig.ret, &req_ret) {
                                self.error(
                                    "E0223",
                                    "Incompatible return type in trait method",
                                    format!(
                                        "Method `{}` in `impl {} for {}` returns `{}`, expected `{}`.",
                                        m.name, tr_name, target, impl_sig.ret, req_ret
                                    ),
                                    m.span,
                                    None,
                                );
                            }
                        }
                    } else {
                        self.error(
                            "E0210",
                            "Unknown trait",
                            format!("Trait `{}` is not defined.", tr_name),
                            stmt.span,
                            None,
                        );
                    }
                }

                for m in methods {
                    if let Some(sig) = self.methods.get(&(canon_target.clone(), m.name.clone())).cloned() {
                        let mut combined_bounds = owner_bounds.clone();
                        combined_bounds.extend(impl_generic_bounds.clone());
                        for (tp, bs) in &m.generic_bounds {
                            combined_bounds.push((tp.clone(), bs.clone()));
                        }
                        let mut body_fn = m.clone();
                        body_fn.type_params = sig.type_params.clone();
                        self.check_fn_body(&body_fn, &sig, &combined_bounds);
                    }
                }
                self.current_self_type = prev_self;
                self.current_file_id = prev_fid;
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
                let elem_ty = match self.iterable_element_type(&it_ty) {
                    Type::List(t) => *t,
                    Type::Set(t) => *t,
                    Type::Map(k, v) => Type::Tuple(vec![*k, *v]),
                    Type::String => Type::Character,
                    Type::Error => Type::Error,
                    other => {
                        self.error(
                            "E0214",
                            "Expression is not iterable",
                            format!("Cannot iterate over value of type `{}`.", other),
                            iterable.span,
                            Some("`For each` expects a `List`, `Set`, `Map`, `Range` (`a..b`), or `String`."),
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

            StmtKind::ForEachPattern {
                pattern,
                iterable,
                body,
            } => {
                let it_ty = self.check_expr(iterable);
                let elem_ty = match self.iterable_element_type(&it_ty) {
                    Type::List(t) => *t,
                    Type::Set(t) => *t,
                    Type::Map(k, v) => Type::Tuple(vec![*k, *v]),
                    Type::String => Type::Character,
                    Type::Error => Type::Error,
                    other => {
                        self.error(
                            "E0214",
                            "Expression is not iterable",
                            format!("Cannot iterate over value of type `{}`.", other),
                            iterable.span,
                            Some("`For each` expects a `List`, `Set`, `Map`, `Range` (`a..b`), or `String`."),
                        );
                        Type::Error
                    }
                };
                self.loop_depth += 1;
                self.push_scope();
                self.check_pattern(pattern, &elem_ty);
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

    fn check_fn_body(&mut self, f: &FnDecl, sig: &FnSig, generic_bounds: &[(String, Vec<TraitBound>)]) {
        let prev_ret = self.current_return_type.clone();
        let prev_bounds = self.current_generic_bounds.clone();
        let prev_active = self.active_generic_bounds.clone();
        let prev_async = self.in_async_depth;
        self.in_async_depth = if f.is_async { 1 } else { 0 };
        let body_expected_ret = if f.is_async {
            match self.tctx.resolve(&sig.ret) {
                Type::Future(inner) => *inner,
                other => other,
            }
        } else {
            sig.ret.clone()
        };
        self.current_return_type = Some(body_expected_ret.clone());
        let mut active_bounds: HashMap<String, Vec<String>> = HashMap::new();
        let own_subst = self.fn_param_subst(f);
        let mut active_declared: HashMap<String, Vec<TraitBound>> = HashMap::new();
        for (tp, bs) in generic_bounds {
            let entry: &mut Vec<TraitBound> = active_declared.entry(tp.clone()).or_default();
            for b in bs {
                let already = entry.iter().any(|e| e.name == b.name && e.args == b.args);
                if !already {
                    entry.push(b.clone());
                }
            }
            let ids: &mut Vec<String> = active_bounds.entry(tp.clone()).or_default();
            for b in bs {
                let id = self.canon_bound_identity(b, &own_subst);
                if !ids.contains(&id) {
                    ids.push(id);
                }
            }
        }
        self.active_generic_bounds = active_declared.clone();
        self.current_generic_bounds = active_bounds;
        let prev_type_params = std::mem::take(&mut self.active_type_params);
        self.active_type_params = f.type_params.clone();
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
        if f.is_async && body_expected_ret != Type::Unit && !stmt_list_has_return(&f.body) {
            if let Some(Stmt { kind: StmtKind::Expr(tail), .. }) = f.body.last() {
                if let Some(tail_ty) = self.expr_types.get(&Self::span_key(tail.span)).cloned() {
                    self.expect_type(&tail_ty, &body_expected_ret, tail.span, "async function return value");
                }
            } else {
                self.error(
                    "E0202",
                    "Missing return value in async function",
                    format!("Async function `{}` must return `{}`.", f.name, body_expected_ret),
                    f.span,
                    None,
                );
            }
        }
        self.pop_scope();
        self.in_async_depth = prev_async;
        self.current_return_type = prev_ret;
        self.current_generic_bounds = prev_bounds;
        self.active_generic_bounds = prev_active;
        self.active_type_params = prev_type_params;
    }

    /// Checks an expression, using an expected type as a hint where it can make
    /// inference more precise without guessing. Currently this gives closure
    /// parameters the types declared by a callee's function-typed parameter.
    fn check_expr_with_hint(&mut self, expr: &Expr, hint: &Type) -> Type {
        if let ExprKind::Lambda {
            params,
            return_type,
            body,
        } = &expr.kind
            && let Type::Function {
                params: expected,
                ret,
            } = self.tctx.resolve(hint)
            && expected.len() == params.len()
        {
            let prev_ret = self.current_return_type.clone();
            let prev_async = self.in_async_depth;
            self.in_async_depth = 0;
            let resolved_ret_hint = return_type
                .as_ref()
                .map(|t| {
                    let active = self.active_type_params.clone();
                    self.resolve_type_expr(t, &active)
                })
                .unwrap_or_else(|| (*ret).clone());
            self.push_scope();
            for (param, ty) in params.iter().zip(expected.iter()) {
                let declared = param
                    .ty
                    .as_ref()
                    .map(|t| {
                        let active = self.active_type_params.clone();
                        self.resolve_type_expr(t, &active)
                    })
                    .unwrap_or_else(|| ty.clone());
                self.define_var(
                    param.name.clone(),
                    VarInfo {
                        ty: declared,
                        mutable: false,
                        is_const: false,
                        decl_span: param.span,
                    },
                );
            }
            self.current_return_type = Some(resolved_ret_hint.clone());
            let body_ty = self.check_expr(body);
            self.pop_scope();
            self.in_async_depth = prev_async;
            self.current_return_type = prev_ret;
            if !expr_has_return(body) {
                self.expect_type(&body_ty, &resolved_ret_hint, body.span, "lambda result");
            }
            let fn_ty = Type::Function {
                params: expected,
                ret: Box::new(self.tctx.resolve(&resolved_ret_hint)),
            };
            self.expr_types.insert(Self::span_key(expr.span), fn_ty.clone());
            return fn_ty;
        }
        self.check_expr(expr)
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
                if let Some(info) = self.lookup_local_var(name) {
                    info.ty.clone()
                } else {
                    match self.resolve_module_symbol(None, name, expr.span) {
                        ModuleLookup::PrivateError | ModuleLookup::AmbiguousError => Type::Error,
                        ModuleLookup::Found(canon) => {
                            if let Some(info) = self.scopes.first().and_then(|g| g.get(&canon)) {
                                info.ty.clone()
                            } else if let Some(sig) = self.functions.get(&canon) {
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
                        ModuleLookup::NotModuleSymbol | ModuleLookup::MissingInModule(_) => {
                            if let Some(info) = self.scopes.first().and_then(|g| g.get(name)) {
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
                    }
                }
            }
            ExprKind::Path(segments) => {
                let joined = segments.join("::");
                if let Some(info) = self.lookup_local_var(&joined) {
                    info.ty.clone()
                } else if segments.len() >= 2 && self.is_imported_module_qualifier(&segments[0]) {
                    if segments.len() == 2 {
                        match self.resolve_module_symbol(Some(&segments[0]), &segments[1], expr.span) {
                            ModuleLookup::PrivateError | ModuleLookup::AmbiguousError => Type::Error,
                            ModuleLookup::MissingInModule(m) => {
                                self.error(
                                    "E0201",
                                    "Undefined module member",
                                    format!("Module `{}` does not define `{}`.", m, segments[1]),
                                    expr.span,
                                    None,
                                );
                                Type::Error
                            }
                            ModuleLookup::Found(canon) => {
                                if let Some(info) = self.scopes.first().and_then(|g| g.get(&canon)) {
                                    info.ty.clone()
                                } else if let Some(sig) = self.functions.get(&canon) {
                                    Type::Function {
                                        params: sig.params.iter().map(|p| p.2.clone()).collect(),
                                        ret: Box::new(sig.ret.clone()),
                                    }
                                } else {
                                    self.error(
                                        "E0201",
                                        "Undefined module value",
                                        format!("`{}` in module `{}` is not a value or function.", segments[1], segments[0]),
                                        expr.span,
                                        None,
                                    );
                                    Type::Error
                                }
                            }
                            ModuleLookup::NotModuleSymbol => Type::Error,
                        }
                    } else if segments.len() == 3 {
                        match self.resolve_module_symbol(Some(&segments[0]), &segments[1], expr.span) {
                            ModuleLookup::PrivateError | ModuleLookup::AmbiguousError => Type::Error,
                            ModuleLookup::Found(canon_choice) => {
                                if let Some(choice) = self.choices.get(&canon_choice).cloned() {
                                    let var_name = &segments[2];
                                    if let Some(v) = choice.variants.iter().find(|v| &v.name == var_name) {
                                        self.resolved_symbols.insert(
                                            Self::span_key3(expr.span),
                                            format!("{}::{}", canon_choice, var_name),
                                        );
                                        let subst: HashMap<String, Type> = choice
                                            .type_params
                                            .iter()
                                            .map(|tp| (tp.clone(), self.tctx.fresh_var()))
                                            .collect();
                                        let choice_ty = Type::Choice {
                                            name: canon_choice,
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
                                            format!("Choice `{}` has no variant `{}`.", segments[1], var_name),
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
                            _ => {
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
                } else if let Some(sig) = self.functions.get(&joined) {
                    Type::Function {
                        params: sig.params.iter().map(|p| p.2.clone()).collect(),
                        ret: Box::new(sig.ret.clone()),
                    }
                } else if segments.len() == 2 {
                    let choice_name = &segments[0];
                    let var_name = &segments[1];
                    let resolved_choice = match self.resolve_module_symbol(None, choice_name, expr.span) {
                        ModuleLookup::PrivateError | ModuleLookup::AmbiguousError => {
                            return Type::Error;
                        }
                        ModuleLookup::Found(c) => {
                            if c != *choice_name {
                                self.resolved_symbols.insert(
                                    Self::span_key3(expr.span),
                                    format!("{}::{}", c, var_name),
                                );
                            }
                            c
                        }
                        _ => choice_name.clone(),
                    };
                    if let Some(choice) = self.choices.get(&resolved_choice).cloned() {
                        if let Some(v) = choice.variants.iter().find(|v| &v.name == var_name) {
                            let subst: HashMap<String, Type> = choice
                                .type_params
                                .iter()
                                .map(|tp| (tp.clone(), self.tctx.fresh_var()))
                                .collect();
                            let choice_ty = Type::Choice {
                                name: resolved_choice,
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
                // Reading through a reference is allowed: `items[0]` on a `borrow`
                // parameter indexes the borrowed collection.
                let mut ot = self.tctx.resolve(&ot);
                while let Type::Reference { inner, .. } = ot {
                    ot = self.tctx.resolve(&inner);
                }
                match ot {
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
                self.check_map_key_type(&kt, expr.span);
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
                let canon_name = match if let Some((qual, sym)) = name.split_once("::") {
                    self.resolve_module_symbol(Some(qual), sym, expr.span)
                } else {
                    self.resolve_module_symbol(None, name, expr.span)
                } {
                    ModuleLookup::PrivateError | ModuleLookup::AmbiguousError => {
                        return Type::Error;
                    }
                    ModuleLookup::MissingInModule(m) => {
                        self.error(
                            "E0210",
                            "Undefined record type in module",
                            format!("Record `{}` is not defined in module `{}`.", name, m),
                            expr.span,
                            None,
                        );
                        return Type::Error;
                    }
                    ModuleLookup::Found(canon) => canon,
                    ModuleLookup::NotModuleSymbol => name.clone(),
                };
                if let Some(rec) = self.records.get(&canon_name).cloned() {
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
                    let rec_ty = Type::Record {
                        name: canon_name,
                        type_args: rec
                            .type_params
                            .iter()
                            .map(|tp| self.tctx.resolve(&subst[tp]))
                            .collect(),
                    };
                    self.verify_resolved_type_bounds(&rec_ty, expr.span);
                    rec_ty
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
                    if let Some(guard) = &arm.guard {
                        let gty = self.check_expr(guard);
                        self.expect_type(&gty, &Type::Boolean, guard.span, "`match` guard");
                    }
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
            ExprKind::Move(inner) => self.check_expr(inner),
            ExprKind::Clone(inner) => {
                let inner_ty = self.check_expr(inner);
                let resolved = self.tctx.resolve(&inner_ty);
                if resolved.contains_handle_deep(&self.records, &self.choices) {
                    self.error(
                        "E0232",
                        "Cannot duplicate a foreign handle",
                        format!(
                            "`{}` contains an opaque foreign handle, which cannot be cloned: a handle identifies exactly one foreign resource and must be consumed once.",
                            resolved
                        ),
                        expr.span,
                        Some("Move the handle into its release call instead of cloning it."),
                    );
                    Type::Error
                } else {
                    inner_ty
                }
            }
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
                let prev_async = self.in_async_depth;
                self.in_async_depth = 0;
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
                self.in_async_depth = prev_async;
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
                    Type::Future(res) => {
                        if self.in_async_depth == 0 {
                            self.error(
                                "E0220",
                                "`await` on `Future` outside async context",
                                "Awaiting a `Future<T>` is only allowed inside an `async fn` or `async { ... }` block.",
                                expr.span,
                                Some("Wrap this call in `async { ... }` or drive the future via `async::block_on(fut)` or `FutureExecutor`."),
                            );
                            Type::Error
                        } else {
                            *res
                        }
                    }
                    Type::Error => Type::Error,
                    other => {
                        self.error(
                            "E0220",
                            "Invalid `await` target",
                            format!("`await` expects `Task<T>` or `Future<T>`, found `{}`.", other),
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
                let bound_name = if self.scopes.len() == 1 {
                    self.decl_name_for(*span, name)
                } else {
                    name.clone()
                };
                self.define_var(
                    bound_name,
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
            Pattern::Tuple(elems, span) => {
                match &resolved {
                    Type::Tuple(elem_tys) => {
                        if elems.len() != elem_tys.len() {
                            self.error(
                                "E0221",
                                "Tuple pattern arity mismatch",
                                format!(
                                    "Tuple pattern expects {} element(s), but value has {}.",
                                    elems.len(),
                                    elem_tys.len()
                                ),
                                *span,
                                None,
                            );
                        } else {
                            for (p, ety) in elems.iter().zip(elem_tys.iter()) {
                                self.check_pattern(p, ety);
                            }
                        }
                    }
                    Type::Any | Type::TypeVar(_) | Type::Error => {
                        let unknown_elem = if matches!(resolved, Type::Error) {
                            Type::Error
                        } else {
                            Type::Any
                        };
                        for p in elems {
                            self.check_pattern(p, &unknown_elem);
                        }
                    }
                    other => {
                        self.error(
                            "E0221",
                            "Invalid tuple pattern",
                            format!("Cannot destructure value of type `{}` as tuple pattern.", other),
                            *span,
                            None,
                        );
                    }
                }
            }
            Pattern::Record { name, fields, span } => {
                let canon_name = match if let Some((qual, sym)) = name.split_once("::") {
                    self.resolve_module_symbol(Some(qual), sym, *span)
                } else {
                    self.resolve_module_symbol(None, name, *span)
                } {
                    ModuleLookup::PrivateError | ModuleLookup::AmbiguousError => return,
                    ModuleLookup::MissingInModule(m) => {
                        self.error(
                            "E0210",
                            "Unknown record in pattern",
                            format!("Record `{}` is not defined in module `{}`.", name, m),
                            *span,
                            None,
                        );
                        return;
                    }
                    ModuleLookup::Found(canon) => canon,
                    ModuleLookup::NotModuleSymbol => name.clone(),
                };
                let Some(rec_def) = self.records.get(&canon_name).cloned() else {
                    self.error(
                        "E0210",
                        "Unknown record in pattern",
                        format!("Record `{}` is not defined.", name),
                        *span,
                        None,
                    );
                    return;
                };
                let type_args = match &resolved {
                    Type::Record {
                        name: rname,
                        type_args,
                    } if rname == &canon_name => type_args.clone(),
                    Type::Any | Type::TypeVar(_) => {
                        rec_def.type_params.iter().map(|_| self.tctx.fresh_var()).collect()
                    }
                    Type::Error => return,
                    other => {
                        self.error(
                            "E0202",
                            "Record pattern type mismatch",
                            format!("Expected record `{}` in pattern, found `{}`.", name, other),
                            *span,
                            None,
                        );
                        return;
                    }
                };
                let subst: HashMap<String, Type> = rec_def
                    .type_params
                    .iter()
                    .zip(type_args.iter())
                    .map(|(p, a)| (p.clone(), a.clone()))
                    .collect();
                for (fname, fpat) in fields {
                    if let Some((_, fty)) = rec_def.fields.iter().find(|(n, _)| n == fname) {
                        let sub_fty = fty.substitute(&subst);
                        self.check_pattern(fpat, &sub_fty);
                    } else {
                        self.error(
                            "E0211",
                            "Unknown field in record pattern",
                            format!("Record `{}` has no field `{}`.", name, fname),
                            *span,
                            None,
                        );
                    }
                }
            }
            Pattern::Variant { path, bindings, span } => {
                let var_name = path.last().cloned().unwrap_or_default();
                let (choice_name, type_args) = if path.len() == 3
                    && self.is_imported_module_qualifier(&path[0])
                {
                    match self.resolve_module_symbol(Some(&path[0]), &path[1], *span) {
                        ModuleLookup::PrivateError | ModuleLookup::AmbiguousError => return,
                        ModuleLookup::Found(canon_c) => {
                            self.resolved_symbols.insert(
                                Self::span_key3(*span),
                                format!("{}::{}", canon_c, var_name),
                            );
                            let targs = match &resolved {
                                Type::Choice { name, type_args } if name == &canon_c => {
                                    type_args.clone()
                                }
                                _ => vec![],
                            };
                            (canon_c, targs)
                        }
                        _ => ("".to_string(), vec![]),
                    }
                } else if path.len() >= 2 {
                    let canon_c = match self.resolve_module_symbol(None, &path[0], *span) {
                        ModuleLookup::PrivateError | ModuleLookup::AmbiguousError => return,
                        ModuleLookup::Found(c) => {
                            if c != path[0] {
                                self.resolved_symbols.insert(
                                    Self::span_key3(*span),
                                    format!("{}::{}", c, var_name),
                                );
                            }
                            c
                        }
                        _ => path[0].clone(),
                    };
                    let targs = match &resolved {
                        Type::Choice { name, type_args } if name == &canon_c => type_args.clone(),
                        Type::Option(t) if canon_c == "Option" => vec![(**t).clone()],
                        Type::Result(o, e) if canon_c == "Result" => {
                            vec![(**o).clone(), (**e).clone()]
                        }
                        _ => vec![],
                    };
                    (canon_c, targs)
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

    fn check_async_block(&mut self, args: &[Expr], span: Span) -> Type {
        let Some(Expr {
            kind: ExprKind::Lambda { body, .. },
            span: lam_span,
        }) = args.first()
        else {
            return Type::Future(Box::new(Type::Error));
        };
        let prev_async = self.in_async_depth;
        let prev_ret = self.current_return_type.clone();
        self.in_async_depth += 1;
        let inner_ret_var = self.tctx.fresh_var();
        self.current_return_type = Some(inner_ret_var.clone());
        let body_ty = self.check_expr(body);
        self.in_async_depth = prev_async;
        self.current_return_type = prev_ret;
        let final_inner = if expr_has_return(body) {
            self.tctx.resolve(&inner_ret_var)
        } else {
            self.expect_type(&body_ty, &inner_ret_var, body.span, "async block")
        };
        let lam_ty = Type::Function {
            params: Vec::new(),
            ret: Box::new(final_inner.clone()),
        };
        self.expr_types.insert(Self::span_key(*lam_span), lam_ty);
        self.verify_resolved_type_bounds(&final_inner, span);
        Type::Future(Box::new(self.tctx.resolve(&final_inner)))
    }

    fn check_call(&mut self, callee: &Expr, args: &[Expr], span: Span) -> Type {
        if let ExprKind::Path(p) = &callee.kind
            && p.len() == 1
            && p[0] == "__syla_async_block"
        {
            return self.check_async_block(args, span);
        }

        // Direct named function or path
        let direct_name: Option<String> = match &callee.kind {
            ExprKind::Ident(n) => {
                if self.lookup_local_var(n).is_some() {
                    None
                } else {
                    match self.resolve_module_symbol(None, n, callee.span) {
                        ModuleLookup::PrivateError | ModuleLookup::AmbiguousError => {
                            return Type::Error;
                        }
                        ModuleLookup::Found(canon) => Some(canon),
                        _ => Some(n.clone()),
                    }
                }
            }
            ExprKind::Path(p) => {
                if p.len() == 2 && self.is_imported_module_qualifier(&p[0]) {
                    match self.resolve_module_symbol(Some(&p[0]), &p[1], callee.span) {
                        ModuleLookup::PrivateError | ModuleLookup::AmbiguousError => {
                            return Type::Error;
                        }
                        ModuleLookup::MissingInModule(m) => {
                            self.error(
                                "E0201",
                                "Undefined module function",
                                format!("Function `{}` is not defined in module `{}`.", p[1], m),
                                span,
                                None,
                            );
                            return Type::Error;
                        }
                        ModuleLookup::Found(canon) => Some(canon),
                        ModuleLookup::NotModuleSymbol => Some(p.join("::")),
                    }
                } else {
                    Some(p.join("::"))
                }
            }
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

                if sig.params.len() != args.len() {
                    self.error(
                        "E0208",
                        "Wrong number of arguments",
                        format!(
                            "Function `{}` expects {} argument(s), but {} were supplied.",
                            fname,
                            sig.params.len(),
                            args.len()
                        ),
                        span,
                        None,
                    );
                    let arg_types: Vec<Type> =
                        args.iter().map(|a| self.check_expr(a)).collect();
                    let _ = arg_types;
                    return sig.ret;
                }

                let mut subst: HashMap<String, Type> = sig
                    .type_params
                    .iter()
                    .map(|tp| (tp.clone(), self.tctx.fresh_var()))
                    .collect();
                let mut arg_types: Vec<Type> = Vec::with_capacity(args.len());
                for ((_, param_mode, expected), arg_expr) in
                    sig.params.iter().zip(args.iter())
                {
                    let exp_sub = expected.substitute(&subst);
                    // Bidirectional checking: a closure argument learns its parameter
                    // types from the parameter's declared function type, so generic
                    // higher-order calls do not need explicit closure annotations.
                    let hint = self.tctx.resolve(&exp_sub);
                    let arg_ty = self.check_expr_with_hint(arg_expr, &hint);
                    arg_types.push(arg_ty.clone());
                    let resolved_arg = self.tctx.resolve(&arg_ty);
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
                if let Some(bounds) = self.fn_bounds.get(&fname).cloned() {
                    self.verify_generic_bounds(&bounds, &subst, span);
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
                    "TaskScope::run" | "TaskScope::run_limited" => {
                        let resolved_ret = self.tctx.resolve(&sig.ret.substitute(&subst));
                        if let Type::Result(ok, _) = &resolved_ret
                            && matches!(self.tctx.resolve(ok), Type::TaskScope)
                        {
                            self.error(
                                "E0306",
                                "TaskScope cannot escape its lexical scope",
                                "Returning `TaskScope` from `TaskScope::run` would allow child tasks to outlive the scope.",
                                span,
                                Some("Return computed values or results instead of the scope handle."),
                            );
                        }
                        resolved_ret
                    }
                    _ => self.tctx.resolve(&sig.ret.substitute(&subst)),
                };
            }

        // Fallback: call via function-typed variable/closure
        let arg_types: Vec<Type> = args.iter().map(|a| self.check_expr(a)).collect();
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
                let resolved_ret = self.tctx.resolve(&ret);
                self.verify_resolved_type_bounds(&resolved_ret, span);
                resolved_ret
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
        let prev_async = self.in_async_depth;
        self.in_async_depth = 0;
        let mut p_types = Vec::new();
        let active = self.active_type_params.clone();
        self.push_scope();
        for (i, p) in params.iter().enumerate() {
            let pt = p
                .ty
                .as_ref()
                .map(|t| self.resolve_type_expr(t, &active))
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
        let expected_ret = return_type.map(|t| self.resolve_type_expr(t, &active));
        let inferred_ret_var = if expected_ret.is_none() {
            Some(self.tctx.fresh_var())
        } else {
            None
        };
        self.current_return_type = expected_ret.clone().or_else(|| inferred_ret_var.clone());
        let body_ty = self.check_expr(body);
        self.pop_scope();
        self.in_async_depth = prev_async;
        self.current_return_type = prev_ret;
        let final_ret = if let Some(exp) = expected_ret {
            if !expr_has_return(body) {
                self.expect_type(&body_ty, &exp, body.span, "lambda body")
            } else {
                self.tctx.resolve(&exp)
            }
        } else if let Some(ret_v) = inferred_ret_var {
            if expr_has_return(body) {
                self.tctx.resolve(&ret_v)
            } else {
                self.expect_type(&body_ty, &ret_v, body.span, "lambda body")
            }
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
            (Type::List(elem), "map" | "filter" | "any" | "all" | "find") => Some(vec![(**elem).clone()]),
            (Type::Option(elem), "map" | "and_then") => Some(vec![(**elem).clone()]),
            (Type::Result(ok, _), "map" | "and_then") => Some(vec![(**ok).clone()]),
            (Type::Result(_, err), "map_err") => Some(vec![(**err).clone()]),
            _ => None,
        };

        let mut arg_types: Vec<Type> = Vec::with_capacity(args.len());
        for (i, a) in args.iter().enumerate() {
            if i == 0
                && let (Some(hints), ExprKind::Lambda { params, return_type, body }) =
                    (&lambda_hint, &a.kind)
            {
                let ty = self.check_lambda(params, return_type.as_ref(), body, Some(hints));
                self.record_expr_type(a.span, &ty);
                arg_types.push(ty);
                continue;
            }
            if i == 1
                && method == "fold"
                && let (Type::List(elem), ExprKind::Lambda { params, return_type, body }) =
                    (&inner, &a.kind)
            {
                let acc_hint = self.tctx.resolve(&arg_types[0]);
                let hints = vec![acc_hint, (**elem).clone()];
                let ty = self.check_lambda(params, return_type.as_ref(), body, Some(&hints));
                self.record_expr_type(a.span, &ty);
                arg_types.push(ty);
                continue;
            }
            arg_types.push(self.check_expr(a));
        }

        if let Type::GenericParam(gp) = &inner
            && let Some(bound_identity_subst) = self.fn_param_subst_for(gp)
            && let Some(bound_traits) = self.current_generic_bounds.get(gp).cloned()
        {
            let gp_declared = self
                .active_generic_bounds
                .get(gp)
                .cloned()
                .unwrap_or_default();
            for tr in &bound_traits {
                let tr_base = Self::bound_base_name(tr);
                let Some(tr_sig) = self
                    .traits
                    .get(tr_base)
                    .and_then(|td| td.methods.get(method))
                    .cloned()
                else {
                    continue;
                };
                {
                    let mut subst = HashMap::from([("Self".to_string(), inner.clone())]);
                    // Bind the trait's type parameters from the exact
                    // declared bound when one exists, so the method
                    // signature is the concrete instantiation the caller
                    // promised, not a fresh inference variable.
                    let decl_bound = gp_declared.iter().find(|b| {
                        let id = self.canon_bound_identity(b, &bound_identity_subst);
                        Self::bound_base_name(&id) == tr_base
                    });
                    let tr_tparams: Vec<String> = self
                        .traits
                        .get(tr_base)
                        .map(|d| d.type_params.clone())
                        .unwrap_or_default();
                    if let Some(decl) = decl_bound {
                        let arg_params: Vec<String> =
                            bound_identity_subst.keys().cloned().collect();
                        for (tp, arg) in tr_tparams.iter().zip(decl.args.iter()) {
                            let arg_ty = self.resolve_type_expr(arg, &arg_params);
                            subst.insert(
                                tp.clone(),
                                arg_ty.substitute(&bound_identity_subst),
                            );
                        }
                    }
                    for tp in &tr_sig.type_params {
                        subst
                            .entry(tp.clone())
                            .or_insert_with(|| self.tctx.fresh_var());
                    }
                    let explicit_params: Vec<_> =
                        tr_sig.params.iter().filter(|(n, _, _)| n != "self").collect();
                    if explicit_params.len() != arg_types.len() {
                        self.error(
                            "E0208",
                            "Wrong number of method arguments",
                            format!(
                                "Trait method `{}.{}` expects {} argument(s), got {}.",
                                tr,
                                method,
                                explicit_params.len(),
                                arg_types.len()
                            ),
                            span,
                            None,
                        );
                        return self.tctx.resolve(&tr_sig.ret.substitute(&subst));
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
                        self.expect_type(&effective_arg, &exp_sub, aexpr.span, "trait method argument");
                    }
                    return self.tctx.resolve(&tr_sig.ret.substitute(&subst));
                }
            }
            self.error(
                "E0211",
                "Unknown method on generic type parameter",
                format!(
                    "Type parameter `{}` with trait bound(s) `{}` has no method `{}`.",
                    gp,
                    bound_traits.join(" + "),
                    method
                ),
                span,
                None,
            );
            return Type::Error;
        }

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
                if let Some((iparams, pattern_args, impl_bounds)) = self
                    .method_receiver_args
                    .get(&(name.clone(), method.to_string()))
                    .cloned()
                {
                    for (pat, act) in pattern_args.iter().zip(type_args.iter()) {
                        let actual = self.tctx.resolve(act);
                        self.unify_impl_pattern(pat, &actual, &iparams, &mut subst);
                    }
                    for (param, bs) in &impl_bounds {
                        if bs.is_empty() {
                            continue;
                        }
                        let synthetic = vec![(param.clone(), bs.clone())];
                        self.verify_generic_bounds(&synthetic, &subst, span);
                    }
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
                "split_once" => {
                    if self.expect_method_arity("String", method, 1, arg_types.len(), span) {
                        self.expect_type(&arg_types[0], &Type::String, args[0].span, "split separator");
                    }
                    Type::Option(Box::new(Type::Tuple(vec![Type::String, Type::String])))
                }
                _ => {
                    self.error("E0211", "Unknown String method", format!("`String` has no method `{}`.", method), span, None);
                    Type::Error
                }
            },
            Type::Bytes => match method {
                "len" => {
                    self.expect_method_arity("Bytes", method, 0, arg_types.len(), span);
                    Type::Integer
                }
                "is_empty" => {
                    self.expect_method_arity("Bytes", method, 0, arg_types.len(), span);
                    Type::Boolean
                }
                "get" => {
                    if self.expect_method_arity("Bytes", method, 1, arg_types.len(), span) {
                        self.expect_type(&arg_types[0], &Type::Integer, args[0].span, "byte index");
                    }
                    Type::Option(Box::new(Type::Integer))
                }
                "slice" => {
                    if self.expect_method_arity("Bytes", method, 2, arg_types.len(), span) {
                        self.expect_type(&arg_types[0], &Type::Integer, args[0].span, "slice start");
                        self.expect_type(&arg_types[1], &Type::Integer, args[1].span, "slice end");
                    }
                    Type::Result(Box::new(Type::Bytes), Box::new(Type::String))
                }
                "concat" => {
                    if self.expect_method_arity("Bytes", method, 1, arg_types.len(), span) {
                        self.expect_type(&arg_types[0], &Type::Bytes, args[0].span, "bytes argument");
                    }
                    Type::Bytes
                }
                "to_text" => {
                    self.expect_method_arity("Bytes", method, 0, arg_types.len(), span);
                    Type::Result(Box::new(Type::String), Box::new(Type::String))
                }
                "hex" => {
                    self.expect_method_arity("Bytes", method, 0, arg_types.len(), span);
                    Type::String
                }
                _ => {
                    self.error("E0211", "Unknown Bytes method", format!("`Bytes` has no method `{}`.", method), span, None);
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
                "first" | "last" => {
                    self.expect_method_arity("List", method, 0, arg_types.len(), span);
                    Type::Option(elem)
                }
                "get" => {
                    if self.expect_method_arity("List", method, 1, arg_types.len(), span) {
                        self.expect_type(&arg_types[0], &Type::Integer, args[0].span, "list index");
                    }
                    Type::Option(elem)
                }
                "slice" => {
                    if self.expect_method_arity("List", method, 2, arg_types.len(), span) {
                        self.expect_type(&arg_types[0], &Type::Integer, args[0].span, "slice start");
                        self.expect_type(&arg_types[1], &Type::Integer, args[1].span, "slice end");
                    }
                    Type::List(elem)
                }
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
                "fold" => {
                    let acc_ty = if arg_types.is_empty() {
                        self.tctx.fresh_var()
                    } else {
                        self.tctx.resolve(&arg_types[0])
                    };
                    if self.expect_method_arity("List", method, 2, arg_types.len(), span) {
                        let expected_fn = Type::Function {
                            params: vec![acc_ty.clone(), (*elem).clone()],
                            ret: Box::new(acc_ty.clone()),
                        };
                        let res = self.expect_type(&arg_types[1], &expected_fn, args[1].span, "`List.fold` accumulator function");
                        if let Type::Function { ret, .. } = self.tctx.resolve(&res) {
                            return *ret;
                        }
                    }
                    self.tctx.resolve(&acc_ty)
                }
                "any" | "all" => {
                    if self.expect_method_arity("List", method, 1, arg_types.len(), span) {
                        let expected_fn = Type::Function {
                            params: vec![*elem],
                            ret: Box::new(Type::Boolean),
                        };
                        self.expect_type(&arg_types[0], &expected_fn, args[0].span, "`List` predicate");
                    }
                    Type::Boolean
                }
                "find" => {
                    let el_resolved = self.tctx.resolve(&elem);
                    if self.expect_method_arity("List", method, 1, arg_types.len(), span) {
                        let expected_fn = Type::Function {
                            params: vec![el_resolved.clone()],
                            ret: Box::new(Type::Boolean),
                        };
                        self.expect_type(&arg_types[0], &expected_fn, args[0].span, "`List.find` predicate");
                    }
                    Type::Option(Box::new(el_resolved))
                }
                "enumerate" => {
                    self.expect_method_arity("List", method, 0, arg_types.len(), span);
                    Type::List(Box::new(Type::Tuple(vec![Type::Integer, *elem])))
                }
                "zip" => {
                    let other_elem = self.tctx.fresh_var();
                    if self.expect_method_arity("List", method, 1, arg_types.len(), span) {
                        self.expect_type(
                            &arg_types[0],
                            &Type::List(Box::new(other_elem.clone())),
                            args[0].span,
                            "`List.zip` argument",
                        );
                    }
                    Type::List(Box::new(Type::Tuple(vec![
                        *elem,
                        self.tctx.resolve(&other_elem),
                    ])))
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
            Type::Channel(elem) => {
                if method == "recv_async" {
                    self.expect_method_arity("Channel", method, 0, arg_types.len(), span);
                    return Type::Future(Box::new(Type::Result(elem, Box::new(Type::String))));
                }
                if method == "send_async" {
                    if self.expect_method_arity("Channel", method, 1, arg_types.len(), span)
                        && let Some(arg) = arg_types.first()
                    {
                        self.expect_type(arg, &elem, args[0].span, "channel send_async");
                    }
                    return Type::Future(Box::new(Type::Result(Box::new(Type::Unit), Box::new(Type::String))));
                }
                // Typed from the authoritative table shared with the language
                // server: `CHANNEL_METHODS` is the single definition of the API.
                let Some(spec) = syla_types::channel_method(method) else {
                    let available: Vec<&str> = syla_types::CHANNEL_METHODS
                        .iter()
                        .map(|m| m.name)
                        .collect();
                    self.error(
                        "E0211",
                        "Unknown Channel method",
                        format!("`Channel` has no method `{}`.", method),
                        span,
                        Some(&format!("Available channel methods: {}.", available.join(", "))),
                    );
                    return Type::Error;
                };
                if spec.arity == 1
                    && self.expect_method_arity("Channel", method, 1, arg_types.len(), span)
                    && let Some(arg) = arg_types.first()
                {
                    self.expect_type(arg, &elem, args[0].span, "channel send");
                }
                if spec.arity == 0 {
                    self.expect_method_arity("Channel", method, 0, arg_types.len(), span);
                }
                match spec.result {
                    syla_types::BuiltinMethodResult::Unit => Type::Unit,
                    syla_types::BuiltinMethodResult::Boolean => Type::Boolean,
                    syla_types::BuiltinMethodResult::Integer => Type::Integer,
                    syla_types::BuiltinMethodResult::OptionInteger => {
                        Type::Option(Box::new(Type::Integer))
                    }
                    syla_types::BuiltinMethodResult::Element => self.tctx.resolve(&elem),
                    syla_types::BuiltinMethodResult::ResultUnitString => {
                        Type::Result(Box::new(Type::Unit), Box::new(Type::String))
                    }
                    syla_types::BuiltinMethodResult::ResultElementString => {
                        Type::Result(elem, Box::new(Type::String))
                    }
                    syla_types::BuiltinMethodResult::ResultOptionElementString => {
                        Type::Result(Box::new(Type::Option(elem)), Box::new(Type::String))
                    }
                    syla_types::BuiltinMethodResult::BytesResult => Type::Bytes,
                    syla_types::BuiltinMethodResult::ResultBytesString => {
                        Type::Result(Box::new(Type::Bytes), Box::new(Type::String))
                    }
                    syla_types::BuiltinMethodResult::ResultStringString => {
                        Type::Result(Box::new(Type::String), Box::new(Type::String))
                    }
                    syla_types::BuiltinMethodResult::StringResult => Type::String,
                }
            }
            Type::TaskScope => match method {
                "spawn" => {
                    let out_ty = self.tctx.fresh_var();
                    if self.expect_method_arity("TaskScope", method, 1, arg_types.len(), span) {
                        let expected_fn = Type::Function {
                            params: vec![],
                            ret: Box::new(out_ty.clone()),
                        };
                        self.expect_type(&arg_types[0], &expected_fn, args[0].span, "`TaskScope.spawn` worker");
                    }
                    Type::Task(Box::new(self.tctx.resolve(&out_ty)))
                }
                "cancel" | "is_cancelled" => {
                    self.expect_method_arity("TaskScope", method, 0, arg_types.len(), span);
                    Type::Boolean
                }
                "token" => {
                    self.expect_method_arity("TaskScope", method, 0, arg_types.len(), span);
                    Type::CancellationToken
                }
                "active_tasks" => {
                    self.expect_method_arity("TaskScope", method, 0, arg_types.len(), span);
                    Type::Integer
                }
                _ => {
                    self.error("E0211", "Unknown TaskScope method", format!("`TaskScope` has no method `{}`.", method), span, None);
                    Type::Error
                }
            },
            Type::CancellationToken => match method {
                "cancel" | "is_cancelled" => {
                    self.expect_method_arity("CancellationToken", method, 0, arg_types.len(), span);
                    Type::Boolean
                }
                "check" => {
                    self.expect_method_arity("CancellationToken", method, 0, arg_types.len(), span);
                    Type::Result(Box::new(Type::Unit), Box::new(Type::String))
                }
                "child" => {
                    self.expect_method_arity("CancellationToken", method, 0, arg_types.len(), span);
                    Type::CancellationToken
                }
                "cancelled_async" => {
                    self.expect_method_arity("CancellationToken", method, 0, arg_types.len(), span);
                    Type::Future(Box::new(Type::Unit))
                }
                "run" => {
                    let out_ty = self.tctx.fresh_var();
                    if self.expect_method_arity("CancellationToken", method, 1, arg_types.len(), span) {
                        let expected_fn = Type::Function {
                            params: vec![],
                            ret: Box::new(out_ty.clone()),
                        };
                        self.expect_type(&arg_types[0], &expected_fn, args[0].span, "`CancellationToken.run` callback");
                    }
                    self.tctx.resolve(&out_ty)
                }
                _ => {
                    self.error("E0211", "Unknown CancellationToken method", format!("`CancellationToken` has no method `{}`.", method), span, None);
                    Type::Error
                }
            },
            Type::Future(inner) => match method {
                "poll" => {
                    if self.expect_method_arity("Future", method, 1, arg_types.len(), span) {
                        self.expect_type(&arg_types[0], &Type::Waker, args[0].span, "`Future.poll` waker");
                    }
                    Type::Choice {
                        name: "Poll".into(),
                        type_args: vec![*inner],
                    }
                }
                "cancel" | "is_cancelled" => {
                    self.expect_method_arity("Future", method, 0, arg_types.len(), span);
                    Type::Boolean
                }
                _ => {
                    self.error("E0211", "Unknown Future method", format!("`Future` has no method `{}`.", method), span, None);
                    Type::Error
                }
            },
            Type::FutureExecutor => match method {
                "spawn" => {
                    let out_ty = self.tctx.fresh_var();
                    if self.expect_method_arity("FutureExecutor", method, 1, arg_types.len(), span) {
                        self.expect_type(
                            &arg_types[0],
                            &Type::Future(Box::new(out_ty.clone())),
                            args[0].span,
                            "`FutureExecutor.spawn` future",
                        );
                    }
                    Type::Future(Box::new(self.tctx.resolve(&out_ty)))
                }
                "block_on" => {
                    let out_ty = self.tctx.fresh_var();
                    if self.expect_method_arity("FutureExecutor", method, 1, arg_types.len(), span) {
                        self.expect_type(
                            &arg_types[0],
                            &Type::Future(Box::new(out_ty.clone())),
                            args[0].span,
                            "`FutureExecutor.block_on` future",
                        );
                    }
                    self.tctx.resolve(&out_ty)
                }
                "step" => {
                    self.expect_method_arity("FutureExecutor", method, 0, arg_types.len(), span);
                    Type::Boolean
                }
                "run_until_idle" | "pending_count" | "ready_count" => {
                    self.expect_method_arity("FutureExecutor", method, 0, arg_types.len(), span);
                    Type::Integer
                }
                _ => {
                    self.error("E0211", "Unknown FutureExecutor method", format!("`FutureExecutor` has no method `{}`.", method), span, None);
                    Type::Error
                }
            },
            Type::Waker => match method {
                "wake" | "wake_by_ref" => {
                    self.expect_method_arity("Waker", method, 0, arg_types.len(), span);
                    Type::Unit
                }
                "wake_count" => {
                    self.expect_method_arity("Waker", method, 0, arg_types.len(), span);
                    Type::Integer
                }
                _ => {
                    self.error("E0211", "Unknown Waker method", format!("`Waker` has no method `{}`.", method), span, None);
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
                "ok_or" => {
                    let err_ty = if self.expect_method_arity("Option", method, 1, arg_types.len(), span) {
                        self.tctx.resolve(&arg_types[0])
                    } else {
                        Type::Error
                    };
                    Type::Result(inner, Box::new(err_ty))
                }
                "expect" => {
                    if self.expect_method_arity("Option", method, 1, arg_types.len(), span) {
                        self.expect_type(&arg_types[0], &Type::String, args[0].span, "`Option.expect` message");
                    }
                    *inner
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
                "ok" => {
                    self.expect_method_arity("Result", method, 0, arg_types.len(), span);
                    Type::Option(ok)
                }
                "err" => {
                    self.expect_method_arity("Result", method, 0, arg_types.len(), span);
                    Type::Option(err)
                }
                "expect" => {
                    if self.expect_method_arity("Result", method, 1, arg_types.len(), span) {
                        self.expect_type(&arg_types[0], &Type::String, args[0].span, "`Result.expect` message");
                    }
                    *ok
                }
                "context" => {
                    if self.expect_method_arity("Result", method, 1, arg_types.len(), span) {
                        self.expect_type(&arg_types[0], &Type::String, args[0].span, "`Result.context` prefix");
                    }
                    Type::Result(ok, Box::new(Type::String))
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
                // Reference-vs-owned mismatches are the most common ownership
                // ergonomics error; explain the two safe resolutions instead of
                // only restating the types.
                let help = match (&a, &e) {
                    (Type::Reference { mutable: false, inner }, exp) if inner.as_ref() == exp => {
                        "`&T` is a shared reference, not an owned value. Pass `Clone value` for an owned copy, or declare the parameter as `borrow`."
                    }
                    (Type::Reference { mutable: true, inner }, exp) if inner.as_ref() == exp => {
                        "`&mut T` is an exclusive reference, not an owned value. Pass `Clone value` for an owned copy, or declare the parameter as `mutably borrow`."
                    }
                    (act, Type::Reference { mutable: false, inner }) if act == inner.as_ref() => {
                        "This parameter expects a shared reference: pass `Borrow value`."
                    }
                    (act, Type::Reference { mutable: true, inner }) if act == inner.as_ref() => {
                        "This parameter expects an exclusive reference: pass `Mutably borrow value`."
                    }
                    _ => "",
                };
                // `unify` reports the innermost pair that failed, which loses the
                // surrounding container (for example a `Channel<Integer>` result
                // checked against `Channel<String>` surfaced as bare `Integer` vs
                // `String`). Report the compared types at their declared level.
                let actual_top = self.tctx.resolve(actual);
                let expected_top = self.tctx.resolve(expected);
                let (shown_expected, shown_actual) = if a == actual_top && e == expected_top {
                    (e, a)
                } else {
                    (expected_top, actual_top)
                };
                let mut diag = Diagnostic::error(
                    "E0202",
                    "Type mismatch",
                    format!(
                        "Type mismatch in {}: expected `{}`, found `{}`.",
                        context, shown_expected, shown_actual
                    ),
                    span,
                );
                if !help.is_empty() {
                    diag = diag.with_help(help);
                }
                self.diagnostics.push(diag);
                Type::Error
            }
        }
    }

    fn check_match_exhaustiveness(&mut self, scr_ty: &Type, arms: &[MatchArm], span: Span) {
        let pats: Vec<&Pattern> = arms
            .iter()
            .filter(|a| a.guard.is_none())
            .map(|a| &a.pattern)
            .collect();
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
                Some("Add arms for every variant/value or add an unguarded wildcard `_` catch-all arm."),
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
            Type::Tuple(elem_tys) => {
                if pats.iter().any(|p| matches!(p, Pattern::Tuple(subs, _) if subs.len() == elem_tys.len() && subs.iter().all(is_irrefutable_pattern))) {
                    return Ok(());
                }
                if elem_tys.len() == 1 {
                    let sub_pats: Vec<&Pattern> = pats
                        .iter()
                        .filter_map(|p| match p {
                            Pattern::Tuple(subs, _) if subs.len() == 1 => Some(&subs[0]),
                            _ => None,
                        })
                        .collect();
                    if self.patterns_cover_type(&elem_tys[0], &sub_pats).is_ok() {
                        return Ok(());
                    }
                }
                Err("a wildcard `_` or tuple catch-all arm".to_string())
            }
            Type::Record { name, .. } => {
                if pats.iter().any(|p| matches!(p, Pattern::Record { name: pn, fields, .. } if pn == name && fields.iter().all(|(_, fp)| is_irrefutable_pattern(fp)))) {
                    return Ok(());
                }
                Err("a wildcard `_` or irrefutable record pattern".to_string())
            }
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

    fn make_self_type_for_target(&self, target: &str) -> Type {
        let owner_tp: Vec<Type> = self
            .records
            .get(target)
            .map(|r| r.type_params.clone())
            .or_else(|| self.choices.get(target).map(|c| c.type_params.clone()))
            .unwrap_or_default()
            .into_iter()
            .map(Type::GenericParam)
            .collect();
        if self.choices.contains_key(target) {
            Type::Choice {
                name: target.to_string(),
                type_args: owner_tp,
            }
        } else {
            Type::Record {
                name: target.to_string(),
                type_args: owner_tp,
            }
        }
    }

    /// Canonical exact identity of a declared bound `Trait<Args>` after
    /// `subst` is applied to each argument type. The base trait name is
    /// never enough when the trait is generic: `Container<Integer>` and
    /// `Container<Boolean>` are different identities.
    fn exact_bound_identity(
        &mut self,
        name: &str,
        args: &[TypeExpr],
        subst: &HashMap<String, Type>,
    ) -> String {
        let canon_name = self.resolve_target_name_in_scope(name, Span::dummy());
        if args.is_empty() {
            return canon_name;
        }
        let arg_params: Vec<String> = subst.keys().cloned().collect();
        let parts: Vec<String> = args
            .iter()
            .map(|a| {
                let arg_ty = self.resolve_type_expr(a, &arg_params);
                self.tctx.resolve(&arg_ty.substitute(subst)).to_string()
            })
            .collect();
        format!("{}<{}>", canon_name, parts.join(", "))
    }

    fn canon_bound_identity(
        &mut self,
        bound: &TraitBound,
        subst: &HashMap<String, Type>,
    ) -> String {
        self.exact_bound_identity(&bound.name, &bound.args, subst)
    }

    /// Base trait name of a canonical bound identity.
    fn bound_base_name(identity: &str) -> &str {
        identity.split('<').next().unwrap_or(identity)
    }

    /// True when `target` carries an impl whose exact trait identity is
    /// `identity`. A plain (non-generic) bound `Trait` is satisfied by
    /// any instantiation of `Trait`; a parameterized bound
    /// `Trait<Args>` requires the exact instantiation.
    fn target_satisfies_bound(&self, target: &str, identity: &str) -> bool {
        if identity.contains('<') {
            self.trait_impl_identities
                .contains(&(target.to_string(), identity.to_string()))
        } else {
            self.trait_impls
                .iter()
                .any(|(t, tr)| t == target && tr == identity)
        }
    }

    /// True when the receiver `target<type_args>` satisfies `identity`, either
    /// through a concrete impl or through a generic `impl<T> ... for T<...>`.
    fn target_satisfies_bound_ty(
        &mut self,
        target: &str,
        type_args: &[Type],
        identity: &str,
    ) -> bool {
        self.target_satisfies_bound_ty_depth(target, type_args, identity, 0)
    }

    fn target_satisfies_bound_ty_depth(
        &mut self,
        target: &str,
        type_args: &[Type],
        identity: &str,
        depth: usize,
    ) -> bool {
        if depth > 8 {
            return false;
        }
        if self.target_satisfies_bound(target, identity) {
            return true;
        }
        let impls: Vec<GenericTraitImpl> = self
            .generic_trait_impls
            .iter()
            .filter(|g| g.target == target)
            .cloned()
            .collect();
        for gi in impls {
            if gi.target_args.len() != type_args.len() {
                continue;
            }
            let mut subst: HashMap<String, Type> = HashMap::new();
            let mut matched = true;
            for (pat, act) in gi.target_args.iter().zip(type_args.iter()) {
                if !self.unify_impl_pattern(pat, act, &gi.impl_params, &mut subst) {
                    matched = false;
                    break;
                }
            }
            if !matched || !self.impl_param_bounds_hold(&gi, &subst, depth) {
                continue;
            }
            let rendered = if gi.trait_args.is_empty() {
                gi.trait_name.clone()
            } else {
                let parts: Vec<String> = gi
                    .trait_args
                    .iter()
                    .map(|t| self.tctx.resolve(&t.substitute(&subst)).to_string())
                    .collect();
                format!("{}<{}>", gi.trait_name, parts.join(", "))
            };
            if rendered == identity {
                return true;
            }
        }
        false
    }

    /// Unify a generic impl's target-argument pattern against concrete
    /// receiver type arguments, binding each impl type parameter.
    fn unify_impl_pattern(
        &self,
        pat: &Type,
        actual: &Type,
        params: &[String],
        subst: &mut HashMap<String, Type>,
    ) -> bool {
        match (pat, actual) {
            (Type::GenericParam(p), _) if params.iter().any(|q| q == p) => {
                match subst.get(p) {
                    Some(prev) => prev == actual,
                    None => {
                        subst.insert(p.clone(), actual.clone());
                        true
                    }
                }
            }
            (
                Type::Record {
                    name: n1,
                    type_args: a1,
                },
                Type::Record {
                    name: n2,
                    type_args: a2,
                },
            )
            | (
                Type::Choice {
                    name: n1,
                    type_args: a1,
                },
                Type::Choice {
                    name: n2,
                    type_args: a2,
                },
            ) if n1 == n2 && a1.len() == a2.len() => a1
                .iter()
                .zip(a2.iter())
                .all(|(p, a)| self.unify_impl_pattern(p, a, params, subst)),
            (Type::List(a), Type::List(b))
            | (Type::Set(a), Type::Set(b))
            | (Type::Option(a), Type::Option(b))
            | (Type::Task(a), Type::Task(b))
            | (Type::Channel(a), Type::Channel(b))
            | (Type::Signal(a), Type::Signal(b))
            | (Type::Future(a), Type::Future(b)) => self.unify_impl_pattern(a, b, params, subst),
            (Type::Map(a1, a2), Type::Map(b1, b2))
            | (Type::Result(a1, a2), Type::Result(b1, b2)) => {
                self.unify_impl_pattern(a1, b1, params, subst)
                    && self.unify_impl_pattern(a2, b2, params, subst)
            }
            (Type::Tuple(a), Type::Tuple(b)) if a.len() == b.len() => a
                .iter()
                .zip(b.iter())
                .all(|(p, a)| self.unify_impl_pattern(p, a, params, subst)),
            _ => pat == actual,
        }
    }

    /// Bounds declared on a generic impl's own type parameters must hold for
    /// the concrete arguments that instantiate the impl.
    fn impl_param_bounds_hold(
        &mut self,
        gi: &GenericTraitImpl,
        subst: &HashMap<String, Type>,
        depth: usize,
    ) -> bool {
        for (param, bounds) in gi.bounds.clone() {
            let Some(actual) = subst.get(&param).cloned() else {
                return false;
            };
            let actual = self.deref_type(&actual);
            for bound in bounds {
                let identity = self.exact_bound_identity(&bound.name, &bound.args, subst);
                let holds = match &actual {
                    Type::Record { name, type_args } | Type::Choice { name, type_args } => {
                        self.target_satisfies_bound_ty_depth(
                            name,
                            type_args,
                            &identity,
                            depth + 1,
                        )
                    }
                    Type::GenericParam(gp) => {
                        let avail = self
                            .current_generic_bounds
                            .get(gp)
                            .cloned()
                            .unwrap_or_default();
                        avail.contains(&identity)
                            || (!identity.contains('<')
                                && avail
                                    .iter()
                                    .any(|a| Self::bound_base_name(a) == identity.as_str()))
                    }
                    _ => false,
                };
                if !holds {
                    return false;
                }
            }
        }
        true
    }

    /// Identity substitution for one type parameter of the function being
    /// checked (used to canonicalize its declared bounds).
    fn fn_param_subst_for(&self, tp: &str) -> Option<HashMap<String, Type>> {
        if self.active_type_params.iter().any(|p| p == tp) {
            Some(HashMap::from([(
                tp.to_string(),
                Type::GenericParam(tp.to_string()),
            )]))
        } else {
            None
        }
    }

    /// Substitution entries that turn this function's own type parameters
    /// into the generic parameters seen inside its body.
    fn fn_param_subst(&self, f: &FnDecl) -> HashMap<String, Type> {
        f.type_params
            .iter()
            .map(|tp| (tp.clone(), Type::GenericParam(tp.clone())))
            .collect()
    }

    fn verify_generic_bounds(
        &mut self,
        bounds: &[(String, Vec<TraitBound>)],
        subst: &HashMap<String, Type>,
        span: Span,
    ) {
        for (tp, req_traits) in bounds {
            let Some(bound_ty) = subst.get(tp) else {
                continue;
            };
            let resolved = self.deref_type(bound_ty);
            match &resolved {
                Type::Error | Type::TypeVar(_) | Type::Any => continue,
                Type::GenericParam(gp) => {
                    let avail = self
                        .current_generic_bounds
                        .get(gp)
                        .cloned()
                        .unwrap_or_default();
                    for bound in req_traits {
                        let identity = self.canon_bound_identity(bound, subst);
                        let satisfied = avail.contains(&identity)
                            || (!identity.contains('<')
                                && avail
                                    .iter()
                                    .any(|a| Self::bound_base_name(a) == identity.as_str()));
                        if !satisfied {
                            self.error(
                                "E0224",
                                "Trait bound not satisfied",
                                format!(
                                    "Type parameter `{}` does not satisfy required trait bound `{}` for `{}`.",
                                    gp, identity, tp
                                ),
                                span,
                                Some(&format!("Add `: {}` bound to type parameter `{}`.", identity, gp)),
                            );
                        }
                    }
                }
                Type::Record { name, type_args } | Type::Choice { name, type_args } => {
                    for bound in req_traits {
                        let identity = self.canon_bound_identity(bound, subst);
                        if !self.target_satisfies_bound_ty(name, type_args, &identity) {
                            self.error(
                                "E0224",
                                "Trait bound not satisfied",
                                format!(
                                    "Type `{}` does not implement trait `{}` required by type parameter `{}`.",
                                    name, identity, tp
                                ),
                                span,
                                Some(&format!("Implement `{}` via `impl {} for {} {{ ... }}`.", identity, identity, name)),
                            );
                        }
                    }
                }
                other => {
                    for bound in req_traits {
                        let identity = self.canon_bound_identity(bound, subst);
                        self.error(
                            "E0224",
                            "Trait bound not satisfied",
                            format!(
                                "Type `{}` does not implement trait `{}` required by type parameter `{}`.",
                                other, identity, tp
                            ),
                            span,
                            Some(&format!(
                                "Pass a record or choice type that implements `{}`, or relax bound `{}: {}`.",
                                identity, tp, identity
                            )),
                        );
                    }
                }
            }
        }
    }

    fn verify_resolved_type_bounds(&mut self, ty: &Type, span: Span) {
        match self.tctx.resolve(ty) {
            Type::Record { name, type_args } => {
                if let (Some(rec), Some(bounds)) = (
                    self.records.get(&name).cloned(),
                    self.record_bounds.get(&name).cloned(),
                ) && !bounds.is_empty()
                {
                    let subst: HashMap<String, Type> = rec
                        .type_params
                        .into_iter()
                        .zip(type_args.iter().cloned())
                        .collect();
                    self.verify_generic_bounds(&bounds, &subst, span);
                }
                for a in &type_args {
                    self.verify_resolved_type_bounds(a, span);
                }
            }
            Type::Choice { name, type_args } => {
                if let (Some(ch), Some(bounds)) = (
                    self.choices.get(&name).cloned(),
                    self.choice_bounds.get(&name).cloned(),
                ) && !bounds.is_empty()
                {
                    let subst: HashMap<String, Type> = ch
                        .type_params
                        .into_iter()
                        .zip(type_args.iter().cloned())
                        .collect();
                    self.verify_generic_bounds(&bounds, &subst, span);
                }
                for a in &type_args {
                    self.verify_resolved_type_bounds(a, span);
                }
            }
            Type::List(inner)
            | Type::Set(inner)
            | Type::Option(inner)
            | Type::Task(inner)
            | Type::Channel(inner)
            | Type::Signal(inner)
            | Type::Future(inner) => {
                self.verify_resolved_type_bounds(&inner, span);
            }
            Type::Map(k, v) | Type::Result(k, v) => {
                self.verify_resolved_type_bounds(&k, span);
                self.verify_resolved_type_bounds(&v, span);
            }
            Type::Tuple(elems) => {
                for e in &elems {
                    self.verify_resolved_type_bounds(e, span);
                }
            }
            Type::Reference { inner, .. } => {
                self.verify_resolved_type_bounds(&inner, span);
            }
            _ => {}
        }
    }

    fn deref_type(&self, ty: &Type) -> Type {
        match self.tctx.resolve(ty) {
            Type::Reference { inner, .. } => self.deref_type(&inner),
            other => other,
        }
    }
}

fn types_signature_compatible(ctx: &TypeCtx, a: &Type, b: &Type) -> bool {
    let ra = ctx.resolve(a);
    let rb = ctx.resolve(b);
    if ra == rb || matches!(ra, Type::Error | Type::Any) || matches!(rb, Type::Error | Type::Any) {
        return true;
    }
    match (&ra, &rb) {
        (Type::Reference { mutable: m1, inner: i1 }, Type::Reference { mutable: m2, inner: i2 }) => {
            m1 == m2 && types_signature_compatible(ctx, i1, i2)
        }
        (Type::List(x), Type::List(y))
        | (Type::Set(x), Type::Set(y))
        | (Type::Option(x), Type::Option(y))
        | (Type::Task(x), Type::Task(y))
        | (Type::Channel(x), Type::Channel(y))
        | (Type::Signal(x), Type::Signal(y))
        | (Type::Future(x), Type::Future(y)) => types_signature_compatible(ctx, x, y),
        (Type::Map(k1, v1), Type::Map(k2, v2)) | (Type::Result(k1, v1), Type::Result(k2, v2)) => {
            types_signature_compatible(ctx, k1, k2) && types_signature_compatible(ctx, v1, v2)
        }
        (Type::Record { name: n1, type_args: a1 }, Type::Record { name: n2, type_args: a2 })
        | (Type::Choice { name: n1, type_args: a1 }, Type::Choice { name: n2, type_args: a2 }) => {
            n1 == n2
                && a1.len() == a2.len()
                && a1
                    .iter()
                    .zip(a2.iter())
                    .all(|(x, y)| types_signature_compatible(ctx, x, y))
        }
        (Type::Tuple(xs), Type::Tuple(ys)) => {
            xs.len() == ys.len()
                && xs
                    .iter()
                    .zip(ys.iter())
                    .all(|(x, y)| types_signature_compatible(ctx, x, y))
        }
        _ => false,
    }
}

fn is_irrefutable_pattern(pat: &Pattern) -> bool {
    match pat {
        Pattern::Wildcard(_) | Pattern::Ident(_, _) => true,
        Pattern::Tuple(elems, _) => elems.iter().all(is_irrefutable_pattern),
        Pattern::Record { .. } | Pattern::Literal(_, _) | Pattern::Variant { .. } => false,
    }
}

fn stmt_list_has_return(stmts: &[Stmt]) -> bool {
    stmts.iter().any(|s| match &s.kind {
        StmtKind::Return(_) => true,
        StmtKind::Expr(e) => expr_has_return(e),
        StmtKind::If {
            then_branch,
            else_branch,
            ..
        } => {
            stmt_list_has_return(then_branch)
                || else_branch.as_deref().is_some_and(stmt_list_has_return)
        }
        StmtKind::While { body, .. } | StmtKind::ForEach { body, .. } | StmtKind::ForRange { body, .. } => {
            stmt_list_has_return(body)
        }
        _ => false,
    })
}

fn expr_has_return(expr: &Expr) -> bool {
    match &expr.kind {
        ExprKind::Block { stmts, tail } => {
            stmt_list_has_return(stmts) || tail.as_deref().is_some_and(expr_has_return)
        }
        ExprKind::IfExpr {
            then_expr,
            else_expr,
            ..
        } => expr_has_return(then_expr) || expr_has_return(else_expr),
        ExprKind::Match { arms, .. } => arms.iter().any(|a| expr_has_return(&a.body)),
        _ => false,
    }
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
    use syla_diagnostics::SourceMap;
    use syla_lexer::tokenize;
    use syla_parser::parse;

    fn check_src(src: &str) -> CheckedProgram {
        let mut sm = SourceMap::new();
        let fid = sm.add_file("test.syla", src);
        let (toks, _) = tokenize(fid, src);
        let parsed = parse(&toks);
        assert!(parsed.diagnostics.is_empty(), "{:?}", parsed.diagnostics);
        analyze(&parsed.program)
    }

    #[test]
    fn infers_types_for_spec_examples() {
        let checked = check_src("age = 19.\nprice = 99.50.\nname = \"SYLA\".\n");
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

    #[test]
    fn enforces_traits_impls_and_bounded_generics() {
        // Valid trait, impl, default method, choice impl, and bounded generic function
        let ok = check_src(
            "trait Printable {\n\
                 fn label(self) -> String.\n\
                 fn banner(self) -> String { return \"[\" + self.label() + \"]\". }\n\
             }\n\
             Define record User with name: String End.\n\
             impl Printable for User {\n\
                 fn label(self) -> String { return self.name. }\n\
             }\n\
             Define choice Status with OkStatus, WarnStatus(String) End.\n\
             impl Printable for Status {\n\
                 fn label(self) -> String {\n\
                     return match self {\n\
                         OkStatus => \"OK\",\n\
                         WarnStatus(m) => m,\n\
                     }.\n\
                 }\n\
             }\n\
             fn format_it<T: Printable>(item: T) -> String { return item.banner(). }\n\
             u = User { name: \"Ada\" }.\n\
             s = Status::WarnStatus(\"low\").\n\
             let a: String = format_it(u).\n\
             let b: String = format_it(s).\n",
        );
        assert!(ok.diagnostics.is_empty(), "{:?}", ok.diagnostics);

        // Missing required trait method -> E0223
        let missing_method = check_src(
            "Define trait Measurable with fn measure(self) -> Integer End.\n\
             Define record Item with n: Integer End.\n\
             impl Measurable for Item { }\n",
        );
        assert_eq!(missing_method.diagnostics[0].code, "E0223");

        // Incompatible return type -> E0223
        let bad_sig = check_src(
            "trait Measurable { fn measure(self) -> Integer. }\n\
             Define record Item with n: Integer End.\n\
             impl Measurable for Item { fn measure(self) -> String { return \"bad\". } }\n",
        );
        assert_eq!(bad_sig.diagnostics[0].code, "E0223");

        // Generic bound not satisfied -> E0224
        let bad_bound = check_src(
            "trait Printable { fn show(self) -> String. }\n\
             Define record Plain with x: Integer End.\n\
             fn render<T: Printable>(v: T) -> String { return v.show(). }\n\
             p = Plain { x: 1 }.\n\
             _s = render(p).\n",
        );
        assert_eq!(bad_bound.diagnostics[0].code, "E0224");

        // Wrong generic trait instantiation must not satisfy a bound:
        // `Container<Boolean>` does not satisfy `C: Container<Integer>`.
        let wrong_inst = check_src(
            "trait Container<T> { fn first(self) -> T. }\n\
             Define record Box<T> with item: T End.\n\
             impl Container<Boolean> for Box<Boolean> { fn first(self) -> Boolean { return self.item. } }\n\
             fn get_first<C: Container<Integer>>(b: C) -> Integer { return b.first(). }\n\
             bb = Box { item: true }.\n\
             _s = get_first(bb).\n",
        );
        assert!(
            wrong_inst
                .diagnostics
                .iter()
                .any(|d| d.code == "E0224" && d.message.contains("Container<Integer>")),
            "{:?}",
            wrong_inst.diagnostics
        );

        // Correct generic trait instantiation satisfies the bound.
        let right_inst = check_src(
            "trait Container<T> { fn first(self) -> T. }\n\
             Define record Box<T> with item: T End.\n\
             impl Container<Integer> for Box<Integer> { fn first(self) -> Integer { return self.item. } }\n\
             fn get_first<C: Container<Integer>>(b: C) -> Integer { return b.first(). }\n\
             bb = Box { item: 42 }.\n\
             _s = get_first(bb).\n",
        );
        assert!(right_inst.diagnostics.is_empty(), "{:?}", right_inst.diagnostics);

        // Two instantiations of the same trait for one record must not
        // be accepted silently: the method table is keyed by the base
        // receiver name, so a second `first` for `Box` is a genuine
        // duplicate (E0226), not a silent overwrite.
        let two_inst = check_src(
            "trait Container<T> { fn first(self) -> T. }\n\
             Define record Box<T> with item: T End.\n\
             impl Container<Integer> for Box<Integer> { fn first(self) -> Integer { return self.item. } }\n\
             impl Container<String> for Box<String> { fn first(self) -> String { return self.item. } }\n\
             bi = Box { item: 1 }.\n\
             bs = Box { item: \"x\" }.\n\
             let _a: Integer = bi.first().\n\
             let _b: String = bs.first().\n",
        );
        assert!(
            two_inst
                .diagnostics
                .iter()
                .any(|d| d.code == "E0226")
                && two_inst.trait_impl_identities.contains(&(
                    "Box".to_string(),
                    "Container<String>".to_string()
                ))
                && two_inst.trait_impl_identities.contains(&(
                    "Box".to_string(),
                    "Container<Integer>".to_string()
                )),
            "{:?}",
            two_inst.diagnostics
        );

        // Match where all arms are guarded requires an unguarded catch-all -> E0222
        let guarded_non_exhaustive = check_src(
            "o = Some(5).\n\
             n = match o { Some(v) if v > 0 => v, None if false => 0 }.\n",
        );
        assert_eq!(guarded_non_exhaustive.diagnostics[0].code, "E0222");

        // Tuple destructuring arity mismatch -> E0221
        let bad_tup_pat = check_src("Let (a, b, c) be (1, 2).\n");
        assert_eq!(bad_tup_pat.diagnostics[0].code, "E0221");
    }

    #[test]
    fn generic_impl_blocks_substitute_and_enforce_bounds() {
        // A generic impl block declares its own type parameters and satisfies
        // a bound for every valid instantiation of the target type.
        let ok = check_src(
            "trait Container<T> { fn first(self) -> T. }\n\
             Define record Box<T> with item: T End.\n\
             impl<T> Container<T> for Box<T> { fn first(self) -> T { return self.item. } }\n\
             fn get_first<C: Container<Integer>>(b: C) -> Integer { return b.first(). }\n\
             b = Box { item: 42 }.\n\
             let _a: Integer = b.first().\n\
             let _b: Integer = get_first(b).\n\
             s = Box { item: \"x\" }.\n\
             let _c: String = s.first().\n",
        );
        assert!(ok.diagnostics.is_empty(), "{:?}", ok.diagnostics);
        assert!(
            ok.generic_trait_impls
                .iter()
                .any(|g| g.target == "Box" && g.trait_name == "Container" && g.impl_params == vec!["T".to_string()]),
            "generic impl not recorded: {:?}",
            ok.generic_trait_impls
        );

        // A generic impl for `Box<T>` does not satisfy `Container<Integer>`
        // for `Box<String>`.
        let wrong = check_src(
            "trait Container<T> { fn first(self) -> T. }\n\
             Define record Box<T> with item: T End.\n\
             impl<T> Container<T> for Box<T> { fn first(self) -> T { return self.item. } }\n\
             fn get_first<C: Container<Integer>>(b: C) -> Integer { return b.first(). }\n\
             s = Box { item: \"x\" }.\n\
             _r = get_first(s).\n",
        );
        assert!(
            wrong
                .diagnostics
                .iter()
                .any(|d| d.code == "E0224" && d.message.contains("Container<Integer>")),
            "{:?}",
            wrong.diagnostics
        );

        // Bounds on the impl's own type parameters are enforced at method
        // call sites, not only when the generic function bound is checked.
        let bad_bound = check_src(
            "trait Printable { fn show(self) -> String. }\n\
             trait Container<T> { fn first(self) -> T. }\n\
             Define record Box<T> with item: T End.\n\
             impl<T: Printable> Container<T> for Box<T> { fn first(self) -> T { return self.item. } }\n\
             b = Box { item: 7 }.\n\
             let _x: Integer = b.first().\n",
        );
        assert!(
            bad_bound
                .diagnostics
                .iter()
                .any(|d| d.code == "E0224" && d.message.contains("Printable")),
            "{:?}",
            bad_bound.diagnostics
        );
        let good_bound = check_src(
            "trait Printable { fn show(self) -> String. }\n\
             trait Container<T> { fn first(self) -> T. }\n\
             Define record Box<T> with item: T End.\n\
             Define record Named with name: String End.\n\
             impl Printable for Named { fn show(self) -> String { return self.name. } }\n\
             impl<T: Printable> Container<T> for Box<T> { fn first(self) -> T { return self.item. } }\n\
             n = Named { name: \"ok\" }.\n\
             b = Box { item: n }.\n\
             let _s: String = b.first().show().\n",
        );
        assert!(good_bound.diagnostics.is_empty(), "{:?}", good_bound.diagnostics);
    }

    #[test]
    fn checks_generic_signals_and_cooperative_async_types() {
        let good = check_src(
            r#"
Let txt be reactive::cell("hi").
Let n be reactive::derive(txt, fn(s) { len(s) }).
Let c be reactive::computed(fn() { reactive::get(n) + 1 }).
Let v: Integer be reactive::get(c).
reactive::dispose(c).

async fn add_one(x: Integer) -> Integer {
    await async::yield_now().
    Return x + 1.
}
async fn driver() -> Integer {
    Let ch: Channel<String> be Channel::new().
    Let f be async {
        Let _r be await ch.send_async("ok").
        Let v be await add_one(41).
        v
    }.
    await f
}
Let res: Integer be async::block_on(driver()).
Let exec be FutureExecutor::new().
Let f2: Future<Integer> be exec.spawn(async::ready(7)).
Let w be Waker::noop().
Match f2.poll(w):
    case Poll::Ready(x) => Yield x.
    case Poll::Pending => Yield 0.
End.
"#,
        );
        assert!(good.diagnostics.is_empty(), "unexpected diagnostics: {:?}", good.diagnostics);

        let await_outside = check_src(
            r#"
async fn step() -> Integer { Return 1. }
Let x be await step().
"#,
        );
        assert_eq!(await_outside.diagnostics[0].code, "E0220");
    }
}
