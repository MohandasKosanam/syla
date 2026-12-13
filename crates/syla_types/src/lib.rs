//! Static type representation, unification, and capability model for SYLA.

use std::collections::{HashMap, HashSet};
use std::fmt;

/// Security capabilities governing access to external system resources.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Capability {
    Console,
    FileRead,
    FileWrite,
    Network,
    SystemEnv,
    Process,
    Time,
    Concurrency,
    Ffi,
    /// Arbitrary host Python execution (`py::eval_json`, `py::call`). This is a full
    /// host-code boundary, not a sandbox, and is deliberately distinct from `Process`.
    PythonHost,
}

impl Capability {
    pub fn from_name(name: &str) -> Option<Self> {
        match name.to_ascii_lowercase().as_str() {
            "console" => Some(Capability::Console),
            "fileread" | "file_read" | "fs_read" => Some(Capability::FileRead),
            "filewrite" | "file_write" | "fs_write" => Some(Capability::FileWrite),
            "network" | "net" => Some(Capability::Network),
            "systemenv" | "system_env" | "env" => Some(Capability::SystemEnv),
            "process" | "proc" => Some(Capability::Process),
            "time" | "clock" => Some(Capability::Time),
            "concurrency" | "threads" => Some(Capability::Concurrency),
            "ffi" | "extern" => Some(Capability::Ffi),
            "pythonhost" | "python_host" | "python" => Some(Capability::PythonHost),
            _ => None,
        }
    }

    pub fn canonical_name(&self) -> &'static str {
        match self {
            Capability::Console => "Console",
            Capability::FileRead => "FileRead",
            Capability::FileWrite => "FileWrite",
            Capability::Network => "Network",
            Capability::SystemEnv => "SystemEnv",
            Capability::Process => "Process",
            Capability::Time => "Time",
            Capability::Concurrency => "Concurrency",
            Capability::Ffi => "Ffi",
            Capability::PythonHost => "PythonHost",
        }
    }
}

/// Static SYLA types.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Type {
    Integer,
    Float,
    Boolean,
    Character,
    String,
    /// A binary byte sequence. Distinct from `String`: it carries arbitrary
    /// bytes (including NUL and invalid UTF-8) and is not text.
    Bytes,
    Unit,
    List(Box<Type>),
    Map(Box<Type>, Box<Type>),
    Set(Box<Type>),
    Tuple(Vec<Type>),
    Option(Box<Type>),
    Result(Box<Type>, Box<Type>),
    Task(Box<Type>),
    Channel(Box<Type>),
    TaskScope,
    CancellationToken,
    Reference { mutable: bool, inner: Box<Type> },
    Record { name: String, type_args: Vec<Type> },
    Choice { name: String, type_args: Vec<Type> },
    Function { params: Vec<Type>, ret: Box<Type> },
    TypeVar(u32),
    GenericParam(String),
    Any,
    Error,
    /// An opaque, non-Copy foreign resource handle. Created by a foreign
    /// function returning `Handle` and consumed by an explicit release.
    Handle,
    /// A reactive value: a runtime-managed cell that recomputes dependent
    /// derivations automatically when its source changes.
    Signal(Box<Type>),
    /// A cooperative asynchronous computation yielding `T`.
    Future(Box<Type>),
    /// Cooperative executor driving `Future` polling queues.
    FutureExecutor,
    /// Handle used by futures and async I/O primitives to schedule wakeups.
    Waker,
}

impl Type {
    /// Returns true if values of this type use bitwise/trivial copy semantics
    /// rather than move ownership tracking.
    pub fn is_copy(&self) -> bool {
        match self {
            Type::Integer
            | Type::Float
            | Type::Boolean
            | Type::Character
            | Type::Unit
            | Type::Error
            | Type::Any
            | Type::Waker => true,
            Type::Reference { mutable: false, .. } => true,
            Type::Reference { mutable: true, .. } => false,
            Type::Tuple(elems) => elems.iter().all(|t| t.is_copy()),
            Type::Option(inner) => inner.is_copy(),
            Type::Result(ok, err) => ok.is_copy() && err.is_copy(),
            Type::Function { .. } => true,
            Type::String
            | Type::Bytes
            | Type::List(_)
            | Type::Map(_, _)
            | Type::Set(_)
            | Type::Task(_)
            | Type::Channel(_)
            | Type::TaskScope
            | Type::CancellationToken
            | Type::Record { .. }
            | Type::Choice { .. }
            | Type::TypeVar(_)
            | Type::GenericParam(_)
            | Type::Handle
            | Type::Signal(_)
            | Type::Future(_)
            | Type::FutureExecutor => false,
        }
    }

