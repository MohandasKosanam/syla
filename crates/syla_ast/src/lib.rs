//! Abstract Syntax Tree (AST) representing SYLA programs independently of source formatting.

use std::collections::BTreeMap;
use syla_diagnostics::Span;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Visibility {
    #[default]
    Default,
    Public,
    Private,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModuleImportEdge {
    pub importer_file_id: u32,
    pub qualifier: String,
    pub target_file_id: u32,
    pub target_module_name: String,
}

/// A source comment retained verbatim for lossless tooling.
///
/// Comments carry no semantics: the parser and every backend ignore them. The
/// formatter and the language server use them to avoid destroying documentation
/// or rationale that a programmer wrote by hand.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceComment {
    /// Exact source text, including the leading `#`, `//`, `///` or `/* ... */`.
    pub text: String,
    pub span: Span,
    /// True when only whitespace precedes the comment on its line.
    pub own_line: bool,
    /// End offset of the last token before this comment, when the comment is a
    /// trailing comment on that token's line. Used to anchor it precisely.
    pub prev_code_end: Option<usize>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Program {
    pub edition: Option<String>,
    pub module_name: Option<String>,
    pub statements: Vec<Stmt>,
    pub file_modules: BTreeMap<u32, String>,
    pub module_imports: Vec<ModuleImportEdge>,
    /// Comments from the root source file, in source order (empty when the
    /// frontend was asked to discard them).
    pub comments: Vec<SourceComment>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SyntaxStyle {
    English,
    Conventional,
    Mathematical,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OwnershipMode {
    Default,
    Owned,
    Borrow,
    BorrowMut,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Param {
    pub name: String,
    pub ownership: OwnershipMode,
    pub ty: Option<TypeExpr>,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq)]
pub struct RecordField {
    pub name: String,
    pub ty: TypeExpr,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ChoiceVariant {
    pub name: String,
    pub payload: Vec<TypeExpr>,
    pub span: Span,
}

/// One trait bound in a generic declaration. `args` keeps the declared type
/// arguments (`Container<Integer>`); it is empty for a plain `Container`.
#[derive(Debug, Clone, PartialEq)]
pub struct TraitBound {
    pub name: String,
    pub args: Vec<TypeExpr>,
    pub span: Span,
}

/// Optional per-type-parameter trait bounds:
/// `(type_param, [TraitA, TraitB<Arg>])`.
pub type GenericBounds = Vec<(String, Vec<TraitBound>)>;

/// Method signature or default implementation declared inside a `trait` / `Define trait` block.
#[derive(Debug, Clone, PartialEq)]
pub struct TraitMethodSig {
    pub name: String,
    pub type_params: Vec<String>,
    pub generic_bounds: GenericBounds,
    pub params: Vec<Param>,
    pub return_type: Option<TypeExpr>,
    pub default_body: Option<Vec<Stmt>>,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq)]
pub enum TypeExpr {
    Named {
        name: String,
        generics: Vec<TypeExpr>,
        span: Span,
    },
    Reference {
        mutable: bool,
        inner: Box<TypeExpr>,
        span: Span,
    },
    Tuple {
        elements: Vec<TypeExpr>,
        span: Span,
    },
    Function {
        params: Vec<TypeExpr>,
        ret: Box<TypeExpr>,
        span: Span,
    },
    Unit(Span),
}

impl TypeExpr {
    pub fn span(&self) -> Span {
        match self {
            TypeExpr::Named { span, .. }
            | TypeExpr::Reference { span, .. }
            | TypeExpr::Tuple { span, .. }
            | TypeExpr::Function { span, .. }
            | TypeExpr::Unit(span) => *span,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Stmt {
    pub kind: StmtKind,
    pub span: Span,
    pub visibility: Visibility,
}

impl Stmt {
    pub fn new(kind: StmtKind, span: Span) -> Self {
        Self {
            kind,
            span,
            visibility: Visibility::Default,
        }
    }

    pub fn with_visibility(mut self, visibility: Visibility) -> Self {
        self.visibility = visibility;
        self
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum StmtKind {
    EditionDecl(String),
    ModuleDecl(String),
    UseModule {
        path: Vec<String>,
        alias: Option<String>,
    },
    RequireCapability {
        capabilities: Vec<String>,
    },
    UseExtension {
        name: String,
        version: Option<String>,
    },
    GrammarRule {
        pattern_words: Vec<String>,
        param_names: Vec<String>,
        target_expr: Expr,
    },
    ExternFn {
        abi: String,
        library: Option<String>,
        name: String,
        params: Vec<Param>,
        return_type: Option<TypeExpr>,
    },
    ConstDecl {
        name: String,
        ty: Option<TypeExpr>,
        value: Expr,
    },
    VarDecl {
        name: String,
        mutable: bool,
        ty: Option<TypeExpr>,
        value: Expr,
        style: SyntaxStyle,
    },
    LetPattern {
        pattern: Pattern,
        ty: Option<TypeExpr>,
        value: Expr,
    },
    Assign {
        target: AssignTarget,
        op: Option<BinaryOp>,
        value: Expr,
    },
    FnDecl(FnDecl),
    RecordDecl {
        name: String,
        type_params: Vec<String>,
        generic_bounds: GenericBounds,
        fields: Vec<RecordField>,
    },
    ChoiceDecl {
        name: String,
        type_params: Vec<String>,
        generic_bounds: GenericBounds,
        variants: Vec<ChoiceVariant>,
    },
    TraitDecl {
        name: String,
        type_params: Vec<String>,
        generic_bounds: GenericBounds,
        methods: Vec<TraitMethodSig>,
    },
    ImplBlock {
        type_params: Vec<String>,
        generic_bounds: GenericBounds,
        trait_name: Option<String>,
        trait_args: Vec<TypeExpr>,
        target: String,
        target_args: Vec<TypeExpr>,
        methods: Vec<FnDecl>,
    },
    Yield(Expr),
    Return(Option<Expr>),
    If {
        cond: Expr,
        then_branch: Vec<Stmt>,
        else_branch: Option<Vec<Stmt>>,
    },
    While {
        cond: Expr,
        body: Vec<Stmt>,
    },
    Repeat {
        count: Expr,
        body: Vec<Stmt>,
    },
    ForEach {
        var: String,
        iterable: Expr,
        body: Vec<Stmt>,
    },
    ForEachPattern {
        pattern: Pattern,
        iterable: Expr,
        body: Vec<Stmt>,
    },
    ForRange {
        var: String,
        start: Expr,
        end: Expr,
        inclusive: bool,
        body: Vec<Stmt>,
    },
    Break,
    Continue,
    TestBlock {
        name: String,
        body: Vec<Stmt>,
    },
    Assert {
        cond: Expr,
        expected: Option<Expr>,
        message: Option<String>,
    },
    Expr(Expr),
}

#[derive(Debug, Clone, PartialEq)]
pub struct FnDecl {
    pub name: String,
    pub is_async: bool,
    pub type_params: Vec<String>,
    pub generic_bounds: GenericBounds,
    pub params: Vec<Param>,
    pub return_type: Option<TypeExpr>,
    pub body: Vec<Stmt>,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq)]
pub enum AssignTarget {
    Ident(String, Span),
    Field {
        object: Expr,
        field: String,
        span: Span,
    },
    Index {
        object: Expr,
        index: Expr,
        span: Span,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub struct Expr {
    pub kind: ExprKind,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Literal {
    Int(i64),
    Float(f64),
    String(String),
    Char(char),
    Bool(bool),
    Nothing,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BinaryOp {
    Add,
    Sub,
    Mul,
    Div,
    Mod,
    Pow,
    Eq,
    NotEq,
    Lt,
    LtEq,
    Gt,
    GtEq,
    And,
    Or,
}

impl BinaryOp {
    pub fn symbol(&self) -> &'static str {
        match self {
            BinaryOp::Add => "+",
            BinaryOp::Sub => "-",
            BinaryOp::Mul => "*",
            BinaryOp::Div => "/",
            BinaryOp::Mod => "%",
            BinaryOp::Pow => "**",
            BinaryOp::Eq => "==",
            BinaryOp::NotEq => "!=",
            BinaryOp::Lt => "<",
            BinaryOp::LtEq => "<=",
            BinaryOp::Gt => ">",
            BinaryOp::GtEq => ">=",
            BinaryOp::And => "and",
            BinaryOp::Or => "or",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnaryOp {
    Neg,
    Not,
}

#[derive(Debug, Clone, PartialEq)]
pub struct MatchArm {
    pub pattern: Pattern,
    pub guard: Option<Expr>,
    pub body: Expr,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Pattern {
    Wildcard(Span),
    Literal(Literal, Span),
    Ident(String, Span),
    Tuple(Vec<Pattern>, Span),
    Record {
        name: String,
        fields: Vec<(String, Pattern)>,
        span: Span,
    },
    Variant {
        path: Vec<String>,
        bindings: Vec<Pattern>,
        span: Span,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub enum ExprKind {
    Literal(Literal),
    Ident(String),
    Path(Vec<String>),
    Binary {
        op: BinaryOp,
        left: Box<Expr>,
        right: Box<Expr>,
    },
    Unary {
        op: UnaryOp,
        expr: Box<Expr>,
    },
    IfExpr {
        cond: Box<Expr>,
        then_expr: Box<Expr>,
        else_expr: Box<Expr>,
    },
    Call {
        callee: Box<Expr>,
        args: Vec<Expr>,
    },
    MethodCall {
        receiver: Box<Expr>,
        method: String,
        args: Vec<Expr>,
    },
    FieldAccess {
        object: Box<Expr>,
        field: String,
    },
    Index {
        object: Box<Expr>,
        index: Box<Expr>,
    },
    List(Vec<Expr>),
    Map(Vec<(Expr, Expr)>),
    Tuple(Vec<Expr>),
    RecordLit {
        name: String,
        fields: Vec<(String, Expr)>,
    },
    Range {
        start: Box<Expr>,
        end: Box<Expr>,
        inclusive: bool,
    },
    Lambda {
        params: Vec<Param>,
        return_type: Option<TypeExpr>,
        body: Box<Expr>,
    },
    Match {
        scrutinee: Box<Expr>,
        arms: Vec<MatchArm>,
    },
    Block {
        stmts: Vec<Stmt>,
        tail: Option<Box<Expr>>,
    },
    Borrow {
        expr: Box<Expr>,
        mutable: bool,
    },
    Move(Box<Expr>),
    Clone(Box<Expr>),
    Try(Box<Expr>),
    Spawn(Vec<Stmt>),
    Await(Box<Expr>),
    Cast {
        expr: Box<Expr>,
        target_type: TypeExpr,
    },
}