    pub fn is_numeric(&self) -> bool {
        matches!(self, Type::Integer | Type::Float)
    }

    /// True when this type is (or contains) an opaque foreign handle.
    ///
    /// Handles are single-ownership values: cloning them would duplicate a
    /// foreign resource identity, and moving one into a spawned task would
    /// transfer it across a thread boundary the foreign library never agreed
    /// to. Semantic analysis and ownership analysis use this predicate to
    /// reject both operations.
    pub fn contains_handle(&self) -> bool {
        match self {
            Type::Handle => true,
            Type::List(t)
            | Type::Set(t)
            | Type::Option(t)
            | Type::Task(t)
            | Type::Channel(t)
            | Type::Future(t) => t.contains_handle(),
            Type::Map(k, v) | Type::Result(k, v) => k.contains_handle() || v.contains_handle(),
            Type::Tuple(ts) => ts.iter().any(Type::contains_handle),
            Type::Reference { inner, .. } | Type::Signal(inner) => inner.contains_handle(),
            Type::Record { type_args, .. } | Type::Choice { type_args, .. } => {
                type_args.iter().any(Type::contains_handle)
            }
            Type::Function { params, ret } => {
                params.iter().any(Type::contains_handle) || ret.contains_handle()
            }
            _ => false,
        }
    }

    /// Deep handle-containment check resolving record fields and choice variant payloads.
    pub fn contains_handle_deep(
        &self,
        records: &HashMap<String, RecordDef>,
        choices: &HashMap<String, ChoiceDef>,
    ) -> bool {
        let mut visited = HashSet::new();
        self.contains_handle_rec(records, choices, &mut visited)
    }

    fn contains_handle_rec(
        &self,
        records: &HashMap<String, RecordDef>,
        choices: &HashMap<String, ChoiceDef>,
        visited: &mut HashSet<String>,
    ) -> bool {
        match self {
            Type::Handle => true,
            Type::List(t)
            | Type::Set(t)
            | Type::Option(t)
            | Type::Task(t)
            | Type::Channel(t)
            | Type::Future(t) => t.contains_handle_rec(records, choices, visited),
            Type::Map(k, v) | Type::Result(k, v) => {
                k.contains_handle_rec(records, choices, visited)
                    || v.contains_handle_rec(records, choices, visited)
            }
            Type::Tuple(ts) => ts
                .iter()
                .any(|t| t.contains_handle_rec(records, choices, visited)),
            Type::Reference { inner, .. } | Type::Signal(inner) => {
                inner.contains_handle_rec(records, choices, visited)
            }
            Type::Function { params, ret } => {
                params
                    .iter()
                    .any(|p| p.contains_handle_rec(records, choices, visited))
                    || ret.contains_handle_rec(records, choices, visited)
            }
            Type::Record { name, type_args } => {
                if type_args
                    .iter()
                    .any(|t| t.contains_handle_rec(records, choices, visited))
                {
                    return true;
                }
                let visit_key = format!("R:{}:{:?}", name, type_args);
                if !visited.insert(visit_key) {
                    return false;
                }
                if let Some(def) = records.get(name) {
                    let subst: HashMap<String, Type> = def
                        .type_params
                        .iter()
                        .cloned()
                        .zip(type_args.iter().cloned())
                        .collect();
                    return def.fields.iter().any(|(_, ft)| {
                        let concrete = if subst.is_empty() {
                            ft.clone()
                        } else {
                            ft.substitute(&subst)
                        };
                        concrete.contains_handle_rec(records, choices, visited)
                    });
                }
                false
            }
            Type::Choice { name, type_args } => {
                if type_args
                    .iter()
                    .any(|t| t.contains_handle_rec(records, choices, visited))
                {
                    return true;
                }
                let visit_key = format!("C:{}:{:?}", name, type_args);
                if !visited.insert(visit_key) {
                    return false;
                }
                if let Some(def) = choices.get(name) {
                    let subst: HashMap<String, Type> = def
                        .type_params
                        .iter()
                        .cloned()
                        .zip(type_args.iter().cloned())
                        .collect();
                    return def.variants.iter().any(|v| {
                        v.payload.iter().any(|pt| {
                            let concrete = if subst.is_empty() {
                                pt.clone()
                            } else {
                                pt.substitute(&subst)
                            };
                            concrete.contains_handle_rec(records, choices, visited)
                        })
                    });
                }
                false
            }
            _ => false,
        }
    }

    /// Canonical C-ABI scalar name for a type that is passed to or returned
    /// from a foreign function by value, or `None` when the type has no scalar
    /// ABI representation and must be marshalled explicitly.
    ///
    /// This is the single source of truth shared by semantic analysis, IR
    /// lowering and the runtime FFI dispatcher, so the compiler and the runtime
    /// cannot disagree about which types cross the boundary and how.
    pub fn ffi_scalar_name(&self) -> Option<&'static str> {
        match self {
            Type::Integer => Some("Integer"),
            Type::Float => Some("Float"),
            Type::Boolean => Some("Boolean"),
            Type::String => Some("String"),
            Type::Error => Some("Error"),
            // A handle crosses the ABI as the integer word the foreign library
            // returned or accepts. The integer is never a language-level `Integer`:
            // it can only be produced by a foreign `Handle` declaration and is
            // tracked as a non-Copy language value on the SYLA side.
            Type::Handle => Some("Integer"),
            _ => None,
        }
    }

    /// True when the type crosses the foreign boundary as a scalar word.
    pub fn is_ffi_scalar(&self) -> bool {
        self.ffi_scalar_name().is_some()
    }

    pub fn substitute(&self, subst: &HashMap<String, Type>) -> Type {
        match self {
            Type::GenericParam(name) => subst.get(name).cloned().unwrap_or_else(|| self.clone()),
            Type::List(t) => Type::List(Box::new(t.substitute(subst))),
            Type::Map(k, v) => Type::Map(Box::new(k.substitute(subst)), Box::new(v.substitute(subst))),
            Type::Set(t) => Type::Set(Box::new(t.substitute(subst))),
            Type::Tuple(elems) => Type::Tuple(elems.iter().map(|t| t.substitute(subst)).collect()),
            Type::Option(t) => Type::Option(Box::new(t.substitute(subst))),
            Type::Result(o, e) => Type::Result(Box::new(o.substitute(subst)), Box::new(e.substitute(subst))),
            Type::Task(t) => Type::Task(Box::new(t.substitute(subst))),
            Type::Channel(t) => Type::Channel(Box::new(t.substitute(subst))),
            Type::Signal(t) => Type::Signal(Box::new(t.substitute(subst))),
            Type::Future(t) => Type::Future(Box::new(t.substitute(subst))),
            Type::Reference { mutable, inner } => Type::Reference {
                mutable: *mutable,
                inner: Box::new(inner.substitute(subst)),
            },
            Type::Record { name, type_args } => Type::Record {
                name: name.clone(),
                type_args: type_args.iter().map(|t| t.substitute(subst)).collect(),
            },
            Type::Choice { name, type_args } => Type::Choice {
                name: name.clone(),
                type_args: type_args.iter().map(|t| t.substitute(subst)).collect(),
            },
            Type::Function { params, ret } => Type::Function {
                params: params.iter().map(|t| t.substitute(subst)).collect(),
                ret: Box::new(ret.substitute(subst)),
            },
            _ => self.clone(),
        }
    }
}

impl fmt::Display for Type {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Type::Integer => f.write_str("Integer"),
            Type::Float => f.write_str("Float"),
            Type::Boolean => f.write_str("Boolean"),
            Type::Character => f.write_str("Character"),
            Type::String => f.write_str("String"),
            Type::Bytes => f.write_str("Bytes"),
            Type::Unit => f.write_str("Unit"),
            Type::List(inner) => write!(f, "List<{}>", inner),
            Type::Map(k, v) => write!(f, "Map<{}, {}>", k, v),
            Type::Set(inner) => write!(f, "Set<{}>", inner),
            Type::Tuple(elems) => {
                let parts: Vec<String> = elems.iter().map(|t| t.to_string()).collect();
                write!(f, "({})", parts.join(", "))
            }
            Type::Option(inner) => write!(f, "Option<{}>", inner),
            Type::Result(ok, err) => write!(f, "Result<{}, {}>", ok, err),
            Type::Task(inner) => write!(f, "Task<{}>", inner),
            Type::Channel(inner) => write!(f, "Channel<{}>", inner),
            Type::TaskScope => f.write_str("TaskScope"),
            Type::CancellationToken => f.write_str("CancellationToken"),
            Type::Reference { mutable, inner } => {
                if *mutable {
                    write!(f, "&mut {}", inner)
                } else {
                    write!(f, "&{}", inner)
                }
            }
            Type::Record { name, type_args } | Type::Choice { name, type_args } => {
                if type_args.is_empty() {
                    f.write_str(name)
                } else {
                    let args: Vec<String> = type_args.iter().map(|t| t.to_string()).collect();
                    write!(f, "{}<{}>", name, args.join(", "))
                }
            }
            Type::Function { params, ret } => {
                let ps: Vec<String> = params.iter().map(|t| t.to_string()).collect();
                write!(f, "fn({}) -> {}", ps.join(", "), ret)
            }
            Type::TypeVar(id) => write!(f, "?T{}", id),
            Type::GenericParam(name) => f.write_str(name),
            Type::Any => f.write_str("Any"),
            Type::Error => f.write_str("<error>"),
            Type::Handle => f.write_str("Handle"),
            Type::Signal(inner) => write!(f, "Signal<{}>", inner),
            Type::Future(inner) => write!(f, "Future<{}>", inner),
            Type::FutureExecutor => f.write_str("FutureExecutor"),
            Type::Waker => f.write_str("Waker"),
        }
    }
}

/// Result shape of a builtin method, used by semantic analysis and by the
/// language server so the compiler and the editor cannot disagree about the
/// supported API.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BuiltinMethodResult {
    Unit,
    Boolean,
    Integer,
    OptionInteger,
    /// The method yields the container's element type.
    Element,
    ResultUnitString,
    ResultElementString,
    ResultOptionElementString,
    BytesResult,
    ResultBytesString,
    ResultStringString,
    StringResult,
}

/// One authoritative builtin method description.
#[derive(Debug, Clone, Copy)]
pub struct BuiltinMethod {
    pub name: &'static str,
    pub arity: usize,
    pub result: BuiltinMethodResult,
    /// Name of the payload parameter, or `None` for a nullary method.
    pub param: Option<&'static str>,
}

/// Authoritative `Channel<T>` method table (SYLA-005 Phase L).
///
/// `syla_sema` types these calls from this table and `syla_lsp` renders hover
/// and completion from it, so a method can never exist in only one of them.
pub const CHANNEL_METHODS: &[BuiltinMethod] = &[
    BuiltinMethod { name: "send", arity: 1, result: BuiltinMethodResult::Unit, param: Some("item") },
    BuiltinMethod { name: "try_send", arity: 1, result: BuiltinMethodResult::ResultUnitString, param: Some("item") },
    BuiltinMethod { name: "send_result", arity: 1, result: BuiltinMethodResult::ResultUnitString, param: Some("item") },
    BuiltinMethod { name: "recv", arity: 0, result: BuiltinMethodResult::Element, param: None },
    BuiltinMethod { name: "recv_result", arity: 0, result: BuiltinMethodResult::ResultElementString, param: None },
    BuiltinMethod { name: "try_recv", arity: 0, result: BuiltinMethodResult::ResultOptionElementString, param: None },
    BuiltinMethod { name: "close", arity: 0, result: BuiltinMethodResult::Boolean, param: None },
    BuiltinMethod { name: "is_closed", arity: 0, result: BuiltinMethodResult::Boolean, param: None },
    BuiltinMethod { name: "is_empty", arity: 0, result: BuiltinMethodResult::Boolean, param: None },
    BuiltinMethod { name: "len", arity: 0, result: BuiltinMethodResult::Integer, param: None },
    BuiltinMethod { name: "capacity", arity: 0, result: BuiltinMethodResult::OptionInteger, param: None },
];

/// Looks up an authoritative `Channel<T>` method description.
pub fn channel_method(name: &str) -> Option<&'static BuiltinMethod> {
    CHANNEL_METHODS.iter().find(|m| m.name == name)
}

/// Renders the typed signature of a channel method for hover/completion text.
pub fn channel_method_signature(method: &BuiltinMethod, elem: &Type) -> String {
    let params = match method.param {
        Some(p) => format!(", {}: {}", p, elem),
        None => String::new(),
    };
    let ret = match method.result {
        BuiltinMethodResult::Unit => "Unit".to_string(),
        BuiltinMethodResult::Boolean => "Boolean".to_string(),
        BuiltinMethodResult::Integer => "Integer".to_string(),
        BuiltinMethodResult::OptionInteger => "Option<Integer>".to_string(),
        BuiltinMethodResult::Element => elem.to_string(),
        BuiltinMethodResult::ResultUnitString => "Result<Unit, String>".to_string(),
        BuiltinMethodResult::ResultElementString => format!("Result<{}, String>", elem),
        BuiltinMethodResult::ResultOptionElementString => {
            format!("Result<Option<{}>, String>", elem)
        }
        BuiltinMethodResult::BytesResult => "Bytes".to_string(),
        BuiltinMethodResult::ResultBytesString => "Result<Bytes, String>".to_string(),
        BuiltinMethodResult::ResultStringString => "Result<String, String>".to_string(),
        BuiltinMethodResult::StringResult => "String".to_string(),
    };
    format!("fn Channel.{}(&self{}) -> {}", method.name, params, ret)
}

/// Authoritative `Bytes` method table (SYLA-005B Phase M).
///
/// `syla_sema` types these calls from this table and `syla_lsp` renders hover
/// and completion from it, so the compiler and the editor cannot disagree.
pub const BYTES_METHODS: &[BuiltinMethod] = &[
    BuiltinMethod { name: "len", arity: 0, result: BuiltinMethodResult::Integer, param: None },
    BuiltinMethod { name: "is_empty", arity: 0, result: BuiltinMethodResult::Boolean, param: None },
    BuiltinMethod { name: "get", arity: 1, result: BuiltinMethodResult::OptionInteger, param: Some("index") },
    BuiltinMethod { name: "slice", arity: 2, result: BuiltinMethodResult::ResultBytesString, param: Some("start") },
    BuiltinMethod { name: "concat", arity: 1, result: BuiltinMethodResult::BytesResult, param: Some("other") },
    BuiltinMethod { name: "to_text", arity: 0, result: BuiltinMethodResult::ResultStringString, param: None },
    BuiltinMethod { name: "hex", arity: 0, result: BuiltinMethodResult::StringResult, param: None },
];

/// Looks up an authoritative `Bytes` method description.
pub fn bytes_method(name: &str) -> Option<&'static BuiltinMethod> {
    BYTES_METHODS.iter().find(|m| m.name == name)
}

/// Renders the typed signature of a `Bytes` method for hover/completion text.
pub fn bytes_method_signature(method: &BuiltinMethod) -> String {
    let params = match method.name {
        "get" => ", index: Integer".to_string(),
        "slice" => ", start: Integer, end: Integer".to_string(),
        "concat" => ", other: Bytes".to_string(),
        _ => String::new(),
    };
    let ret = match method.result {
        BuiltinMethodResult::Unit => "Unit".to_string(),
        BuiltinMethodResult::Boolean => "Boolean".to_string(),
        BuiltinMethodResult::Integer => "Integer".to_string(),
        BuiltinMethodResult::OptionInteger => "Option<Integer>".to_string(),
        BuiltinMethodResult::ResultUnitString => "Result<Unit, String>".to_string(),
        BuiltinMethodResult::BytesResult => "Bytes".to_string(),
        BuiltinMethodResult::ResultBytesString => "Result<Bytes, String>".to_string(),
        BuiltinMethodResult::ResultStringString => "Result<String, String>".to_string(),
        BuiltinMethodResult::StringResult => "String".to_string(),
        BuiltinMethodResult::Element => "T".to_string(),
        BuiltinMethodResult::ResultElementString => "Result<T, String>".to_string(),
        BuiltinMethodResult::ResultOptionElementString => "Result<Option<T>, String>".to_string(),
    };
    format!("fn Bytes.{}(&self{}) -> {}", method.name, params, ret)
}

/// Record field and metadata stored in the type environment.
#[derive(Debug, Clone)]
pub struct RecordDef {
    pub name: String,
    pub type_params: Vec<String>,
    pub fields: Vec<(String, Type)>,
}

/// Choice (enum) variant metadata.
#[derive(Debug, Clone)]
pub struct ChoiceVariantDef {
    pub name: String,
    pub payload: Vec<Type>,
}

/// Choice (enum) definition stored in the type environment.
#[derive(Debug, Clone)]
pub struct ChoiceDef {
    pub name: String,
    pub type_params: Vec<String>,
    pub variants: Vec<ChoiceVariantDef>,
}

/// Deterministic type unification context.
#[derive(Debug, Default)]
pub struct TypeCtx {
    next_var: u32,
    bindings: HashMap<u32, Type>,
}

impl TypeCtx {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn fresh_var(&mut self) -> Type {
        let id = self.next_var;
        self.next_var += 1;
        Type::TypeVar(id)
    }

    pub fn resolve(&self, ty: &Type) -> Type {
        match ty {
            Type::TypeVar(id) => {
                if let Some(bound) = self.bindings.get(id) {
                    self.resolve(bound)
                } else {
                    ty.clone()
                }
            }
            Type::List(t) => Type::List(Box::new(self.resolve(t))),
            Type::Map(k, v) => Type::Map(Box::new(self.resolve(k)), Box::new(self.resolve(v))),
            Type::Set(t) => Type::Set(Box::new(self.resolve(t))),
            Type::Tuple(elems) => Type::Tuple(elems.iter().map(|t| self.resolve(t)).collect()),
            Type::Option(t) => Type::Option(Box::new(self.resolve(t))),
            Type::Result(o, e) => Type::Result(Box::new(self.resolve(o)), Box::new(self.resolve(e))),
            Type::Task(t) => Type::Task(Box::new(self.resolve(t))),
            Type::Channel(t) => Type::Channel(Box::new(self.resolve(t))),
            Type::Signal(t) => Type::Signal(Box::new(self.resolve(t))),
            Type::Future(t) => Type::Future(Box::new(self.resolve(t))),
            Type::Reference { mutable, inner } => Type::Reference {
                mutable: *mutable,
                inner: Box::new(self.resolve(inner)),
            },
            Type::Record { name, type_args } => Type::Record {
                name: name.clone(),
                type_args: type_args.iter().map(|t| self.resolve(t)).collect(),
            },
            Type::Choice { name, type_args } => Type::Choice {
                name: name.clone(),
                type_args: type_args.iter().map(|t| self.resolve(t)).collect(),
            },
            Type::Function { params, ret } => Type::Function {
                params: params.iter().map(|t| self.resolve(t)).collect(),
                ret: Box::new(self.resolve(ret)),
            },
            _ => ty.clone(),
        }
    }

    pub fn unify(&mut self, a: &Type, b: &Type) -> Result<Type, (Type, Type)> {
        let a = self.resolve(a);
        let b = self.resolve(b);
        match (&a, &b) {
            (Type::Error, _) | (_, Type::Error) => Ok(Type::Error),
            (Type::Any, other) | (other, Type::Any) => Ok(other.clone()),
            (Type::TypeVar(id), other) | (other, Type::TypeVar(id)) => {
                if let Type::TypeVar(other_id) = other
                    && id == other_id
                {
                    return Ok(a);
                }
                if self.occurs(*id, other) {
                    return Err((a, b));
                }
                self.bindings.insert(*id, other.clone());
                Ok(other.clone())
            }
            (Type::Integer, Type::Integer) => Ok(Type::Integer),
            (Type::Float, Type::Float) => Ok(Type::Float),
            (Type::Boolean, Type::Boolean) => Ok(Type::Boolean),
            (Type::Character, Type::Character) => Ok(Type::Character),
            (Type::String, Type::String) => Ok(Type::String),
            (Type::Bytes, Type::Bytes) => Ok(Type::Bytes),
            (Type::Handle, Type::Handle) => Ok(Type::Handle),
            (Type::Signal(x), Type::Signal(y)) => Ok(Type::Signal(Box::new(self.unify(x, y)?))),
            (Type::Future(x), Type::Future(y)) => Ok(Type::Future(Box::new(self.unify(x, y)?))),
            (Type::FutureExecutor, Type::FutureExecutor) => Ok(Type::FutureExecutor),
            (Type::Waker, Type::Waker) => Ok(Type::Waker),
            (Type::Unit, Type::Unit) => Ok(Type::Unit),
            (Type::GenericParam(x), Type::GenericParam(y)) if x == y => Ok(a),
            (Type::List(x), Type::List(y)) => Ok(Type::List(Box::new(self.unify(x, y)?))),
            (Type::Set(x), Type::Set(y)) => Ok(Type::Set(Box::new(self.unify(x, y)?))),
            (Type::Option(x), Type::Option(y)) => Ok(Type::Option(Box::new(self.unify(x, y)?))),
            (Type::Task(x), Type::Task(y)) => Ok(Type::Task(Box::new(self.unify(x, y)?))),
            (Type::Channel(x), Type::Channel(y)) => Ok(Type::Channel(Box::new(self.unify(x, y)?))),
            (Type::TaskScope, Type::TaskScope) => Ok(Type::TaskScope),
            (Type::CancellationToken, Type::CancellationToken) => Ok(Type::CancellationToken),
            (Type::Map(k1, v1), Type::Map(k2, v2)) => {
                let k = self.unify(k1, k2)?;
                let v = self.unify(v1, v2)?;
                Ok(Type::Map(Box::new(k), Box::new(v)))
            }
            (Type::Result(o1, e1), Type::Result(o2, e2)) => {
                let o = self.unify(o1, o2)?;
                let e = self.unify(e1, e2)?;
                Ok(Type::Result(Box::new(o), Box::new(e)))
            }
            (
                Type::Reference { mutable: m1, inner: i1 },
                Type::Reference { mutable: m2, inner: i2 },
            ) if m1 == m2 => Ok(Type::Reference {
                mutable: *m1,
                inner: Box::new(self.unify(i1, i2)?),
            }),
            (Type::Tuple(xs), Type::Tuple(ys)) if xs.len() == ys.len() => {
                let mut res = Vec::with_capacity(xs.len());
                for (x, y) in xs.iter().zip(ys.iter()) {
                    res.push(self.unify(x, y)?);
                }
                Ok(Type::Tuple(res))
            }
            (
                Type::Record { name: n1, type_args: a1 },
                Type::Record { name: n2, type_args: a2 },
            ) if n1 == n2 && a1.len() == a2.len() => {
                let mut args = Vec::with_capacity(a1.len());
                for (x, y) in a1.iter().zip(a2.iter()) {
                    args.push(self.unify(x, y)?);
                }
                Ok(Type::Record {
                    name: n1.clone(),
                    type_args: args,
                })
            }
            (
                Type::Choice { name: n1, type_args: a1 },
                Type::Choice { name: n2, type_args: a2 },
            ) if n1 == n2 && a1.len() == a2.len() => {
                let mut args = Vec::with_capacity(a1.len());
                for (x, y) in a1.iter().zip(a2.iter()) {
                    args.push(self.unify(x, y)?);
                }
                Ok(Type::Choice {
                    name: n1.clone(),
                    type_args: args,
                })
            }
            (
                Type::Function { params: p1, ret: r1 },
                Type::Function { params: p2, ret: r2 },
            ) if p1.len() == p2.len() => {
                let mut ps = Vec::with_capacity(p1.len());
                for (x, y) in p1.iter().zip(p2.iter()) {
                    ps.push(self.unify(x, y)?);
                }
                let r = self.unify(r1, r2)?;
                Ok(Type::Function {
                    params: ps,
                    ret: Box::new(r),
                })
            }
            _ => Err((a, b)),
        }
    }

    fn occurs(&self, var_id: u32, ty: &Type) -> bool {
        match self.resolve(ty) {
            Type::TypeVar(id) => id == var_id,
            Type::List(t)
            | Type::Set(t)
            | Type::Option(t)
            | Type::Task(t)
            | Type::Channel(t)
            | Type::Signal(t)
            | Type::Future(t)
            | Type::Reference { inner: t, .. } => self.occurs(var_id, &t),
            Type::Map(k, v) | Type::Result(k, v) => {
                self.occurs(var_id, &k) || self.occurs(var_id, &v)
            }
            Type::Tuple(elems) => elems.iter().any(|t| self.occurs(var_id, t)),
            Type::Record { type_args, .. } | Type::Choice { type_args, .. } => {
                type_args.iter().any(|t| self.occurs(var_id, t))
            }
            Type::Function { params, ret } => {
                params.iter().any(|t| self.occurs(var_id, t)) || self.occurs(var_id, &ret)
            }
            _ => false,
        }
    }
}
