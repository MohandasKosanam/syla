//! Deterministic parser for SYLA (.syla) supporting controlled English,
//! mathematical notation, conventional syntax, hybrid forms, and scoped extensions.

use std::collections::{HashMap, HashSet};
use syla_ast::*;
use syla_diagnostics::{Diagnostic, Span};
use syla_lexer::{Token, TokenKind};

/// Result of parsing a token stream into an AST.
pub struct ParseOutput {
    pub program: Program,
    pub diagnostics: Vec<Diagnostic>,
}

/// Parses a token stream into a SYLA [`Program`].
pub fn parse(tokens: &[Token]) -> ParseOutput {
    let mut parser = Parser::new(tokens);
    let program = parser.parse_program();
    ParseOutput {
        program,
        diagnostics: parser.diagnostics,
    }
}

/// Parses a token stream while retaining the source comments that the lexer
/// captured, for lossless tooling (formatter, language server).
pub fn parse_with_comments(
    tokens: &[Token],
    comments: Vec<syla_lexer::Comment>,
) -> ParseOutput {
    let mut output = parse(tokens);
    output.program.comments = comments
        .into_iter()
        .map(|c| SourceComment {
            text: c.text,
            span: c.span,
            own_line: c.own_line,
            prev_code_end: c.prev_code_end,
        })
        .collect();
    output
}

#[derive(Debug, Clone)]
struct CustomRule {
    words: Vec<String>,
    target: Expr,
}

const MAX_PARSE_DEPTH: usize = 64;

struct Parser<'a> {
    tokens: &'a [Token],
    pos: usize,
    depth: usize,
    diagnostics: Vec<Diagnostic>,
    active_extensions: HashSet<String>,
    custom_rules: HashMap<String, Vec<CustomRule>>,
    stop_at_to: bool,
    stop_at_inclusive: bool,
    stop_at_equals: bool,
    stop_at_lbrace: bool,
    stop_at_times: bool,
}

impl<'a> Parser<'a> {
    fn new(tokens: &'a [Token]) -> Self {
        Self {
            tokens,
            pos: 0,
            depth: 0,
            diagnostics: Vec::new(),
            active_extensions: HashSet::new(),
            custom_rules: HashMap::new(),
            stop_at_to: false,
            stop_at_inclusive: false,
            stop_at_equals: false,
            stop_at_lbrace: false,
            stop_at_times: false,
        }
    }

    fn current(&self) -> &Token {
        self.tokens
            .get(self.pos)
            .unwrap_or_else(|| self.tokens.last().expect("token stream always has Eof"))
    }

    fn peek_non_newline_at(&self, mut count: usize) -> &Token {
        let mut idx = self.pos;
        while idx < self.tokens.len() {
            if matches!(self.tokens[idx].kind, TokenKind::Newline) {
                idx += 1;
                continue;
            }
            if count == 0 {
                return &self.tokens[idx];
            }
            count -= 1;
            idx += 1;
        }
        self.tokens.last().unwrap()
    }

    fn skip_newlines(&mut self) {
        while matches!(self.current().kind, TokenKind::Newline) {
            self.pos += 1;
        }
    }

    fn peek(&self) -> &TokenKind {
        &self.peek_non_newline_at(0).kind
    }

    fn peek_next(&self) -> &TokenKind {
        &self.peek_non_newline_at(1).kind
    }

    fn peek_span(&self) -> Span {
        self.peek_non_newline_at(0).span
    }

    fn advance(&mut self) -> Token {
        self.skip_newlines();
        let tok = self.current().clone();
        if !matches!(tok.kind, TokenKind::Eof) {
            self.pos += 1;
        }
        tok
    }

    fn is_eof(&self) -> bool {
        matches!(self.peek(), TokenKind::Eof)
    }

    fn check_ident_ci(&self, expected_lower: &str) -> bool {
        matches!(self.peek(), TokenKind::Ident(s) if s.eq_ignore_ascii_case(expected_lower))
    }

    fn eat_ident_ci(&mut self, expected_lower: &str) -> bool {
        if self.check_ident_ci(expected_lower) {
            self.advance();
            true
        } else {
            false
        }
    }

    fn eat(&mut self, kind: &TokenKind) -> bool {
        if self.peek() == kind {
            self.advance();
            true
        } else {
            false
        }
    }

    fn prev_span(&self) -> Span {
        let mut idx = self.pos;
        while idx > 0 {
            idx -= 1;
            if !matches!(self.tokens[idx].kind, TokenKind::Newline) {
                return self.tokens[idx].span;
            }
        }
        self.peek_span()
    }

    fn with_cleared_stop_flags<T>(&mut self, f: impl FnOnce(&mut Self) -> T) -> T {
        let s_to = self.stop_at_to;
        let s_inc = self.stop_at_inclusive;
        let s_eq = self.stop_at_equals;
        let s_lb = self.stop_at_lbrace;
        let s_tm = self.stop_at_times;
        self.stop_at_to = false;
        self.stop_at_inclusive = false;
        self.stop_at_equals = false;
        self.stop_at_lbrace = false;
        self.stop_at_times = false;
        let res = f(self);
        self.stop_at_to = s_to;
        self.stop_at_inclusive = s_inc;
        self.stop_at_equals = s_eq;
        self.stop_at_lbrace = s_lb;
        self.stop_at_times = s_tm;
        res
    }

    /// Consumes `.` ONLY when it immediately precedes a member name (or non-negative tuple index)
    /// and immediately follows the receiver expression with no whitespace or newline,
    /// ensuring statement-terminating `.` (e.g. `user.profile.name.`) is never misparsed as member access.
    fn eat_adjacent_dot(&mut self) -> bool {
        let Some(dot_tok) = self.tokens.get(self.pos) else {
            return false;
        };
        if !matches!(dot_tok.kind, TokenKind::Dot) {
            return false;
        }
        let Some(prev_tok) = self.pos.checked_sub(1).and_then(|i| self.tokens.get(i)) else {
            return false;
        };
        if prev_tok.span.end != dot_tok.span.start {
            return false;
        }
        let Some(next_tok) = self.tokens.get(self.pos + 1) else {
            return false;
        };
        if dot_tok.span.end != next_tok.span.start {
            return false;
        }
        let is_member = match &next_tok.kind {
            TokenKind::Ident(_) => true,
            TokenKind::IntLit(i) if *i >= 0 && !matches!(prev_tok.kind, TokenKind::FloatLit(_)) => true,
            _ => is_lowercase_keyword_token(next_tok),
        };
        if is_member {
            self.pos += 1;
            true
        } else {
            false
        }
    }

    fn error(&mut self, code: &str, title: &str, message: impl Into<String>, span: Span, help: Option<&str>) {
        let mut d = Diagnostic::error(code, title, message, span);
        if let Some(h) = help {
            d = d.with_help(h);
        }
        self.diagnostics.push(d);
    }

    fn synchronize_to_next_stmt(&mut self) {
        while !self.is_eof() {
            if matches!(self.current().kind, TokenKind::Dot | TokenKind::Semicolon) {
                self.pos += 1;
                break;
            }
            if matches!(self.current().kind, TokenKind::Newline) {
                self.pos += 1;
                break;
            }
            if matches!(
                self.current().kind,
                TokenKind::KwEnd | TokenKind::RBrace | TokenKind::KwElse
            ) {
                break;
            }
            self.pos += 1;
        }
    }

    fn consume_stmt_terminator(&mut self, context_span: Span) {
        if self.eat(&TokenKind::Dot) || self.eat(&TokenKind::Semicolon) {
            return;
        }
        if matches!(
            self.peek(),
            TokenKind::KwEnd | TokenKind::RBrace | TokenKind::KwElse
        ) {
            return;
        }
        let cur = self.current().clone();
        if !matches!(cur.kind, TokenKind::Newline | TokenKind::Eof) {
            let next_is_assign = self.tokens.get(self.pos + 1).is_some_and(|t| {
                matches!(
                    t.kind,
                    TokenKind::Eq
                        | TokenKind::PlusEq
                        | TokenKind::MinusEq
                        | TokenKind::StarEq
                        | TokenKind::SlashEq
                        | TokenKind::PercentEq
                )
            });
            if matches!(cur.kind, TokenKind::Ident(_)) && !next_is_assign {
                let help_msg = if cur.lexeme.eq_ignore_ascii_case("is") {
                    "Use `:` instead of `is` to open a Controlled English block (`To f(x: Integer) returning Integer: ... End.`), or end statements with `.`."
                } else if cur.lexeme.eq_ignore_ascii_case("the")
                    || cur.lexeme.eq_ignore_ascii_case("and")
                    || cur.lexeme.eq_ignore_ascii_case("that")
                {
                    "Avoid unparsed English articles/fillers; use explicit syntax such as `Let x be 1 + 2.` or `Yield total.`."
                } else {
                    "Use valid controlled English or conventional syntax (e.g. `Let x be 1 + 2.`)."
                };
                self.error(
                    "E0105",
                    "Unrecognized or ambiguous English phrase",
                    format!(
                        "Unexpected phrase token `{}` inside statement; SYLA cannot deterministically parse free-form English here.",
                        cur.lexeme
                    ),
                    context_span.merge(cur.span),
                    Some(help_msg),
                );
                self.synchronize_to_next_stmt();
                return;
            }
        }
        self.error(
            "E0101",
            "Missing statement terminator",
            "Expected `.` or `;` at the end of statement.",
            self.peek_span().merge(context_span),
            Some("Terminate SYLA statements with `.` (e.g. `Yield total.`) or `;`."),
        );
    }

    fn parse_program(&mut self) -> Program {
        let mut edition = None;
        let mut module_name = None;
        let mut statements = Vec::new();

        while !self.is_eof() {
            let before = self.pos;
            if let Some(stmt) = self.parse_stmt() {
                match &stmt.kind {
                    StmtKind::EditionDecl(y) if edition.is_none() => edition = Some(y.clone()),
                    StmtKind::ModuleDecl(m) if module_name.is_none() => module_name = Some(m.clone()),
                    _ => {}
                }
                statements.push(stmt);
            }
            if self.pos == before {
                self.advance();
            }
        }

        Program {
            edition,
            module_name,
            statements,
            file_modules: Default::default(),
            module_imports: Vec::new(),
            comments: Vec::new(),
        }
    }

    fn with_depth<T>(&mut self, f: impl FnOnce(&mut Self) -> Option<T>) -> Option<T> {
        if self.depth >= MAX_PARSE_DEPTH {
            self.error(
                "E0107",
                "Maximum nesting depth exceeded",
                format!(
                    "Syntax nesting exceeds the maximum depth of {}.",
                    MAX_PARSE_DEPTH
                ),
                self.peek_span(),
                Some("Simplify deeply nested expressions, types, or control blocks."),
            );
            self.synchronize_to_next_stmt();
            return None;
        }
        self.depth += 1;
        let res = f(self);
        self.depth -= 1;
        res
    }

    fn parse_stmt(&mut self) -> Option<Stmt> {
        self.with_depth(|p| p.parse_stmt_inner())
    }

    fn looks_like_decl_starter(tok: &TokenKind) -> bool {
        match tok {
            TokenKind::KwFn
            | TokenKind::KwDefine
            | TokenKind::KwStruct
            | TokenKind::KwEnum
            | TokenKind::KwConst
            | TokenKind::KwLet => true,
            TokenKind::Ident(s) => {
                s.eq_ignore_ascii_case("trait")
                    || s.eq_ignore_ascii_case("record")
                    || s.eq_ignore_ascii_case("choice")
                    || s == "To"
                    || s == "mutable"
                    || s == "async"
                    || s.eq_ignore_ascii_case("constant")
            }
            _ => false,
        }
    }

    fn eat_visibility_prefix(&mut self) -> Visibility {
        let vis = match self.peek() {
            TokenKind::Ident(s)
                if (s.eq_ignore_ascii_case("public") || s.eq_ignore_ascii_case("pub"))
                    && Self::looks_like_decl_starter(self.peek_next()) =>
            {
                Visibility::Public
            }
            TokenKind::Ident(s)
                if (s.eq_ignore_ascii_case("private") || s.eq_ignore_ascii_case("priv"))
                    && Self::looks_like_decl_starter(self.peek_next()) =>
            {
                Visibility::Private
            }
            _ => return Visibility::Default,
        };
        self.advance();
        vis
    }

    fn parse_stmt_inner(&mut self) -> Option<Stmt> {
        self.skip_newlines();
        let outer_start = self.peek_span();
        let vis = self.eat_visibility_prefix();
        let start = self.peek_span();
        let mut stmt = self.parse_stmt_body(start)?;
        if vis != Visibility::Default && stmt.visibility == Visibility::Default {
            stmt.visibility = vis;
            stmt.span = outer_start.merge(stmt.span);
        }
        Some(stmt)
    }

    fn parse_stmt_body(&mut self, start: Span) -> Option<Stmt> {
        match self.peek().clone() {
            TokenKind::Eof => None,
            TokenKind::KwEdition => self.parse_edition_stmt(start),
            TokenKind::KwModule => self.parse_module_stmt(start),
            TokenKind::KwUse | TokenKind::KwImport => self.parse_use_stmt(start),
            TokenKind::KwRequire => self.parse_require_stmt(start),
            TokenKind::KwExtend => self.parse_extend_stmt(start),
            TokenKind::KwExtern => self.parse_extern_stmt(start),
            TokenKind::KwLet => self.parse_let_stmt(start),
            TokenKind::KwConst => self.parse_const_stmt(start),
            TokenKind::KwCalculate => self.parse_calculate_stmt(start),
            TokenKind::KwSet
                if matches!(
                    self.peek_next(),
                    TokenKind::ColonColon | TokenKind::Dot | TokenKind::LParen | TokenKind::Eq
                ) =>
            {
                self.parse_expr_or_assign_stmt(start)
            }
            TokenKind::KwSet => self.parse_set_stmt(start),
            TokenKind::KwYield | TokenKind::KwPrint => self.parse_yield_stmt(start),
            TokenKind::KwReturn => self.parse_return_stmt(start),
            TokenKind::KwBreak => {
                let tok = self.advance();
                self.consume_stmt_terminator(tok.span);
                Some(Stmt {
                    kind: StmtKind::Break,
                    span: tok.span,
                    visibility: Visibility::Default,
                })
            }
            TokenKind::KwContinue => {
                let tok = self.advance();
                self.consume_stmt_terminator(tok.span);
                Some(Stmt {
                    kind: StmtKind::Continue,
                    span: tok.span,
                    visibility: Visibility::Default,
                })
            }
            TokenKind::KwIf => self.parse_if_stmt(start),
            TokenKind::KwWhile => self.parse_while_stmt(start),
            TokenKind::KwRepeat => self.parse_repeat_stmt(start),
            TokenKind::KwFor => self.parse_for_stmt(start),
            TokenKind::KwDefine => self.parse_define_stmt(start),
            TokenKind::Ident(ref s) if s == "async" && matches!(self.peek_next(), TokenKind::KwFn) => {
                self.advance(); // async
                self.parse_fn_decl_with_async(start, true)
            }
            TokenKind::KwFn => self.parse_fn_decl(start),
            TokenKind::KwStruct => self.parse_struct_decl(start),
            TokenKind::KwEnum => self.parse_enum_decl(start),
            TokenKind::KwImpl => self.parse_impl_block(start),
            TokenKind::Ident(ref s)
                if s.eq_ignore_ascii_case("trait") && self.looks_like_headed_decl_start() =>
            {
                self.advance(); // trait
                self.parse_trait_decl(start)
            }
            TokenKind::Ident(ref s)
                if s.eq_ignore_ascii_case("record") && self.looks_like_headed_decl_start() =>
            {
                self.advance(); // record
                self.parse_record_body(start)
            }
            TokenKind::Ident(ref s)
                if s.eq_ignore_ascii_case("choice") && self.looks_like_headed_decl_start() =>
            {
                self.advance(); // choice
                self.parse_choice_body(start)
            }
            TokenKind::Ident(ref s)
                if s.eq_ignore_ascii_case("constant") && matches!(self.peek_next(), TokenKind::Ident(_)) =>
            {
                self.parse_const_stmt(start)
            }
            TokenKind::Ident(ref s)
                if s.eq_ignore_ascii_case("implement") && self.looks_like_english_impl_start() =>
            {
                self.parse_english_impl_block(start)
            }
            TokenKind::KwTest => self.parse_test_block(start),
            TokenKind::KwAssert => self.parse_assert_stmt(start),
            TokenKind::Ident(ref s) if s.eq_ignore_ascii_case("ask") => {
                // `Ask ...` was prototyped but is deferred for Edition 2026.
                // It must never silently become a stdin read or a hidden capability grant.
                self.error(
                    "E0110",
                    "`Ask` console-input syntax is not supported",
                    "`Ask` is reserved for a future edition and is deliberately not implemented.",
                    start,
                    Some("Read one line explicitly with `Require capability Console.` and `sys::read_line(prompt)`."),
                );
                self.synchronize_to_next_stmt();
                None
            }
            TokenKind::Ident(ref s) if s == "mutable" => self.parse_mutable_short_decl(start),
            TokenKind::Ident(ref s) if s == "To" && matches!(self.peek_next(), TokenKind::Ident(_)) => {
                self.parse_english_to_fn(start)
            }
            TokenKind::Ident(ref s) if s == "Declare" && matches!(self.peek_next(), TokenKind::Ident(w) if w == "external") => {
                self.parse_english_extern(start)
            }
            TokenKind::Ident(ref s) if s == "Run" && matches!(self.peek_next(), TokenKind::Ident(w) if w.eq_ignore_ascii_case("concurrently")) => {
                self.parse_run_concurrently(start)
            }
            _ => self.parse_expr_or_assign_stmt(start),
        }
    }

    fn parse_edition_stmt(&mut self, start: Span) -> Option<Stmt> {
        self.advance(); // Edition
        let year = match self.peek().clone() {
            TokenKind::IntLit(y) => {
                self.advance();
                y.to_string()
            }
            TokenKind::StringLit(s) => {
                self.advance();
                s
            }
            _ => {
                self.error(
                    "E0102",
                    "Invalid edition declaration",
                    "Expected edition year (e.g. `Edition 2026.`).",
                    self.peek_span(),
                    Some("Write `Edition 2026.` at the top of the file."),
                );
                self.synchronize_to_next_stmt();
                return None;
            }
        };
        let end = self.peek_span();
        self.consume_stmt_terminator(start);
        Some(Stmt {
            kind: StmtKind::EditionDecl(year),
            span: start.merge(end),
            visibility: Visibility::Default,
        })
    }

    fn parse_module_stmt(&mut self, start: Span) -> Option<Stmt> {
        self.advance(); // Module
        let name = self.expect_ident("module name")?;
        let end = self.peek_span();
        self.consume_stmt_terminator(start);
        Some(Stmt {
            kind: StmtKind::ModuleDecl(name),
            span: start.merge(end),
            visibility: Visibility::Default,
        })
    }

    fn parse_use_stmt(&mut self, start: Span) -> Option<Stmt> {
        self.advance(); // Use / import
        if self.eat_ident_ci("foreign") {
            let abi = match self.peek().clone() {
                TokenKind::StringLit(s) => {
                    self.advance();
                    s
                }
                TokenKind::Ident(s) if s.eq_ignore_ascii_case("c") => {
                    self.advance();
                    "C".to_string()
                }
                _ => "C".to_string(),
            };
            let _ = self.eat_ident_ci("function") || self.eat(&TokenKind::KwFn);
            let name = self.expect_ident("external function name")?;
            let mut library = if self.eat_ident_ci("from") {
                match self.peek().clone() {
                    TokenKind::StringLit(lib) => {
                        self.advance();
                        Some(lib)
                    }
                    _ => None,
                }
            } else {
                None
            };
            let params = if matches!(self.peek(), TokenKind::LParen) {
                self.parse_param_list()?
            } else if self.eat_ident_ci("given") {
                self.parse_english_param_list()?
            } else {
                Vec::new()
            };
            let return_type = if self.eat_ident_ci("returning") || self.eat(&TokenKind::Arrow) {
                Some(self.parse_type_expr()?)
            } else {
                None
            };
            if library.is_none() && self.eat_ident_ci("from")
                && let TokenKind::StringLit(lib) = self.peek().clone() {
                    self.advance();
                    library = Some(lib);
                }
            let end = self.peek_span();
            self.consume_stmt_terminator(start);
            return Some(Stmt {
                kind: StmtKind::ExternFn {
                    abi,
                    library,
                    name,
                    params,
                    return_type,
                },
                span: start.merge(end),
                visibility: Visibility::Default,
            });
        }
        if self.eat_ident_ci("extension") {
            let ext_name = match self.peek().clone() {
                TokenKind::StringLit(s) | TokenKind::Ident(s) => {
                    self.advance();
                    s
                }
                _ => {
                    self.error(
                        "E0103",
                        "Invalid grammar extension name",
                        "Expected an extension name after `Use extension`.",
                        self.peek_span(),
                        Some("Available built-in extensions include `\"finance\"` and `\"physics\"`."),
                    );
                    self.synchronize_to_next_stmt();
                    return None;
                }
            };
            let version = if self.eat_ident_ci("version") {
                match self.peek().clone() {
                    TokenKind::StringLit(v) => {
                        self.advance();
                        Some(v)
                    }
                    _ => {
                        self.error(
                            "E0103",
                            "Expected extension version string",
                            "Expected a quoted version string after `version`.",
                            self.peek_span(),
                            Some("Example: `Use extension \"finance\" version \"1.0\".`"),
                        );
                        None
                    }
                }
            } else {
                None
            };
            if !matches!(ext_name.as_str(), "finance" | "physics") {
                self.error(
                    "E0151",
                    "Unknown grammar extension",
                    format!("Grammar extension `{}` is not registered.", ext_name),
                    start.merge(self.peek_span()),
                    Some("Built-in deterministic extensions are `\"finance\"` and `\"physics\"`."),
                );
            } else {
                self.active_extensions.insert(ext_name.clone());
            }
            let end = self.peek_span();
            self.consume_stmt_terminator(start);
            return Some(Stmt {
                kind: StmtKind::UseExtension {
                    name: ext_name,
                    version,
                },
                span: start.merge(end),
                visibility: Visibility::Default,
            });
        }

        let _ = self.eat(&TokenKind::KwModule);
        let mut path = Vec::new();
        if let TokenKind::StringLit(s) = self.peek().clone() {
            self.advance();
            path.push(s);
        } else {
            let first = self.expect_ident("module path")?;
            path.push(first);
            while self.eat(&TokenKind::ColonColon) || self.eat_adjacent_dot() {
                let seg = self.expect_ident("module segment")?;
                path.push(seg);
            }
        }
        let alias = if self.eat_ident_ci("as") {
            Some(self.expect_ident("module alias")?)
        } else {
            None
        };
        let end = self.peek_span();
        self.consume_stmt_terminator(start);
        Some(Stmt {
            kind: StmtKind::UseModule { path, alias },
            span: start.merge(end),
            visibility: Visibility::Default,
        })
    }

    fn parse_require_stmt(&mut self, start: Span) -> Option<Stmt> {
        self.advance(); // Require
        let _ = self.eat_ident_ci("capability") || self.eat_ident_ci("capabilities");
        let mut caps = Vec::new();
        caps.push(self.expect_ident("capability name")?);
        while self.eat(&TokenKind::Comma) || self.eat(&TokenKind::KwAnd) {
            caps.push(self.expect_ident("capability name")?);
        }
        let end = self.peek_span();
        self.consume_stmt_terminator(start);
        Some(Stmt {
            kind: StmtKind::RequireCapability { capabilities: caps },
            span: start.merge(end),
            visibility: Visibility::Default,
        })
    }

    fn parse_extend_stmt(&mut self, start: Span) -> Option<Stmt> {
        self.advance(); // Extend
        if !self.eat_ident_ci("grammar") {
            self.error(
                "E0150",
                "Invalid grammar extension syntax",
                "Expected `Extend grammar rule \"<pattern>\" => <expr>.`",
                self.peek_span(),
                Some("Example: `Extend grammar rule \"double <x>\" => <x> * 2.`"),
            );
            self.synchronize_to_next_stmt();
            return None;
        }
        let _ = self.eat_ident_ci("rule");
        let pattern_str = match self.peek().clone() {
            TokenKind::StringLit(s) => {
                self.advance();
                s
            }
            _ => {
                self.error(
                    "E0150",
                    "Missing grammar pattern string",
                    "Expected a quoted pattern string such as `\"double <x>\"`.",
                    self.peek_span(),
                    None,
                );
                self.synchronize_to_next_stmt();
                return None;
            }
        };
        if !self.eat(&TokenKind::FatArrow) {
            self.error(
                "E0150",
                "Expected `=>` in grammar rule",
                "Expected `=>` followed by the expansion expression.",
                self.peek_span(),
                None,
            );
            self.synchronize_to_next_stmt();
            return None;
        }

        let (words, param_names) = match parse_grammar_pattern(&pattern_str) {
            Ok(parsed) => parsed,
            Err(msg) => {
                self.error("E0150", "Invalid grammar extension pattern", msg, start, None);
                self.synchronize_to_next_stmt();
                return None;
            }
        };

        // Check for ambiguity or conflict with reserved statement keywords or existing rules
        let lead = &words[0];
        if is_reserved_starter(lead) {
            self.error(
                "E0152",
                "Ambiguous grammar extension",
                format!(
                    "Grammar rule starting with `{}` conflicts with core SYLA grammar.",
                    lead
                ),
                start,
                Some("Choose a non-colliding leading keyword for your scoped grammar rule."),
            );
            self.synchronize_to_next_stmt();
            return None;
        }
        if let Some(existing) = self.custom_rules.get(lead)
            && existing.iter().any(|r| r.words == words) {
                self.error(
                    "E0152",
                    "Ambiguous grammar extension",
                    format!("Duplicate grammar rule pattern `{}` in scope.", pattern_str),
                    start,
                    Some("Each grammar rule pattern must be unique within the same scope."),
                );
                self.synchronize_to_next_stmt();
                return None;
            }

        let target_expr = self.parse_expr()?;
        let end = target_expr.span;
        self.consume_stmt_terminator(start);

        self.custom_rules
            .entry(lead.clone())
            .or_default()
            .push(CustomRule {
                words: words.clone(),
                target: target_expr.clone(),
            });

        Some(Stmt {
            kind: StmtKind::GrammarRule {
                pattern_words: words,
                param_names,
                target_expr,
            },
            span: start.merge(end),
            visibility: Visibility::Default,
        })
    }

    fn parse_extern_stmt(&mut self, start: Span) -> Option<Stmt> {
        self.advance(); // extern
        let abi = if let TokenKind::StringLit(s) = self.peek().clone() {
            self.advance();
            s
        } else {
            "C".to_string()
        };
        let mut library = if self.eat_ident_ci("from") {
            if let TokenKind::StringLit(lib) = self.peek().clone() {
                self.advance();
                Some(lib)
            } else {
                None
            }
        } else {
            None
        };
        let _ = self.eat(&TokenKind::KwFn) || self.eat_ident_ci("function");
        let name = self.expect_ident("external function name")?;
        let params = self.parse_param_list()?;
        let return_type = if self.eat(&TokenKind::Arrow) || self.eat_ident_ci("returning") {
            Some(self.parse_type_expr()?)
        } else {
            None
        };
        if library.is_none() && self.eat_ident_ci("from")
            && let TokenKind::StringLit(lib) = self.peek().clone() {
                self.advance();
                library = Some(lib);
            }
        let end = self.peek_span();
        self.consume_stmt_terminator(start);
        Some(Stmt {
            kind: StmtKind::ExternFn {
                abi,
                library,
                name,
                params,
                return_type,
            },
            span: start.merge(end),
            visibility: Visibility::Default,
        })
    }

    fn parse_english_extern(&mut self, start: Span) -> Option<Stmt> {
        self.advance(); // Declare
        self.advance(); // external
        let _ = self.eat_ident_ci("function");
        let name = self.expect_ident("external function name")?;
        let params = self.parse_param_list()?;
        let return_type = if self.eat_ident_ci("returning") || self.eat(&TokenKind::Arrow) {
            Some(self.parse_type_expr()?)
        } else {
            None
        };
        let library = if self.eat_ident_ci("from") {
            if let TokenKind::StringLit(lib) = self.peek().clone() {
                self.advance();
                Some(lib)
            } else {
                None
            }
        } else {
            None
        };
        let end = self.peek_span();
        self.consume_stmt_terminator(start);
        Some(Stmt {
            kind: StmtKind::ExternFn {
                abi: "C".to_string(),
                library,
                name,
                params,
                return_type,
            },
            span: start.merge(end),
            visibility: Visibility::Default,
        })
    }

    fn parse_let_stmt(&mut self, start: Span) -> Option<Stmt> {
        let let_tok = self.advance(); // Let / let
        let is_english_cap = let_tok.lexeme == "Let";
        let mutable = self.eat(&TokenKind::KwMut) || self.eat_ident_ci("mutable");

        let is_destructure = matches!(self.peek(), TokenKind::LParen)
            || (matches!(self.peek(), TokenKind::Ident(_))
                && (matches!(self.peek_next(), TokenKind::LBrace)
                    || (matches!(self.peek_next(), TokenKind::ColonColon)
                        && matches!(self.peek_non_newline_at(2).kind, TokenKind::Ident(_))
                        && matches!(self.peek_non_newline_at(3).kind, TokenKind::LBrace))));
        if is_destructure {
            if mutable {
                self.error(
                    "E0104",
                    "Mutable modifier not allowed directly on destructuring pattern",
                    "Remove `mutable` before a tuple/record destructuring pattern.",
                    start,
                    None,
                );
            }
            let pattern = self.parse_pattern()?;
            let ty = if self.eat(&TokenKind::Colon) {
                Some(self.parse_type_expr()?)
            } else {
                None
            };
            if !self.eat_ident_ci("be") && !self.eat(&TokenKind::Eq) {
                self.error(
                    "E0104",
                    "Expected `be` or `=` in destructuring binding",
                    "Expected `be <expr>` or `= <expr>` after destructuring pattern.",
                    self.peek_span(),
                    Some("Example: `Let (a, b) be pair.` or `let (a, b) = pair.`"),
                );
                self.synchronize_to_next_stmt();
                return None;
            }
            let value = self.parse_expr()?;
            let end = value.span;
            self.consume_stmt_terminator(start);
            return Some(Stmt {
                kind: StmtKind::LetPattern { pattern, ty, value },
                span: start.merge(end),
                visibility: Visibility::Default,
            });
        }

        let name = self.expect_ident("variable name")?;

        let mut ty = None;
        let mut style = if is_english_cap {
            SyntaxStyle::English
        } else {
            SyntaxStyle::Conventional
        };

        if self.eat(&TokenKind::Colon) {
            ty = Some(self.parse_type_expr()?);
        }

        if self.eat_ident_ci("be") {
            style = SyntaxStyle::English;
            // Handle `Let count be mutable ...`? Or `Let count be an integer with value 10.`
            let mut inner_mut = mutable;
            if self.eat_ident_ci("mutable") {
                inner_mut = true;
            }
            if self.check_ident_ci("an") || self.check_ident_ci("a") {
                // Distinguish `Let flag be a boolean with value true.` from `Let y be a + 1.`
                if matches!(self.peek_next(), TokenKind::Ident(t) if is_english_type_word(t)) {
                    self.advance(); // a / an
                    ty = Some(self.parse_type_expr()?);
                    if !self.eat_ident_ci("with") {
                        self.error(
                            "E0104",
                            "Expected `with value`",
                            "Expected `with value <expr>` after explicit English type.",
                            self.peek_span(),
                            Some("Example: `Let count be an integer with value 10.`"),
                        );
                        self.synchronize_to_next_stmt();
                        return None;
                    }
                    let _ = self.eat_ident_ci("value");
                }
            } else if self.eat_ident_ci("of") {
                let _ = self.eat_ident_ci("type");
                ty = Some(self.parse_type_expr()?);
                let _ = self.eat_ident_ci("with");
                let _ = self.eat_ident_ci("value");
            }
            let value = self.parse_expr()?;
            let end = value.span;
            self.consume_stmt_terminator(start);
            return Some(Stmt {
                kind: StmtKind::VarDecl {
                    name,
                    mutable: inner_mut,
                    ty,
                    value,
                    style,
                },
                span: start.merge(end),
                visibility: Visibility::Default,
            });
        }

        if !self.eat(&TokenKind::Eq) {
            self.error(
                "E0104",
                "Expected `be` or `=` in variable declaration",
                format!("Expected `be` or `=` after variable `{}`.", name),
                self.peek_span(),
                Some("Use `Let x be 10.` or `let x = 10.`."),
            );
            self.synchronize_to_next_stmt();
            return None;
        }
        let value = self.parse_expr()?;
        let end = value.span;
        self.consume_stmt_terminator(start);
        Some(Stmt {
            kind: StmtKind::VarDecl {
                name,
                mutable,
                ty,
                value,
                style,
            },
            span: start.merge(end),
            visibility: Visibility::Default,
        })
    }

    fn parse_mutable_short_decl(&mut self, start: Span) -> Option<Stmt> {
        self.advance(); // mutable
        let name = self.expect_ident("variable name")?;
        let ty = if self.eat(&TokenKind::Colon) {
            Some(self.parse_type_expr()?)
        } else {
            None
        };
        if !self.eat(&TokenKind::Eq) && !self.eat_ident_ci("be") {
            self.error(
                "E0104",
                "Expected `=` or `be`",
                format!("Expected `=` or `be` after `mutable {}`.", name),
                self.peek_span(),
                None,
            );
            self.synchronize_to_next_stmt();
            return None;
        }
        let value = self.parse_expr()?;
        let end = value.span;
        self.consume_stmt_terminator(start);
        Some(Stmt {
            kind: StmtKind::VarDecl {
                name,
                mutable: true,
                ty,
                value,
                style: SyntaxStyle::Conventional,
            },
            span: start.merge(end),
            visibility: Visibility::Default,
        })
    }

    fn parse_const_stmt(&mut self, start: Span) -> Option<Stmt> {
        self.advance(); // const
        let name = self.expect_ident("constant name")?;
        let ty = if self.eat(&TokenKind::Colon) {
            Some(self.parse_type_expr()?)
        } else {
            None
        };
        if !self.eat(&TokenKind::Eq) && !self.eat_ident_ci("as") {
            self.error(
                "E0104",
                "Expected `=` or `as` in constant declaration",
                format!("Expected `=` or `as` after constant `{}`.", name),
                self.peek_span(),
                None,
            );
            self.synchronize_to_next_stmt();
            return None;
        }
        let value = self.parse_expr()?;
        let end = value.span;
        self.consume_stmt_terminator(start);
        Some(Stmt {
            kind: StmtKind::ConstDecl { name, ty, value },
            span: start.merge(end),
            visibility: Visibility::Default,
        })
    }

    fn parse_calculate_stmt(&mut self, start: Span) -> Option<Stmt> {
        self.advance(); // Calculate / Compute
        let name = self.expect_ident("target variable name")?;
        if !self.eat_ident_ci("as") && !self.eat(&TokenKind::Eq) {
            self.error(
                "E0104",
                "Expected `as` in calculation",
                format!("Expected `as` after `Calculate {}`.", name),
                self.peek_span(),
                Some("Example: `Calculate total as price multiplied by quantity.`"),
            );
            self.synchronize_to_next_stmt();
            return None;
        }
        let value = self.parse_expr()?;
        let end = value.span;
        self.consume_stmt_terminator(start);
        Some(Stmt {
            kind: StmtKind::VarDecl {
                name,
                mutable: false,
                ty: None,
                value,
                style: SyntaxStyle::English,
            },
            span: start.merge(end),
            visibility: Visibility::Default,
        })
    }

    fn parse_set_stmt(&mut self, start: Span) -> Option<Stmt> {
        self.advance(); // Set
        let target = self.parse_assign_target()?;
        if !self.eat_ident_ci("to") && !self.eat(&TokenKind::Eq) {
            self.error(
                "E0104",
                "Expected `to` or `=` in `Set` statement",
                "Expected `to` or `=` before the new value.",
                self.peek_span(),
                Some("Example: `Set count to count + 1.`"),
            );
            self.synchronize_to_next_stmt();
            return None;
        }
        let value = self.parse_expr()?;
        let end = value.span;
        self.consume_stmt_terminator(start);
        Some(Stmt {
            kind: StmtKind::Assign {
                target,
                op: None,
                value,
            },
            span: start.merge(end),
            visibility: Visibility::Default,
        })
    }

    fn parse_assign_target(&mut self) -> Option<AssignTarget> {
        let tok = self.advance();
        let name = match tok.kind {
            TokenKind::Ident(s) => s,
            _ => {
                self.error(
                    "E0104",
                    "Invalid assignment target",
                    "Expected a variable, field, or index expression.",
                    tok.span,
                    None,
                );
                return None;
            }
        };
        let mut expr = Expr {
            kind: ExprKind::Ident(name.clone()),
            span: tok.span,
        };
        let mut target = AssignTarget::Ident(name, tok.span);
        loop {
            if self.eat_adjacent_dot() {
                let (field, fspan) = self.expect_member_name("field name")?;
                let span = expr.span.merge(fspan);
                target = AssignTarget::Field {
                    object: expr.clone(),
                    field: field.clone(),
                    span,
                };
                expr = Expr {
                    kind: ExprKind::FieldAccess {
                        object: Box::new(expr),
                        field,
                    },
                    span,
                };
            } else if self.eat(&TokenKind::LBracket) {
                let index = self.with_cleared_stop_flags(|p| p.parse_expr())?;
                let rbr = self.expect_token(TokenKind::RBracket, "`]`")?;
                let span = expr.span.merge(rbr.span);
                target = AssignTarget::Index {
                    object: expr.clone(),
                    index: index.clone(),
                    span,
                };
                expr = Expr {
                    kind: ExprKind::Index {
                        object: Box::new(expr),
                        index: Box::new(index),
                    },
                    span,
                };
            } else {
                break;
            }
        }
        Some(target)
    }

    fn parse_yield_stmt(&mut self, start: Span) -> Option<Stmt> {
        self.advance(); // Yield / Print / Say
        let value = self.parse_expr()?;
        let end = value.span;
        self.consume_stmt_terminator(start);
        Some(Stmt {
            kind: StmtKind::Yield(value),
            span: start.merge(end),
            visibility: Visibility::Default,
        })
    }

    fn parse_return_stmt(&mut self, start: Span) -> Option<Stmt> {
        self.advance(); // Return
        let value = if matches!(
            self.peek(),
            TokenKind::Dot | TokenKind::Semicolon | TokenKind::RBrace | TokenKind::KwEnd
        ) {
            None
        } else {
            Some(self.parse_expr()?)
        };
        let end = value.as_ref().map(|e| e.span).unwrap_or(start);
        self.consume_stmt_terminator(start);
        Some(Stmt {
            kind: StmtKind::Return(value),
            span: start.merge(end),
            visibility: Visibility::Default,
        })
    }

    fn parse_if_stmt(&mut self, start: Span) -> Option<Stmt> {
        self.advance(); // If / if
        let prev_lbrace = self.stop_at_lbrace;
        self.stop_at_lbrace = true;
        let cond = self.parse_expr()?;
        self.stop_at_lbrace = prev_lbrace;

        if self.eat(&TokenKind::LBrace) {
            let then_branch = self.parse_brace_block_stmts()?;
            let else_branch = if self.eat(&TokenKind::KwElse) {
                if matches!(self.peek(), TokenKind::KwIf) {
                    let nested = self.parse_if_stmt(self.peek_span())?;
                    Some(vec![nested])
                } else {
                    self.expect_token(TokenKind::LBrace, "`{`")?;
                    Some(self.parse_brace_block_stmts()?)
                }
            } else {
                None
            };
            let end = self.peek_span();
            return Some(Stmt {
                kind: StmtKind::If {
                    cond,
                    then_branch,
                    else_branch,
                },
                span: start.merge(end),
                visibility: Visibility::Default,
            });
        }

        if !self.eat(&TokenKind::KwThen) && !self.eat(&TokenKind::Colon) {
            self.error(
                "E0104",
                "Expected `then` or `{` in `If` statement",
                "Expected `then` or `{` after condition.",
                self.peek_span(),
                Some("Example: `If total > 100 then ... End.` or `if total > 100 { ... }`."),
            );
            self.synchronize_to_next_stmt();
            return None;
        }
        let _ = self.eat(&TokenKind::Colon);

        let mut then_branch = Vec::new();
        while !self.is_eof()
            && !matches!(self.peek(), TokenKind::KwElse | TokenKind::KwEnd)
        {
            let before = self.pos;
            if let Some(s) = self.parse_stmt() {
                then_branch.push(s);
            }
            if self.pos == before {
                self.advance();
            }
        }

        let else_branch = if self.eat(&TokenKind::KwElse) {
            if matches!(self.peek(), TokenKind::KwIf) {
                // `Else if ... End.`
                let nested = self.parse_if_stmt(self.peek_span())?;
                return Some(Stmt {
                    kind: StmtKind::If {
                        cond,
                        then_branch,
                        else_branch: Some(vec![nested]),
                    },
                    span: start.merge(self.peek_span()),
                    visibility: Visibility::Default,
                });
            }
            let _ = self.eat(&TokenKind::Colon);
            let mut branch = Vec::new();
            while !self.is_eof() && !matches!(self.peek(), TokenKind::KwEnd) {
                let before = self.pos;
                if let Some(s) = self.parse_stmt() {
                    branch.push(s);
                }
                if self.pos == before {
                    self.advance();
                }
            }
            Some(branch)
        } else {
            None
        };

        self.consume_end_block("if")?;
        let end = self.peek_span();
        Some(Stmt {
            kind: StmtKind::If {
                cond,
                then_branch,
                else_branch,
            },
            span: start.merge(end),
            visibility: Visibility::Default,
        })
    }

    fn parse_while_stmt(&mut self, start: Span) -> Option<Stmt> {
        self.advance(); // While / while
        let prev_lbrace = self.stop_at_lbrace;
        self.stop_at_lbrace = true;
        let cond = self.parse_expr()?;
        self.stop_at_lbrace = prev_lbrace;

        let body = self.parse_loop_body("while")?;
        let end = self.peek_span();
        Some(Stmt {
            kind: StmtKind::While { cond, body },
            span: start.merge(end),
            visibility: Visibility::Default,
        })
    }

    fn parse_repeat_stmt(&mut self, start: Span) -> Option<Stmt> {
        self.advance(); // Repeat
        let prev_times = self.stop_at_times;
        let prev_lb = self.stop_at_lbrace;
        self.stop_at_times = true;
        self.stop_at_lbrace = true;
        let count = self.parse_expr()?;
        self.stop_at_times = prev_times;
        self.stop_at_lbrace = prev_lb;
        let _ = self.eat_ident_ci("times");
        let body = self.parse_loop_body("repeat")?;
        let end = self.peek_span();
        Some(Stmt {
            kind: StmtKind::Repeat { count, body },
            span: start.merge(end),
            visibility: Visibility::Default,
        })
    }

    fn parse_for_stmt(&mut self, start: Span) -> Option<Stmt> {
        self.advance(); // For / for
        let _ = self.eat_ident_ci("each");

        let is_pattern = matches!(self.peek(), TokenKind::LParen)
            || (matches!(self.peek(), TokenKind::Ident(_))
                && matches!(self.peek_next(), TokenKind::LBrace));
        if is_pattern {
            let pattern = self.parse_pattern()?;
            if !self.eat_ident_ci("in") {
                self.error(
                    "E0104",
                    "Expected `in` in destructuring `For` loop",
                    "Expected `in <collection>` after destructuring pattern.",
                    self.peek_span(),
                    Some("Example: `For each (k, v) in entries do: ... End.`"),
                );
                self.synchronize_to_next_stmt();
                return None;
            }
            let prev_lb = self.stop_at_lbrace;
            self.stop_at_lbrace = true;
            let iterable = self.parse_expr()?;
            self.stop_at_lbrace = prev_lb;
            let body = self.parse_loop_body("for")?;
            let end = self.peek_span();
            return Some(Stmt {
                kind: StmtKind::ForEachPattern {
                    pattern,
                    iterable,
                    body,
                },
                span: start.merge(end),
                visibility: Visibility::Default,
            });
        }

        let var = self.expect_ident("loop variable")?;

        if self.eat_ident_ci("from") {
            let prev_to = self.stop_at_to;
            self.stop_at_to = true;
            let range_start = self.parse_expr()?;
            self.stop_at_to = prev_to;

            if !self.eat_ident_ci("to") {
                self.error(
                    "E0104",
                    "Expected `to` in range loop",
                    "Expected `to <end>` after `from <start>`.",
                    self.peek_span(),
                    Some("Example: `For i from 1 to 10 do ... End.`"),
                );
                self.synchronize_to_next_stmt();
                return None;
            }
            let prev_inc = self.stop_at_inclusive;
            let prev_lb = self.stop_at_lbrace;
            self.stop_at_inclusive = true;
            self.stop_at_lbrace = true;
            let range_end = self.parse_expr()?;
            self.stop_at_inclusive = prev_inc;
            self.stop_at_lbrace = prev_lb;

            let inclusive = self.eat_ident_ci("inclusive");
            let body = self.parse_loop_body("for")?;
            let end = self.peek_span();
            return Some(Stmt {
                kind: StmtKind::ForRange {
                    var,
                    start: range_start,
                    end: range_end,
                    inclusive,
                    body,
                },
                span: start.merge(end),
                visibility: Visibility::Default,
            });
        }

        if !self.eat_ident_ci("in") {
            self.error(
                "E0104",
                "Expected `in` or `from` in `For` loop",
                "Expected `in <collection>` or `from <start> to <end>`.",
                self.peek_span(),
                Some("Examples: `For each x in items do ... End.` or `For i from 0 to 10 do ... End.`"),
            );
            self.synchronize_to_next_stmt();
            return None;
        }

        let prev_lb = self.stop_at_lbrace;
        self.stop_at_lbrace = true;
        let iterable = self.parse_expr()?;
        self.stop_at_lbrace = prev_lb;

        let body = self.parse_loop_body("for")?;
        let end = self.peek_span();
        Some(Stmt {
            kind: StmtKind::ForEach {
                var,
                iterable,
                body,
            },
            span: start.merge(end),
            visibility: Visibility::Default,
        })
    }

    fn parse_loop_body(&mut self, block_kind: &str) -> Option<Vec<Stmt>> {
        if self.eat(&TokenKind::LBrace) {
            return self.parse_brace_block_stmts();
        }
        let _ = self.eat(&TokenKind::KwDo) || self.eat(&TokenKind::Colon);
        let _ = self.eat(&TokenKind::Colon);
        self.parse_end_block_stmts(block_kind)
    }

    fn parse_brace_block_stmts(&mut self) -> Option<Vec<Stmt>> {
        let mut stmts = Vec::new();
        while !self.is_eof() && !matches!(self.peek(), TokenKind::RBrace) {
            let before = self.pos;
            if let Some(s) = self.parse_stmt() {
                stmts.push(s);
            }
            if self.pos == before {
                self.advance();
            }
        }
        self.expect_token(TokenKind::RBrace, "`}`")?;
        Some(stmts)
    }

    fn parse_end_block_stmts(&mut self, block_kind: &str) -> Option<Vec<Stmt>> {
        let mut stmts = Vec::new();
        while !self.is_eof() && !matches!(self.peek(), TokenKind::KwEnd) {
            let before = self.pos;
            if let Some(s) = self.parse_stmt() {
                stmts.push(s);
            }
            if self.pos == before {
                self.advance();
            }
        }
        self.consume_end_block(block_kind)?;
        Some(stmts)
    }

    fn consume_end_keyword(&mut self, block_kind: &str) -> Option<()> {
        if !self.eat(&TokenKind::KwEnd) {
            self.error(
                "E0106",
                "Unclosed block",
                format!("Expected `End.` to close `{}` block.", block_kind),
                self.peek_span(),
                Some("Add `End.` at the end of the block."),
            );
            return None;
        }
        // Optional trailing block tag like `End if.` / `End function.`
        if matches!(
            self.peek(),
            TokenKind::KwIf | TokenKind::KwWhile | TokenKind::KwFor | TokenKind::KwRepeat | TokenKind::KwTest | TokenKind::KwMatch
        ) || self.check_ident_ci("function")
            || self.check_ident_ci("record")
            || self.check_ident_ci("choice")
        {
            self.advance();
        }
        Some(())
    }

    fn consume_end_block(&mut self, block_kind: &str) -> Option<()> {
        self.consume_end_keyword(block_kind)?;
        let _ = self.eat(&TokenKind::Dot) || self.eat(&TokenKind::Semicolon);
        Some(())
    }

    fn parse_define_stmt(&mut self, start: Span) -> Option<Stmt> {
        self.advance(); // Define
        let define_vis = if self.eat_ident_ci("public") || self.eat_ident_ci("pub") {
            Visibility::Public
        } else if self.eat_ident_ci("private") || self.eat_ident_ci("priv") {
            Visibility::Private
        } else {
            Visibility::Default
        };
        let mut stmt = self.parse_define_body(start)?;
        if define_vis != Visibility::Default && stmt.visibility == Visibility::Default {
            stmt.visibility = define_vis;
        }
        Some(stmt)
    }

    fn parse_define_body(&mut self, start: Span) -> Option<Stmt> {
        if self.eat_ident_ci("constant") {
            let name = self.expect_ident("constant name")?;
            if !self.eat_ident_ci("as") && !self.eat(&TokenKind::Eq) {
                self.error(
                    "E0104",
                    "Expected `as` or `=`",
                    "Expected `as <value>` in `Define constant`.",
                    self.peek_span(),
                    None,
                );
                self.synchronize_to_next_stmt();
                return None;
            }
            let value = self.parse_expr()?;
            let end = value.span;
            self.consume_stmt_terminator(start);
            return Some(Stmt {
                kind: StmtKind::ConstDecl {
                    name,
                    ty: None,
                    value,
                },
                span: start.merge(end),
                visibility: Visibility::Default,
            });
        }

        let is_async_fn = matches!(self.peek(), TokenKind::Ident(s) if s.eq_ignore_ascii_case("async"))
            && matches!(self.peek_next(), TokenKind::Ident(s2) if s2.eq_ignore_ascii_case("function"));
        if is_async_fn {
            self.advance(); // async
        }
        if self.eat_ident_ci("function") {
            let name = self.expect_ident("function name")?;
            let (type_params, mut generic_bounds) = self.parse_type_params_with_bounds();
            let params = if matches!(self.peek(), TokenKind::LParen) {
                self.parse_param_list()?
            } else if self.eat_ident_ci("given") {
                self.parse_english_param_list()?
            } else {
                Vec::new()
            };
            let return_type = if self.eat_ident_ci("returning") || self.eat(&TokenKind::Arrow) {
                Some(self.parse_type_expr()?)
            } else {
                None
            };
            self.parse_where_bounds(&mut generic_bounds);
            let body = if self.eat(&TokenKind::LBrace) {
                self.parse_brace_block_stmts()?
            } else {
                let _ = self.eat(&TokenKind::Colon);
                self.parse_end_block_stmts("function")?
            };
            let end = self.peek_span();
            return Some(Stmt {
                kind: StmtKind::FnDecl(FnDecl {
                    name,
                    is_async: is_async_fn,
                    type_params,
                    generic_bounds,
                    params,
                    return_type,
                    body,
                    span: start.merge(end),
                }),
                span: start.merge(end),
                visibility: Visibility::Default,
            });
        }

        if self.eat_ident_ci("record") {
            return self.parse_record_body(start);
        }

        if self.eat_ident_ci("choice") {
            return self.parse_choice_body(start);
        }

        if self.eat_ident_ci("trait") {
            return self.parse_trait_decl(start);
        }

        self.error(
            "E0104",
            "Expected declaration kind after `Define`",
            "Expected `function`, `record`, `choice`, `trait`, or `constant` after `Define`.",
            self.peek_span(),
            Some("Example: `Define function add(a: Integer, b: Integer) returning Integer: ... End.`"),
        );
        self.synchronize_to_next_stmt();
        None
    }

    fn parse_english_to_fn(&mut self, start: Span) -> Option<Stmt> {
        self.advance(); // To
        let name = self.expect_ident("function name")?;
        let (type_params, mut generic_bounds) = self.parse_type_params_with_bounds();
        let params = if self.eat_ident_ci("given") {
            self.parse_english_param_list()?
        } else if matches!(self.peek(), TokenKind::LParen) {
            self.parse_param_list()?
        } else {
            Vec::new()
        };
        let return_type = if self.eat_ident_ci("returning") || self.eat(&TokenKind::Arrow) {
            Some(self.parse_type_expr()?)
        } else {
            None
        };
        self.parse_where_bounds(&mut generic_bounds);
        let _ = self.eat(&TokenKind::Colon);
        let body = self.parse_end_block_stmts("function")?;
        let end = self.peek_span();
        Some(Stmt {
            kind: StmtKind::FnDecl(FnDecl {
                name,
                is_async: false,
                type_params,
                generic_bounds,
                params,
                return_type,
                body,
                span: start.merge(end),
            }),
            span: start.merge(end),
            visibility: Visibility::Default,
        })
    }

    fn parse_fn_decl(&mut self, start: Span) -> Option<Stmt> {
        self.parse_fn_decl_with_async(start, false)
    }

    fn parse_fn_decl_with_async(&mut self, start: Span, is_async: bool) -> Option<Stmt> {
        self.advance(); // fn
        let name = self.expect_ident("function name")?;
        let (type_params, mut generic_bounds) = self.parse_type_params_with_bounds();
        let params = self.parse_param_list()?;
        let return_type = if self.eat(&TokenKind::Arrow) || self.eat_ident_ci("returning") {
            Some(self.parse_type_expr()?)
        } else {
            None
        };
        self.parse_where_bounds(&mut generic_bounds);
        let body = if self.eat(&TokenKind::LBrace) {
            self.parse_brace_block_stmts()?
        } else {
            let _ = self.eat(&TokenKind::Colon);
            self.parse_end_block_stmts("function")?
        };
        let end = self.peek_span();
        Some(Stmt {
            kind: StmtKind::FnDecl(FnDecl {
                name,
                is_async,
                type_params,
                generic_bounds,
                params,
                return_type,
                body,
                span: start.merge(end),
            }),
            span: start.merge(end),
            visibility: Visibility::Default,
        })
    }

    fn parse_struct_decl(&mut self, start: Span) -> Option<Stmt> {
        self.advance(); // struct
        self.parse_record_body(start)
    }

    fn parse_record_body(&mut self, start: Span) -> Option<Stmt> {
        let name = self.expect_ident("record name")?;
        let (type_params, mut generic_bounds) = self.parse_type_params_with_bounds();
        self.parse_where_bounds(&mut generic_bounds);
        let use_braces = self.eat(&TokenKind::LBrace);
        if !use_braces {
            let _ = self.eat_ident_ci("with") || self.eat(&TokenKind::Colon);
        }
        let mut fields = Vec::new();
        while !self.is_eof() {
            if use_braces && matches!(self.peek(), TokenKind::RBrace) {
                break;
            }
            if !use_braces && matches!(self.peek(), TokenKind::KwEnd) {
                break;
            }
            let fstart = self.peek_span();
            let fname = self.expect_ident("field name")?;
            self.expect_token(TokenKind::Colon, "`:`")?;
            let fty = self.parse_type_expr()?;
            let fend = fty.span();
            fields.push(RecordField {
                name: fname,
                ty: fty,
                span: fstart.merge(fend),
            });
            let _ = self.eat(&TokenKind::Comma) || self.eat(&TokenKind::Semicolon) || self.eat(&TokenKind::Dot);
        }
        if use_braces {
            self.expect_token(TokenKind::RBrace, "`}`")?;
        } else {
            self.consume_end_block("record")?;
        }
        let end = self.peek_span();
        Some(Stmt {
            kind: StmtKind::RecordDecl {
                name,
                type_params,
                generic_bounds,
                fields,
            },
            span: start.merge(end),
            visibility: Visibility::Default,
        })
    }

    fn parse_enum_decl(&mut self, start: Span) -> Option<Stmt> {
        self.advance(); // enum
        self.parse_choice_body(start)
    }

    fn parse_choice_body(&mut self, start: Span) -> Option<Stmt> {
        let name = self.expect_ident("choice name")?;
        let (type_params, mut generic_bounds) = self.parse_type_params_with_bounds();
        self.parse_where_bounds(&mut generic_bounds);
        let use_braces = self.eat(&TokenKind::LBrace);
        if !use_braces {
            let _ = self.eat_ident_ci("with") || self.eat(&TokenKind::Colon);
        }
        let mut variants = Vec::new();
        while !self.is_eof() {
            if use_braces && matches!(self.peek(), TokenKind::RBrace) {
                break;
            }
            if !use_braces && matches!(self.peek(), TokenKind::KwEnd) {
                break;
            }
            let vstart = self.peek_span();
            let vname = self.expect_ident("variant name")?;
            let mut payload = Vec::new();
            if self.eat(&TokenKind::LParen) {
                while !self.is_eof() && !matches!(self.peek(), TokenKind::RParen) {
                    payload.push(self.parse_type_expr()?);
                    if !self.eat(&TokenKind::Comma) {
                        break;
                    }
                }
                self.expect_token(TokenKind::RParen, "`)`")?;
            }
            let vend = self.peek_span();
            variants.push(ChoiceVariant {
                name: vname,
                payload,
                span: vstart.merge(vend),
            });
            let _ = self.eat(&TokenKind::Comma) || self.eat(&TokenKind::Semicolon) || self.eat(&TokenKind::Dot);
        }
        if use_braces {
            self.expect_token(TokenKind::RBrace, "`}`")?;
        } else {
            self.consume_end_block("choice")?;
        }
        let end = self.peek_span();
        Some(Stmt {
            kind: StmtKind::ChoiceDecl {
                name,
                type_params,
                generic_bounds,
                variants,
            },
            span: start.merge(end),
            visibility: Visibility::Default,
        })
    }

    fn looks_like_headed_decl_start(&self) -> bool {
        let Some(t1) = self.tokens.get(self.pos + 1) else {
            return false;
        };
        if !matches!(t1.kind, TokenKind::Ident(_)) {
            return false;
        }
        let mut i = self.pos + 2;
        while let Some(tok) = self.tokens.get(i) {
            if matches!(
                tok.kind,
                TokenKind::LBrace | TokenKind::Lt | TokenKind::Colon
            ) {
                return true;
            }
            if let TokenKind::Ident(w) = &tok.kind
                && (w.eq_ignore_ascii_case("with") || w.eq_ignore_ascii_case("where"))
            {
                return true;
            }
            if matches!(tok.kind, TokenKind::Newline | TokenKind::Eof | TokenKind::Eq) {
                return false;
            }
            i += 1;
        }
        false
    }

    fn looks_like_english_impl_start(&self) -> bool {
        let Some(t1) = self.tokens.get(self.pos + 1) else {
            return false;
        };
        if matches!(&t1.kind, TokenKind::Ident(w) if w.eq_ignore_ascii_case("trait")) {
            return true;
        }
        for i in 1..=5 {
            if let Some(tok) = self.tokens.get(self.pos + i) {
                if matches!(tok.kind, TokenKind::KwFor | TokenKind::Colon) {
                    return true;
                }
                if let TokenKind::Ident(w) = &tok.kind
                    && w.eq_ignore_ascii_case("with")
                {
                    return true;
                }
                if matches!(tok.kind, TokenKind::Newline | TokenKind::Eof | TokenKind::Dot | TokenKind::Eq) {
                    return false;
                }
            }
        }
        false
    }

    fn parse_trait_decl(&mut self, start: Span) -> Option<Stmt> {
        let name = self.expect_ident("trait name")?;
        let (type_params, mut generic_bounds) = self.parse_type_params_with_bounds();
        self.parse_where_bounds(&mut generic_bounds);
        let use_braces = self.eat(&TokenKind::LBrace);
        if !use_braces {
            let _ = self.eat_ident_ci("with") || self.eat(&TokenKind::Colon);
        }
        let mut methods = Vec::new();
        while !self.is_eof() {
            self.skip_newlines();
            if use_braces && matches!(self.peek(), TokenKind::RBrace) {
                break;
            }
            if !use_braces && matches!(self.peek(), TokenKind::KwEnd) {
                break;
            }
            let mstart = self.peek_span();
            let has_header_kw = self.eat(&TokenKind::KwFn)
                || self.eat_ident_ci("to")
                || (self.eat(&TokenKind::KwDefine) && self.eat_ident_ci("function"));
            if !has_header_kw && !matches!(self.peek(), TokenKind::Ident(_)) {
                self.error(
                    "E0104",
                    "Expected method signature inside `trait` block",
                    "Expected `fn <name>(...)` or `To <name> ...` inside `trait`.",
                    self.peek_span(),
                    None,
                );
                self.synchronize_to_next_stmt();
                break;
            }
            let mname = self.expect_ident("trait method name")?;
            let (mtp, mut mbounds) = self.parse_type_params_with_bounds();
            let params = if matches!(self.peek(), TokenKind::LParen) {
                self.parse_param_list()?
            } else if self.eat_ident_ci("given") {
                self.parse_english_param_list()?
            } else {
                Vec::new()
            };
            let return_type = if self.eat(&TokenKind::Arrow) || self.eat_ident_ci("returning") {
                Some(self.parse_type_expr()?)
            } else {
                None
            };
            self.parse_where_bounds(&mut mbounds);
            let default_body = if self.eat(&TokenKind::LBrace) {
                Some(self.parse_brace_block_stmts()?)
            } else if !use_braces && self.eat(&TokenKind::Colon) {
                Some(self.parse_end_block_stmts("function")?)
            } else {
                let _ = self.eat(&TokenKind::Dot)
                    || self.eat(&TokenKind::Semicolon)
                    || self.eat(&TokenKind::Comma);
                None
            };
            let mend = self.peek_span();
            methods.push(TraitMethodSig {
                name: mname,
                type_params: mtp,
                generic_bounds: mbounds,
                params,
                return_type,
                default_body,
                span: mstart.merge(mend),
            });
        }
        if use_braces {
            self.expect_token(TokenKind::RBrace, "`}`")?;
        } else {
            self.consume_end_block("trait")?;
        }
        let end = self.peek_span();
        Some(Stmt {
            kind: StmtKind::TraitDecl {
                name,
                type_params,
                generic_bounds,
                methods,
            },
            span: start.merge(end),
            visibility: Visibility::Default,
        })
    }

    fn parse_english_impl_block(&mut self, start: Span) -> Option<Stmt> {
        self.advance(); // Implement
        let _ = self.eat_ident_ci("trait");
        self.parse_impl_body(start)
    }

    fn parse_impl_block(&mut self, start: Span) -> Option<Stmt> {
        self.advance(); // impl
        if self.eat(&TokenKind::Lt) {
            // `impl<T> Trait<T> for Type<T>` declarations are not supported:
            // generic implementations must name concrete type arguments
            // (`impl Trait<Integer> for Box<Integer>`).
            let mut params = Vec::new();
            while !self.is_eof() && !matches!(self.peek(), TokenKind::Gt) {
                if let Some(p) = self.expect_ident("type parameter") {
                    params.push(p);
                } else {
                    break;
                }
                if !self.eat(&TokenKind::Comma) {
                    break;
                }
            }
            let _ = self.expect_token(TokenKind::Gt, "`>`");
            self.error(
                "E0104",
                "Generic `impl<T>` declarations are not supported",
                "Generic type parameters on `impl` blocks are not supported. Use a concrete instantiation such as `impl Container<Integer> for Box<Integer>`.",
                start.merge(self.peek_span()),
                Some(&format!(
                    "For example: `impl Container<Integer> for Box<Integer> {{ ... }}` (type parameters `<{}>` cannot be declared on `impl`).",
                    params.join(", ")
                )),
            );
            // Recover by parsing the remainder as a concrete impl if present.
            return self.parse_impl_body(start);
        }
        self.parse_impl_body(start)
    }

    fn parse_impl_body(&mut self, start: Span) -> Option<Stmt> {
        let first = self.expect_ident("trait or type name")?;
        let first_args = self.parse_impl_type_args();
        let (trait_name, trait_args, target, target_args) = if self.eat(&TokenKind::KwFor) {
            let tgt = self.expect_ident("target type name")?;
            let tgt_args = self.parse_impl_type_args();
            (Some(first), first_args, tgt, tgt_args)
        } else {
            (None, Vec::new(), first, first_args)
        };
        let use_braces = self.eat(&TokenKind::LBrace);
        if !use_braces {
            let _ = self.eat_ident_ci("with") || self.eat(&TokenKind::Colon);
        }
        let mut methods = Vec::new();
        while !self.is_eof() {
            self.skip_newlines();
            if use_braces && matches!(self.peek(), TokenKind::RBrace) {
                break;
            }
            if !use_braces && matches!(self.peek(), TokenKind::KwEnd) {
                break;
            }
            if let Some(Stmt {
                kind: StmtKind::FnDecl(f),
                ..
            }) = self.parse_stmt()
            {
                methods.push(f);
            } else {
                self.error(
                    "E0104",
                    "Expected method inside `impl` block",
                    "Only function declarations are permitted inside `impl` blocks.",
                    self.peek_span(),
                    None,
                );
                self.synchronize_to_next_stmt();
            }
        }
        if use_braces {
            self.expect_token(TokenKind::RBrace, "`}`")?;
        } else {
            self.consume_end_block("impl")?;
        }
        Some(Stmt {
            kind: StmtKind::ImplBlock {
                trait_name,
                trait_args,
                target,
                target_args,
                methods,
            },
            span: start.merge(self.peek_span()),
            visibility: Visibility::Default,
        })
    }

    fn parse_test_block(&mut self, start: Span) -> Option<Stmt> {
        self.advance(); // Test / test
        let name = match self.peek().clone() {
            TokenKind::StringLit(s) => {
                self.advance();
                s
            }
            TokenKind::Ident(s) => {
                self.advance();
                s
            }
            _ => {
                self.error(
                    "E0104",
                    "Expected test name",
                    "Expected a string literal name after `Test`.",
                    self.peek_span(),
                    Some("Example: `Test \"arithmetic works\": Assert 2 + 2 equals 4. End.`"),
                );
                self.synchronize_to_next_stmt();
                return None;
            }
        };
        let body = if self.eat(&TokenKind::LBrace) {
            self.parse_brace_block_stmts()?
        } else {
            let _ = self.eat(&TokenKind::Colon);
            self.parse_end_block_stmts("test")?
        };
        let end = self.peek_span();
        Some(Stmt {
            kind: StmtKind::TestBlock { name, body },
            span: start.merge(end),
            visibility: Visibility::Default,
        })
    }

    fn parse_assert_stmt(&mut self, start: Span) -> Option<Stmt> {
        self.advance(); // Assert / assert
        let prev_eq = self.stop_at_equals;
        self.stop_at_equals = false;
        let cond = self.parse_expr()?;
        self.stop_at_equals = prev_eq;
        let message = if self.eat(&TokenKind::Comma) {
            if let TokenKind::StringLit(s) = self.peek().clone() {
                self.advance();
                Some(s)
            } else {
                None
            }
        } else {
            None
        };
        let end = cond.span;
        self.consume_stmt_terminator(start);
        Some(Stmt {
            kind: StmtKind::Assert {
                cond,
                expected: None,
                message,
            },
            span: start.merge(end),
            visibility: Visibility::Default,
        })
    }

    fn parse_run_concurrently(&mut self, start: Span) -> Option<Stmt> {
        self.advance(); // Run
        self.advance(); // concurrently
        let _ = self.eat(&TokenKind::Colon);
        let body = self.parse_end_block_stmts("concurrent")?;
        let end = self.peek_span();
        Some(Stmt {
            kind: StmtKind::Expr(Expr {
                kind: ExprKind::Spawn(body),
                span: start.merge(end),
            }),
            span: start.merge(end),
            visibility: Visibility::Default,
        })
    }

    fn parse_expr_or_assign_stmt(&mut self, start: Span) -> Option<Stmt> {
        // Detect ambiguous free-form English sentences like `Make the application better.` or `Add 5 and 3.`
        if let TokenKind::Ident(first) = self.peek().clone() {
            let is_physics_lead =
                self.active_extensions.contains("physics") && first.eq_ignore_ascii_case("square");
            let is_unary_english = first.eq_ignore_ascii_case("borrow")
                || first.eq_ignore_ascii_case("move")
                || first.eq_ignore_ascii_case("clone")
                || (first.eq_ignore_ascii_case("mutably")
                    && matches!(self.peek_next(), TokenKind::Ident(w) if w.eq_ignore_ascii_case("borrow")));
            if !self.custom_rules.contains_key(&first) && !is_physics_lead && !is_unary_english
                && let Some(next_raw) = self.tokens.get(self.pos + 1) {
                    let same_line_unrecognized = match &next_raw.kind {
                        TokenKind::Ident(second) => {
                            !is_infix_english_word(second)
                                && !is_postfix_extension_word(second, &self.active_extensions)
                        }
                        TokenKind::IntLit(_)
                        | TokenKind::FloatLit(_)
                        | TokenKind::StringLit(_)
                        | TokenKind::CharLit(_)
                        | TokenKind::BoolLit(_)
                        | TokenKind::NothingLit
                        | TokenKind::KwLet
                        | TokenKind::KwSet
                        | TokenKind::KwCalculate
                        | TokenKind::KwYield
                        | TokenKind::KwPrint
                        | TokenKind::KwIf
                        | TokenKind::KwWhile
                        | TokenKind::KwFor
                        | TokenKind::KwRepeat
                        | TokenKind::KwReturn
                        | TokenKind::KwDefine
                        | TokenKind::KwFn
                        | TokenKind::KwMatch
                        | TokenKind::KwAssert
                        | TokenKind::KwSpawn
                        | TokenKind::KwAwait => true,
                        _ => false,
                    };
                    if same_line_unrecognized {
                        let preview = format!("{} {}", first, next_raw.lexeme);
                        self.error(
                            "E0105",
                            "Unrecognized or ambiguous English instruction",
                            format!(
                                "Instruction starting with `{}` does not match any deterministic SYLA grammar rule.",
                                preview
                            ),
                            start,
                            Some("Use valid controlled English such as `Let x be ...`, `Calculate y as ...`, `Set x to ...`, `If ... then ... End.`, or `Yield ...`."),
                        );
                        self.synchronize_to_next_stmt();
                        return None;
                    }
                }
        }

        let expr = self.parse_expr()?;
        let op = match self.peek() {
            TokenKind::Eq => None,
            TokenKind::PlusEq => Some(BinaryOp::Add),
            TokenKind::MinusEq => Some(BinaryOp::Sub),
            TokenKind::StarEq => Some(BinaryOp::Mul),
            TokenKind::SlashEq => Some(BinaryOp::Div),
            TokenKind::PercentEq => Some(BinaryOp::Mod),
            _ => {
                let end = expr.span;
                self.consume_stmt_terminator(start);
                return Some(Stmt {
                    kind: StmtKind::Expr(expr),
                    span: start.merge(end),
                    visibility: Visibility::Default,
                });
            }
        };

        self.advance(); // = or += etc.
        let value = self.parse_expr()?;
        let end = value.span;
        self.consume_stmt_terminator(start);

        match expr.kind {
            ExprKind::Ident(name) if op.is_none() => {
                // Conventional implicit declaration OR reassignment (resolved deterministically by sema!)
                Some(Stmt {
                    kind: StmtKind::VarDecl {
                        name,
                        mutable: false,
                        ty: None,
                        value,
                        style: SyntaxStyle::Conventional,
                    },
                    span: start.merge(end),
                    visibility: Visibility::Default,
                })
            }
            ExprKind::Ident(name) => Some(Stmt {
                kind: StmtKind::Assign {
                    target: AssignTarget::Ident(name, expr.span),
                    op,
                    value,
                },
                span: start.merge(end),
                visibility: Visibility::Default,
            }),
            ExprKind::FieldAccess { object, field } => Some(Stmt {
                kind: StmtKind::Assign {
                    target: AssignTarget::Field {
                        object: *object,
                        field,
                        span: expr.span,
                    },
                    op,
                    value,
                },
                span: start.merge(end),
                visibility: Visibility::Default,
            }),
            ExprKind::Index { object, index } => Some(Stmt {
                kind: StmtKind::Assign {
                    target: AssignTarget::Index {
                        object: *object,
                        index: *index,
                        span: expr.span,
                    },
                    op,
                    value,
                },
                span: start.merge(end),
                visibility: Visibility::Default,
            }),
            _ => {
                self.error(
                    "E0104",
                    "Invalid assignment target",
                    "Left-hand side of assignment must be a variable, field, or index.",
                    expr.span,
                    None,
                );
                None
            }
        }
    }

    fn parse_type_params_with_bounds(&mut self) -> (Vec<String>, GenericBounds) {
        let mut params = Vec::new();
        let mut bounds = Vec::new();
        if self.eat(&TokenKind::Lt) {
            while !self.is_eof() && !matches!(self.peek(), TokenKind::Gt) {
                if let Some(p) = self.expect_ident("type parameter") {
                    if self.eat(&TokenKind::Colon) {
                        let pbounds = self.parse_bound_list_types();
                        if !pbounds.is_empty() {
                            bounds.push((p.clone(), pbounds));
                        }
                    }
                    params.push(p);
                } else {
                    break;
                }
                if !self.eat(&TokenKind::Comma) {
                    break;
                }
            }
            let _ = self.expect_token(TokenKind::Gt, "`>`");
        }
        (params, bounds)
    }

    /// Parses `Trait + Trait<Arg>` as one bound, keeping the exact type
    /// arguments. The bound identity is `Trait<Arg>` in canonical form.
    fn parse_bound_list_types(&mut self) -> Vec<TraitBound> {
        let mut pbounds = Vec::new();
        while let Some(b) = self.expect_ident("trait bound") {
            let bspan = self.peek_span();
            let mut args = Vec::new();
            if self.eat(&TokenKind::Lt) {
                while !self.is_eof() && !matches!(self.peek(), TokenKind::Gt) {
                    match self.parse_type_expr() {
                        Some(a) => args.push(a),
                        None => break,
                    }
                    if !self.eat(&TokenKind::Comma) {
                        break;
                    }
                }
                let _ = self.expect_token(TokenKind::Gt, "`>`");
            }
            pbounds.push(TraitBound { name: b, args, span: bspan });
            if !self.eat(&TokenKind::Plus) {
                break;
            }
        }
        pbounds
    }

    /// Parses `<Type, Type>` type arguments after an `impl` name. Returns
    /// an empty vector when no `<` follows.
    fn parse_impl_type_args(&mut self) -> Vec<TypeExpr> {
        let mut args = Vec::new();
        if self.eat(&TokenKind::Lt) {
            while !self.is_eof() && !matches!(self.peek(), TokenKind::Gt) {
                match self.parse_type_expr() {
                    Some(a) => args.push(a),
                    None => break,
                }
                if !self.eat(&TokenKind::Comma) {
                    break;
                }
            }
            let _ = self.expect_token(TokenKind::Gt, "`>`");
        }
        args
    }

    fn parse_where_bounds(&mut self, bounds: &mut GenericBounds) {
        if !self.check_ident_ci("where") {
            return;
        }
        let Some(next) = self.tokens.get(self.pos + 1) else {
            return;
        };
        if !matches!(next.kind, TokenKind::Ident(_)) {
            return;
        }
        self.advance(); // where
        while let Some(tp) = self.expect_ident("type parameter in `where` clause") {
            if !self.eat(&TokenKind::Colon) {
                break;
            }
            let tbounds = self.parse_bound_list_types();
            if !tbounds.is_empty() {
                if let Some((_, existing)) = bounds.iter_mut().find(|(p, _)| p == &tp) {
                    for tb in tbounds {
                        if !existing.iter().any(|e| e.name == tb.name && e.args == tb.args) {
                            existing.push(tb);
                        }
                    }
                } else {
                    bounds.push((tp, tbounds));
                }
            }
            if !self.eat(&TokenKind::Comma) {
                break;
            }
        }
    }

    fn parse_param_list(&mut self) -> Option<Vec<Param>> {
        self.expect_token(TokenKind::LParen, "`(`")?;
        let mut params = Vec::new();
        while !self.is_eof() && !matches!(self.peek(), TokenKind::RParen) {
            let pstart = self.peek_span();
            let ownership = self.parse_param_ownership();
            let name = self.expect_ident("parameter name")?;
            let ty = if self.eat(&TokenKind::Colon) {
                Some(self.parse_type_expr()?)
            } else {
                None
            };
            let pend = ty.as_ref().map(|t| t.span()).unwrap_or(pstart);
            params.push(Param {
                name,
                ownership,
                ty,
                span: pstart.merge(pend),
            });
            if !self.eat(&TokenKind::Comma) {
                break;
            }
        }
        self.expect_token(TokenKind::RParen, "`)`")?;
        Some(params)
    }

    fn parse_english_param_list(&mut self) -> Option<Vec<Param>> {
        let mut params = Vec::new();
        loop {
            if matches!(self.peek(), TokenKind::Colon | TokenKind::Arrow | TokenKind::LBrace)
                || self.check_ident_ci("returning")
            {
                break;
            }
            let pstart = self.peek_span();
            let ownership = self.parse_param_ownership();
            let name = self.expect_ident("parameter name")?;
            let ty = if self.eat(&TokenKind::Colon) || self.eat_ident_ci("as") {
                Some(self.parse_type_expr()?)
            } else {
                None
            };
            params.push(Param {
                name,
                ownership,
                ty,
                span: pstart.merge(self.peek_span()),
            });
            if !(self.eat(&TokenKind::Comma) || self.eat(&TokenKind::KwAnd)) {
                break;
            }
        }
        Some(params)
    }

    fn parse_param_ownership(&mut self) -> OwnershipMode {
        if self.eat_ident_ci("own") || self.eat_ident_ci("move") {
            OwnershipMode::Owned
        } else if self.eat_ident_ci("mutably") {
            let _ = self.eat_ident_ci("borrow");
            OwnershipMode::BorrowMut
        } else if self.eat_ident_ci("borrow") {
            OwnershipMode::Borrow
        } else if self.eat(&TokenKind::Amp) {
            if self.eat(&TokenKind::KwMut) {
                OwnershipMode::BorrowMut
            } else {
                OwnershipMode::Borrow
            }
        } else {
            OwnershipMode::Default
        }
    }

    fn parse_type_expr(&mut self) -> Option<TypeExpr> {
        self.with_depth(|p| p.parse_type_expr_inner())
    }

    fn parse_type_expr_inner(&mut self) -> Option<TypeExpr> {
        let start = self.peek_span();
        if self.eat(&TokenKind::Amp) {
            let mutable = self.eat(&TokenKind::KwMut);
            let inner = self.parse_type_expr()?;
            let span = start.merge(inner.span());
            return Some(TypeExpr::Reference {
                mutable,
                inner: Box::new(inner),
                span,
            });
        }
        if self.eat(&TokenKind::LParen) {
            if self.eat(&TokenKind::RParen) {
                // `() -> T` is a function type with no parameters; `()` alone is Unit.
                if self.eat(&TokenKind::Arrow) {
                    let ret = self.parse_type_expr()?;
                    let span = start.merge(ret.span());
                    return Some(TypeExpr::Function {
                        params: Vec::new(),
                        ret: Box::new(ret),
                        span,
                    });
                }
                return Some(TypeExpr::Unit(start));
            }
            let mut elems = vec![self.parse_type_expr()?];
            while self.eat(&TokenKind::Comma) {
                elems.push(self.parse_type_expr()?);
            }
            self.expect_token(TokenKind::RParen, "`)`")?;
            // `(A, B) -> R` is a function type; otherwise this is grouping or a tuple.
            if self.eat(&TokenKind::Arrow) {
                let ret = self.parse_type_expr()?;
                let span = start.merge(ret.span());
                return Some(TypeExpr::Function {
                    params: elems,
                    ret: Box::new(ret),
                    span,
                });
            }
            if elems.len() == 1 {
                return Some(elems.remove(0));
            }
            let end = self.peek_span();
            return Some(TypeExpr::Tuple {
                elements: elems,
                span: start.merge(end),
            });
        }

        let canonical = if matches!(self.peek(), TokenKind::KwSet) {
            self.advance();
            "Set".to_string()
        } else {
            let mut segs = vec![self.expect_ident("type name")?];
            while self.eat(&TokenKind::ColonColon) {
                segs.push(self.expect_ident("type path segment")?);
            }
            if segs.len() == 1 {
                normalize_type_name(&segs[0])
            } else {
                segs.join("::")
            }
        };
        let mut generics = Vec::new();
        if self.eat(&TokenKind::Lt) {
            while !self.is_eof() && !matches!(self.peek(), TokenKind::Gt) {
                generics.push(self.parse_type_expr()?);
                if !self.eat(&TokenKind::Comma) {
                    break;
                }
            }
            self.expect_token(TokenKind::Gt, "`>`")?;
        } else if self.eat_ident_ci("of") {
            generics.push(self.parse_type_expr()?);
        }
        let end = self.prev_span();
        Some(TypeExpr::Named {
            name: canonical,
            generics,
            span: start.merge(end),
        })
    }

    // ---- Expression Parser (Precedence Climbing) ----

    fn parse_expr(&mut self) -> Option<Expr> {
        self.with_depth(|p| p.parse_pipeline())
    }

    fn parse_pipeline(&mut self) -> Option<Expr> {
        let mut expr = self.parse_or()?;
        while self.eat(&TokenKind::PipeGt) {
            let rhs = self.parse_or()?;
            let span = expr.span.merge(rhs.span);
            expr = match rhs.kind {
                ExprKind::Call { callee, mut args } => {
                    args.insert(0, expr);
                    Expr {
                        kind: ExprKind::Call { callee, args },
                        span,
                    }
                }
                _ => Expr {
                    kind: ExprKind::Call {
                        callee: Box::new(rhs),
                        args: vec![expr],
                    },
                    span,
                },
            };
        }
        Some(expr)
    }

    fn parse_or(&mut self) -> Option<Expr> {
        let mut left = self.parse_and()?;
        while matches!(self.peek(), TokenKind::OrOr | TokenKind::KwOr) {
            self.advance();
            let right = self.parse_and()?;
            let span = left.span.merge(right.span);
            left = Expr {
                kind: ExprKind::Binary {
                    op: BinaryOp::Or,
                    left: Box::new(left),
                    right: Box::new(right),
                },
                span,
            };
        }
        Some(left)
    }

    fn parse_and(&mut self) -> Option<Expr> {
        let mut left = self.parse_comparison()?;
        while matches!(self.peek(), TokenKind::AndAnd | TokenKind::KwAnd) {
            self.advance();
            let right = self.parse_comparison()?;
            let span = left.span.merge(right.span);
            left = Expr {
                kind: ExprKind::Binary {
                    op: BinaryOp::And,
                    left: Box::new(left),
                    right: Box::new(right),
                },
                span,
            };
        }
        Some(left)
    }

    fn parse_comparison(&mut self) -> Option<Expr> {
        let left = self.parse_range()?;
        if let Some(op) = self.try_eat_comparison_op() {
            let right = self.parse_range()?;
            // Reject chained unparenthesized comparisons to prevent ambiguity
            if self.peek_comparison_op() {
                self.error(
                    "E0107",
                    "Ambiguous chained comparison",
                    "Comparison operators cannot be chained without parentheses or `and`.",
                    right.span,
                    Some("Write e.g. `a < b and b < c`."),
                );
                while self.try_eat_comparison_op().is_some() {
                    if self.parse_range().is_none() {
                        break;
                    }
                }
            }
            let span = left.span.merge(right.span);
            return Some(Expr {
                kind: ExprKind::Binary {
                    op,
                    left: Box::new(left),
                    right: Box::new(right),
                },
                span,
            });
        }
        Some(left)
    }

    fn peek_comparison_op(&self) -> bool {
        if matches!(
            self.peek(),
            TokenKind::EqEq | TokenKind::NotEq | TokenKind::Lt | TokenKind::LtEq | TokenKind::Gt | TokenKind::GtEq
        ) {
            return true;
        }
        if !self.stop_at_equals && self.check_ident_ci("equals") {
            return true;
        }
        self.check_ident_ci("is")
    }

    fn try_eat_comparison_op(&mut self) -> Option<BinaryOp> {
        match self.peek() {
            TokenKind::EqEq => {
                self.advance();
                return Some(BinaryOp::Eq);
            }
            TokenKind::NotEq => {
                self.advance();
                return Some(BinaryOp::NotEq);
            }
            TokenKind::Lt => {
                self.advance();
                return Some(BinaryOp::Lt);
            }
            TokenKind::LtEq => {
                self.advance();
                return Some(BinaryOp::LtEq);
            }
            TokenKind::Gt => {
                self.advance();
                return Some(BinaryOp::Gt);
            }
            TokenKind::GtEq => {
                self.advance();
                return Some(BinaryOp::GtEq);
            }
            _ => {}
        }
        if !self.stop_at_equals && self.eat_ident_ci("equals") {
            return Some(BinaryOp::Eq);
        }
        if self.check_ident_ci("is") {
            let saved = self.pos;
            self.advance(); // is
            if self.eat(&TokenKind::KwNot) && self.eat_ident_ci("equal") && self.eat_ident_ci("to") {
                return Some(BinaryOp::NotEq);
            }
            self.pos = saved;
            self.advance(); // is
            if self.eat_ident_ci("equal") && self.eat_ident_ci("to") {
                return Some(BinaryOp::Eq);
            }
            self.pos = saved;
            self.advance();
            if self.eat_ident_ci("greater") && self.eat_ident_ci("than") {
                let after_gt = self.pos;
                if self.eat(&TokenKind::KwOr) && self.eat_ident_ci("equal") && self.eat_ident_ci("to") {
                    return Some(BinaryOp::GtEq);
                }
                self.pos = after_gt;
                return Some(BinaryOp::Gt);
            }
            self.pos = saved;
            self.advance();
            if self.eat_ident_ci("less") && self.eat_ident_ci("than") {
                let after_lt = self.pos;
                if self.eat(&TokenKind::KwOr) && self.eat_ident_ci("equal") && self.eat_ident_ci("to") {
                    return Some(BinaryOp::LtEq);
                }
                self.pos = after_lt;
                return Some(BinaryOp::Lt);
            }
            self.pos = saved;
            self.advance();
            if self.eat_ident_ci("at") {
                if self.eat_ident_ci("least") {
                    return Some(BinaryOp::GtEq);
                }
                if self.eat_ident_ci("most") {
                    return Some(BinaryOp::LtEq);
                }
            }
            self.pos = saved;
        }
        None
    }

    fn parse_range(&mut self) -> Option<Expr> {
        let left = self.parse_additive()?;
        let (inclusive, has_range) = if self.eat(&TokenKind::DotDotEq) {
            (true, true)
        } else if self.eat(&TokenKind::DotDot) {
            (false, true)
        } else {
            (false, false)
        };
        if has_range {
            let right = self.parse_additive()?;
            if matches!(self.peek(), TokenKind::DotDot | TokenKind::DotDotEq) {
                self.error(
                    "E0107",
                    "Ambiguous chained range",
                    "Range operators cannot be chained without parentheses.",
                    right.span,
                    Some("Parenthesize range expressions explicitly."),
                );
                while self.eat(&TokenKind::DotDot) || self.eat(&TokenKind::DotDotEq) {
                    if self.parse_additive().is_none() {
                        break;
                    }
                }
            }
            let span = left.span.merge(right.span);
            return Some(Expr {
                kind: ExprKind::Range {
                    start: Box::new(left),
                    end: Box::new(right),
                    inclusive,
                },
                span,
            });
        }
        Some(left)
    }

    fn parse_additive(&mut self) -> Option<Expr> {
        let mut left = self.parse_multiplicative()?;
        loop {
            let op = match self.peek() {
                TokenKind::Plus => {
                    self.advance();
                    BinaryOp::Add
                }
                TokenKind::Minus => {
                    self.advance();
                    BinaryOp::Sub
                }
                TokenKind::Ident(s) if s == "plus" => {
                    self.advance();
                    BinaryOp::Add
                }
                TokenKind::Ident(s) if s == "minus" => {
                    self.advance();
                    BinaryOp::Sub
                }
                _ => break,
            };
            let right = self.parse_multiplicative()?;
            let span = left.span.merge(right.span);
            left = Expr {
                kind: ExprKind::Binary {
                    op,
                    left: Box::new(left),
                    right: Box::new(right),
                },
                span,
            };
        }
        Some(left)
    }

    fn parse_multiplicative(&mut self) -> Option<Expr> {
        let mut left = self.parse_power()?;
        loop {
            let op = if self.eat(&TokenKind::Star) {
                BinaryOp::Mul
            } else if self.eat(&TokenKind::Slash) {
                BinaryOp::Div
            } else if self.eat(&TokenKind::Percent) {
                BinaryOp::Mod
            } else if !self.stop_at_times && self.eat_ident_ci("times") {
                BinaryOp::Mul
            } else if self.eat_ident_ci("modulo") {
                BinaryOp::Mod
            } else if self.check_ident_ci("multiplied") {
                let saved = self.pos;
                self.advance();
                if self.eat_ident_ci("by") {
                    BinaryOp::Mul
                } else {
                    self.pos = saved;
                    break;
                }
            } else if self.check_ident_ci("divided") {
                let saved = self.pos;
                self.advance();
                if self.eat_ident_ci("by") {
                    BinaryOp::Div
                } else {
                    self.pos = saved;
                    break;
                }
            } else if self.active_extensions.contains("finance") && self.check_ident_ci("percent") {
                // `15 percent of price` -> `((left as Float) / 100.0) * (rhs as Float)`
                let saved = self.pos;
                self.advance();
                if self.eat_ident_ci("of") {
                    let rhs = self.parse_power()?;
                    let lspan = left.span;
                    let rspan = rhs.span;
                    let span = lspan.merge(rspan);
                    let float_ty = TypeExpr::Named {
                        name: "Float".into(),
                        generics: vec![],
                        span: lspan,
                    };
                    let left_float = Expr {
                        kind: ExprKind::Cast {
                            expr: Box::new(left),
                            target_type: float_ty.clone(),
                        },
                        span: lspan,
                    };
                    let rhs_float = Expr {
                        kind: ExprKind::Cast {
                            expr: Box::new(rhs),
                            target_type: TypeExpr::Named {
                                name: "Float".into(),
                                generics: vec![],
                                span: rspan,
                            },
                        },
                        span: rspan,
                    };
                    let hundred = Expr {
                        kind: ExprKind::Literal(Literal::Float(100.0)),
                        span: lspan,
                    };
                    let pct_ratio = Expr {
                        kind: ExprKind::Binary {
                            op: BinaryOp::Div,
                            left: Box::new(left_float),
                            right: Box::new(hundred),
                        },
                        span: lspan,
                    };
                    left = Expr {
                        kind: ExprKind::Binary {
                            op: BinaryOp::Mul,
                            left: Box::new(pct_ratio),
                            right: Box::new(rhs_float),
                        },
                        span,
                    };
                    continue;
                }
                self.pos = saved;
                break;
            } else {
                break;
            };

            let right = self.parse_power()?;
            let span = left.span.merge(right.span);
            left = Expr {
                kind: ExprKind::Binary {
                    op,
                    left: Box::new(left),
                    right: Box::new(right),
                },
                span,
            };
        }
        Some(left)
    }

    fn parse_power(&mut self) -> Option<Expr> {
        let base = self.parse_unary()?;
        let is_pow = if self.eat(&TokenKind::Power) {
            true
        } else if !self.stop_at_to && self.check_ident_ci("to") {
            let saved = self.pos;
            self.advance(); // to
            let _ = self.eat_ident_ci("the");
            if self.eat_ident_ci("power") && self.eat_ident_ci("of") {
                true
            } else {
                self.pos = saved;
                false
            }
        } else {
            false
        };
        if is_pow {
            let exp = self.with_depth(|p| p.parse_power())?;
            let span = base.span.merge(exp.span);
            return Some(Expr {
                kind: ExprKind::Binary {
                    op: BinaryOp::Pow,
                    left: Box::new(base),
                    right: Box::new(exp),
                },
                span,
            });
        }
        Some(base)
    }

    fn parse_unary(&mut self) -> Option<Expr> {
        self.with_depth(|p| p.parse_unary_inner())
    }

    fn parse_unary_inner(&mut self) -> Option<Expr> {
        let start = self.peek_span();
        if self.eat(&TokenKind::Minus) {
            let expr = self.parse_unary()?;
            let span = start.merge(expr.span);
            return Some(Expr {
                kind: ExprKind::Unary {
                    op: UnaryOp::Neg,
                    expr: Box::new(expr),
                },
                span,
            });
        }
        if self.eat(&TokenKind::Plus) {
            return self.parse_unary();
        }
        if self.eat(&TokenKind::Bang) || self.eat(&TokenKind::KwNot) {
            let expr = self.parse_unary()?;
            let span = start.merge(expr.span);
            return Some(Expr {
                kind: ExprKind::Unary {
                    op: UnaryOp::Not,
                    expr: Box::new(expr),
                },
                span,
            });
        }
        if self.eat(&TokenKind::Amp) {
            let mutable = self.eat(&TokenKind::KwMut);
            let expr = self.parse_unary()?;
            let span = start.merge(expr.span);
            return Some(Expr {
                kind: ExprKind::Borrow {
                    expr: Box::new(expr),
                    mutable,
                },
                span,
            });
        }
        if self.check_ident_ci("Borrow") && !matches!(self.peek_next(), TokenKind::Eq | TokenKind::Dot) {
            self.advance();
            let expr = self.parse_unary()?;
            let span = start.merge(expr.span);
            return Some(Expr {
                kind: ExprKind::Borrow {
                    expr: Box::new(expr),
                    mutable: false,
                },
                span,
            });
        }
        if self.check_ident_ci("Mutably") && matches!(self.peek_next(), TokenKind::Ident(w) if w.eq_ignore_ascii_case("borrow")) {
            self.advance();
            self.advance();
            let expr = self.parse_unary()?;
            let span = start.merge(expr.span);
            return Some(Expr {
                kind: ExprKind::Borrow {
                    expr: Box::new(expr),
                    mutable: true,
                },
                span,
            });
        }
        if self.check_ident_ci("Move") && !matches!(self.peek_next(), TokenKind::Eq | TokenKind::Dot) {
            self.advance();
            let expr = self.parse_unary()?;
            let span = start.merge(expr.span);
            return Some(Expr {
                kind: ExprKind::Move(Box::new(expr)),
                span,
            });
        }
        if self.check_ident_ci("Clone") && !matches!(self.peek_next(), TokenKind::Eq | TokenKind::Dot) {
            self.advance();
            let expr = self.parse_unary()?;
            let span = start.merge(expr.span);
            return Some(Expr {
                kind: ExprKind::Clone(Box::new(expr)),
                span,
            });
        }
        if self.eat(&TokenKind::KwAwait) {
            let expr = self.parse_unary()?;
            let span = start.merge(expr.span);
            return Some(Expr {
                kind: ExprKind::Await(Box::new(expr)),
                span,
            });
        }
        self.parse_postfix()
    }

    fn parse_postfix(&mut self) -> Option<Expr> {
        let mut expr = self.parse_primary()?;
        loop {
            if self.eat(&TokenKind::LParen) {
                let args = self.parse_arg_list()?;
                let end = self.prev_span();
                let span = expr.span.merge(end);
                expr = Expr {
                    kind: ExprKind::Call {
                        callee: Box::new(expr),
                        args,
                    },
                    span,
                };
            } else if self.eat(&TokenKind::LBracket) {
                let index = self.with_cleared_stop_flags(|p| p.parse_expr())?;
                let rbr = self.expect_token(TokenKind::RBracket, "`]`")?;
                let span = expr.span.merge(rbr.span);
                expr = Expr {
                    kind: ExprKind::Index {
                        object: Box::new(expr),
                        index: Box::new(index),
                    },
                    span,
                };
            } else if self.eat_adjacent_dot() {
                let (member, mspan) = self.expect_member_name("field or method name")?;
                if self.eat(&TokenKind::LParen) {
                    let args = self.parse_arg_list()?;
                    let span = expr.span.merge(self.prev_span());
                    expr = Expr {
                        kind: ExprKind::MethodCall {
                            receiver: Box::new(expr),
                            method: member,
                            args,
                        },
                        span,
                    };
                } else {
                    let span = expr.span.merge(mspan);
                    expr = Expr {
                        kind: ExprKind::FieldAccess {
                            object: Box::new(expr),
                            field: member,
                        },
                        span,
                    };
                }
            } else if self.eat(&TokenKind::Question) {
                let span = expr.span.merge(self.prev_span());
                expr = Expr {
                    kind: ExprKind::Try(Box::new(expr)),
                    span,
                };
            } else if self.eat_ident_ci("as") {
                let target_type = self.parse_type_expr()?;
                let span = expr.span.merge(target_type.span());
                expr = Expr {
                    kind: ExprKind::Cast {
                        expr: Box::new(expr),
                        target_type,
                    },
                    span,
                };
            } else if self.active_extensions.contains("physics") && self.eat_ident_ci("squared") {
                let span = expr.span.merge(self.prev_span());
                expr = Expr {
                    kind: ExprKind::Binary {
                        op: BinaryOp::Pow,
                        left: Box::new(expr),
                        right: Box::new(Expr {
                            kind: ExprKind::Literal(Literal::Int(2)),
                            span,
                        }),
                    },
                    span,
                };
            } else if self.active_extensions.contains("physics") && self.eat_ident_ci("cubed") {
                let span = expr.span.merge(self.prev_span());
                expr = Expr {
                    kind: ExprKind::Binary {
                        op: BinaryOp::Pow,
                        left: Box::new(expr),
                        right: Box::new(Expr {
                            kind: ExprKind::Literal(Literal::Int(3)),
                            span,
                        }),
                    },
                    span,
                };
            } else {
                break;
            }
        }
        Some(expr)
    }

    fn parse_arg_list(&mut self) -> Option<Vec<Expr>> {
        self.with_cleared_stop_flags(|p| {
            let mut args = Vec::new();
            while !p.is_eof() && !matches!(p.peek(), TokenKind::RParen) {
                args.push(p.parse_expr()?);
                if !p.eat(&TokenKind::Comma) {
                    break;
                }
            }
            p.expect_token(TokenKind::RParen, "`)`")?;
            Some(args)
        })
    }

    fn parse_primary(&mut self) -> Option<Expr> {
        let tok = self.peek_non_newline_at(0).clone();
        let start = tok.span;

        // Check scoped custom grammar rules before regular primary parsing
        if let TokenKind::Ident(ref lead) = tok.kind {
            if let Some(rules) = self.custom_rules.get(lead).cloned()
                && let Some(expanded) = self.try_expand_custom_rules(&rules) {
                    return Some(expanded);
                }
            if self.active_extensions.contains("physics") && lead.eq_ignore_ascii_case("square") {
                let saved = self.pos;
                self.advance();
                if self.eat_ident_ci("root") && self.eat_ident_ci("of") {
                    let arg = self.parse_unary()?;
                    let span = start.merge(arg.span);
                    return Some(Expr {
                        kind: ExprKind::Call {
                            callee: Box::new(Expr {
                                kind: ExprKind::Path(vec!["math".into(), "sqrt".into()]),
                                span: start,
                            }),
                            args: vec![arg],
                        },
                        span,
                    });
                }
                self.pos = saved;
            }
        }

        match tok.kind {
            TokenKind::IntLit(v) => {
                self.advance();
                Some(Expr {
                    kind: ExprKind::Literal(Literal::Int(v)),
                    span: start,
                })
            }
            TokenKind::FloatLit(v) => {
                self.advance();
                Some(Expr {
                    kind: ExprKind::Literal(Literal::Float(v)),
                    span: start,
                })
            }
            TokenKind::StringLit(s) => {
                self.advance();
                Some(Expr {
                    kind: ExprKind::Literal(Literal::String(s)),
                    span: start,
                })
            }
            TokenKind::CharLit(c) => {
                self.advance();
                Some(Expr {
                    kind: ExprKind::Literal(Literal::Char(c)),
                    span: start,
                })
            }
            TokenKind::BoolLit(b) => {
                self.advance();
                Some(Expr {
                    kind: ExprKind::Literal(Literal::Bool(b)),
                    span: start,
                })
            }
            TokenKind::NothingLit => {
                self.advance();
                Some(Expr {
                    kind: ExprKind::Literal(Literal::Nothing),
                    span: start,
                })
            }
            TokenKind::KwIf => self.parse_if_expr(start),
            TokenKind::KwMatch => self.parse_match_expr(start),
            TokenKind::KwSpawn => self.parse_spawn_expr(start),
            TokenKind::KwFn => self.parse_lambda_fn(start),
            TokenKind::Pipe => self.parse_pipe_lambda(start),
            TokenKind::OrOr => {
                self.advance();
                let body = self.parse_expr()?;
                let span = start.merge(body.span);
                Some(Expr {
                    kind: ExprKind::Lambda {
                        params: Vec::new(),
                        return_type: None,
                        body: Box::new(body),
                    },
                    span,
                })
            }
            TokenKind::LParen => self.parse_paren_or_tuple(start),
            TokenKind::LBracket => self.parse_list_literal(start),
            TokenKind::LBrace => self.parse_map_or_block(start),
            TokenKind::KwSet if matches!(self.peek_next(), TokenKind::ColonColon) => {
                self.advance(); // Set
                self.advance(); // ::
                let mut segments = vec!["Set".to_string()];
                let (seg, mut end) = self.expect_path_segment("path segment")?;
                segments.push(seg);
                while self.eat(&TokenKind::ColonColon) {
                    let (s, sspan) = self.expect_path_segment("path segment")?;
                    segments.push(s);
                    end = sspan;
                }
                Some(Expr {
                    kind: ExprKind::Path(segments),
                    span: start.merge(end),
                })
            }
            TokenKind::Ident(name) => {
                self.advance();
                if self.eat(&TokenKind::ColonColon) {
                    let mut segments = vec![name];
                    let (seg, mut end) = self.expect_path_segment("path segment")?;
                    segments.push(seg);
                    while self.eat(&TokenKind::ColonColon) {
                        let (s, sspan) = self.expect_path_segment("path segment")?;
                        segments.push(s);
                        end = sspan;
                    }
                    let is_path_record_lit = matches!(self.peek(), TokenKind::LBrace)
                        && (!self.stop_at_lbrace
                            || (segments.last().is_some_and(|s| s.chars().next().is_some_and(|c| c.is_uppercase()))
                                && (matches!(self.peek_non_newline_at(1).kind, TokenKind::RBrace)
                                    || (matches!(self.peek_non_newline_at(1).kind, TokenKind::Ident(_))
                                        && matches!(self.peek_non_newline_at(2).kind, TokenKind::Colon)))));
                    if is_path_record_lit {
                        self.advance();
                        return self.parse_record_literal(segments.join("::"), start);
                    }
                    return Some(Expr {
                        kind: ExprKind::Path(segments),
                        span: start.merge(end),
                    });
                }
                if name == "async" && matches!(self.peek(), TokenKind::LBrace) {
                    let block_start = self.peek_span();
                    let block = self.parse_async_block(block_start)?;
                    let span = start.merge(block.span);
                    let lambda = Expr {
                        kind: ExprKind::Lambda {
                            params: Vec::new(),
                            return_type: None,
                            body: Box::new(block),
                        },
                        span,
                    };
                    return Some(Expr {
                        kind: ExprKind::Call {
                            callee: Box::new(Expr {
                                kind: ExprKind::Path(vec!["__syla_async_block".to_string()]),
                                span: start,
                            }),
                            args: vec![lambda],
                        },
                        span,
                    });
                }
                let is_record_lit = matches!(self.peek(), TokenKind::LBrace)
                    && (!self.stop_at_lbrace
                        || (name.chars().next().is_some_and(|c| c.is_uppercase())
                            && (matches!(self.peek_non_newline_at(1).kind, TokenKind::RBrace)
                                || (matches!(self.peek_non_newline_at(1).kind, TokenKind::Ident(_))
                                    && matches!(self.peek_non_newline_at(2).kind, TokenKind::Colon)))));
                if is_record_lit {
                    self.advance();
                    return self.parse_record_literal(name, start);
                }
                Some(Expr {
                    kind: ExprKind::Ident(name),
                    span: start,
                })
            }
            _ => {
                self.error(
                    "E0108",
                    "Unexpected token in expression",
                    format!("Unexpected `{}` while parsing an expression.", tok.lexeme),
                    start,
                    Some("Check expression syntax, parentheses, or operator placement."),
                );
                self.advance();
                None
            }
        }
    }

    fn try_expand_custom_rules(&mut self, rules: &[CustomRule]) -> Option<Expr> {
        for rule in rules {
            let saved = self.pos;
            let mut bindings: HashMap<String, Expr> = HashMap::new();
            let mut matched = true;
            for part in &rule.words {
                if let Some(pname) = part.strip_prefix('<').and_then(|s| s.strip_suffix('>')) {
                    if let Some(arg) = self.parse_unary() {
                        bindings.insert(pname.to_string(), arg);
                    } else {
                        matched = false;
                        break;
                    }
                } else if self.eat_ident_ci(part) {
                    continue;
                } else {
                    matched = false;
                    break;
                }
            }
            if matched {
                return Some(substitute_expr(&rule.target, &bindings));
            }
            self.pos = saved;
        }
        None
    }

    fn parse_if_expr(&mut self, start: Span) -> Option<Expr> {
        self.advance(); // if / If
        let cond = self.parse_expr()?;
        if !self.eat(&TokenKind::KwThen) {
            self.error(
                "E0104",
                "Expected `then` in conditional expression",
                "Expected `then` after condition in `if ... then ... else ...`.",
                self.peek_span(),
                Some("Example: `Yield if total > 100 then total else 0.`"),
            );
            return None;
        }
        let then_expr = self.parse_expr()?;
        if !self.eat(&TokenKind::KwElse) {
            self.error(
                "E0104",
                "Expected `else` in conditional expression",
                "Conditional expressions require an `else` branch so every path yields a value.",
                self.peek_span(),
                Some("Example: `if total > 100 then total else 0`"),
            );
            return None;
        }
        let else_expr = self.parse_expr()?;
        let span = start.merge(else_expr.span);
        Some(Expr {
            kind: ExprKind::IfExpr {
                cond: Box::new(cond),
                then_expr: Box::new(then_expr),
                else_expr: Box::new(else_expr),
            },
            span,
        })
    }

    fn parse_match_expr(&mut self, start: Span) -> Option<Expr> {
        self.advance(); // match / Match
        let prev_lb = self.stop_at_lbrace;
        self.stop_at_lbrace = true;
        let scrutinee = self.parse_expr()?;
        self.stop_at_lbrace = prev_lb;

        let use_braces = self.eat(&TokenKind::LBrace);
        if !use_braces {
            let _ = self.eat_ident_ci("with") || self.eat(&TokenKind::Colon);
        }
        let mut arms = Vec::new();
        while !self.is_eof() {
            if use_braces && matches!(self.peek(), TokenKind::RBrace) {
                break;
            }
            if !use_braces && matches!(self.peek(), TokenKind::KwEnd) {
                break;
            }
            let _ = self.eat(&TokenKind::KwCase);
            let astart = self.peek_span();
            let pattern = self.parse_pattern()?;
            let guard = if self.eat(&TokenKind::KwIf) || self.eat_ident_ci("when") {
                Some(self.parse_expr()?)
            } else {
                None
            };
            if !self.eat(&TokenKind::FatArrow) && !self.eat(&TokenKind::Colon) {
                self.error(
                    "E0104",
                    "Expected `=>` or `:` in match arm",
                    "Expected `=>` or `:` between pattern and arm expression.",
                    self.peek_span(),
                    None,
                );
                break;
            }
            let body = match self.peek() {
                TokenKind::KwYield | TokenKind::KwPrint => {
                    let ytok = self.advance();
                    let val = self.parse_expr()?;
                    let bspan = ytok.span.merge(val.span);
                    Expr {
                        kind: ExprKind::Block {
                            stmts: vec![Stmt {
                                kind: StmtKind::Yield(val),
                                span: bspan,
                                visibility: Visibility::Default,
                            }],
                            tail: None,
                        },
                        span: bspan,
                    }
                }
                TokenKind::KwReturn => {
                    let rtok = self.advance();
                    let val = self.parse_expr()?;
                    let bspan = rtok.span.merge(val.span);
                    Expr {
                        kind: ExprKind::Block {
                            stmts: vec![Stmt {
                                kind: StmtKind::Return(Some(val)),
                                span: bspan,
                                visibility: Visibility::Default,
                            }],
                            tail: None,
                        },
                        span: bspan,
                    }
                }
                _ => self.parse_expr()?,
            };
            let aend = body.span;
            arms.push(MatchArm {
                pattern,
                guard,
                body,
                span: astart.merge(aend),
            });
            let _ = self.eat(&TokenKind::Comma) || self.eat(&TokenKind::Semicolon) || self.eat(&TokenKind::Dot);
        }
        if use_braces {
            self.expect_token(TokenKind::RBrace, "`}`")?;
        } else {
            self.consume_end_keyword("match")?;
        }
        let end = self.prev_span();
        Some(Expr {
            kind: ExprKind::Match {
                scrutinee: Box::new(scrutinee),
                arms,
            },
            span: start.merge(end),
        })
    }

    fn parse_pattern(&mut self) -> Option<Pattern> {
        let start = self.peek_span();
        match self.peek().clone() {
            TokenKind::Ident(s) if s == "_" => {
                self.advance();
                Some(Pattern::Wildcard(start))
            }
            TokenKind::Minus => {
                self.advance();
                match self.peek().clone() {
                    TokenKind::IntLit(v) => {
                        let tok = self.advance();
                        Some(Pattern::Literal(Literal::Int(v.wrapping_neg()), start.merge(tok.span)))
                    }
                    TokenKind::FloatLit(v) => {
                        let tok = self.advance();
                        Some(Pattern::Literal(Literal::Float(-v), start.merge(tok.span)))
                    }
                    _ => {
                        self.error(
                            "E0104",
                            "Invalid match pattern",
                            "Expected integer or float literal after `-` in pattern.",
                            start,
                            None,
                        );
                        None
                    }
                }
            }
            TokenKind::IntLit(v) => {
                self.advance();
                Some(Pattern::Literal(Literal::Int(v), start))
            }
            TokenKind::FloatLit(v) => {
                self.advance();
                Some(Pattern::Literal(Literal::Float(v), start))
            }
            TokenKind::StringLit(s) => {
                self.advance();
                Some(Pattern::Literal(Literal::String(s), start))
            }
            TokenKind::CharLit(c) => {
                self.advance();
                Some(Pattern::Literal(Literal::Char(c), start))
            }
            TokenKind::BoolLit(b) => {
                self.advance();
                Some(Pattern::Literal(Literal::Bool(b), start))
            }
            TokenKind::NothingLit => {
                self.advance();
                Some(Pattern::Literal(Literal::Nothing, start))
            }
            TokenKind::LParen => {
                self.advance();
                if let Some(rp) = self.eat_token(&TokenKind::RParen) {
                    return Some(Pattern::Literal(Literal::Nothing, start.merge(rp.span)));
                }
                let mut elems = Vec::new();
                let mut trailing_comma = false;
                while !self.is_eof() && !matches!(self.peek(), TokenKind::RParen) {
                    elems.push(self.parse_pattern()?);
                    if self.eat(&TokenKind::Comma) {
                        trailing_comma = true;
                    } else {
                        trailing_comma = false;
                        break;
                    }
                }
                let rpar = self.expect_token(TokenKind::RParen, "`)`")?;
                if elems.len() == 1 && !trailing_comma {
                    Some(elems.into_iter().next().unwrap())
                } else {
                    Some(Pattern::Tuple(elems, start.merge(rpar.span)))
                }
            }
            TokenKind::Ident(name) => {
                self.advance();
                let mut path = vec![name.clone()];
                while self.eat(&TokenKind::ColonColon) {
                    let (seg, _) = self.expect_path_segment("variant name")?;
                    path.push(seg);
                }
                if self.eat(&TokenKind::LBrace) {
                    let mut fields = Vec::new();
                    while !self.is_eof() && !matches!(self.peek(), TokenKind::RBrace) {
                        let fspan = self.peek_span();
                        let fname = self.expect_ident("record pattern field name")?;
                        let fpat = if self.eat(&TokenKind::Colon) {
                            self.parse_pattern()?
                        } else {
                            Pattern::Ident(fname.clone(), fspan)
                        };
                        fields.push((fname, fpat));
                        if !self.eat(&TokenKind::Comma) {
                            break;
                        }
                    }
                    let rbr = self.expect_token(TokenKind::RBrace, "`}`")?;
                    Some(Pattern::Record {
                        name: path.join("::"),
                        fields,
                        span: start.merge(rbr.span),
                    })
                } else if self.eat(&TokenKind::LParen) {
                    let mut bindings = Vec::new();
                    while !self.is_eof() && !matches!(self.peek(), TokenKind::RParen) {
                        bindings.push(self.parse_pattern()?);
                        if !self.eat(&TokenKind::Comma) {
                            break;
                        }
                    }
                    let rpar = self.expect_token(TokenKind::RParen, "`)`")?;
                    Some(Pattern::Variant {
                        path,
                        bindings,
                        span: start.merge(rpar.span),
                    })
                } else if path.len() > 1 || name.chars().next().is_some_and(|c| c.is_uppercase()) {
                    Some(Pattern::Variant {
                        path,
                        bindings: Vec::new(),
                        span: start.merge(self.prev_span()),
                    })
                } else {
                    Some(Pattern::Ident(name, start))
                }
            }
            _ => {
                self.error(
                    "E0104",
                    "Invalid match pattern",
                    "Expected literal, wildcard `_`, variable, or choice variant pattern.",
                    start,
                    None,
                );
                None
            }
        }
    }

    fn parse_spawn_expr(&mut self, start: Span) -> Option<Expr> {
        self.advance(); // spawn
        self.expect_token(TokenKind::LBrace, "`{`")?;
        let stmts = self.with_cleared_stop_flags(|p| p.parse_brace_block_stmts())?;
        Some(Expr {
            kind: ExprKind::Spawn(stmts),
            span: start.merge(self.prev_span()),
        })
    }

    fn parse_lambda_fn(&mut self, start: Span) -> Option<Expr> {
        self.advance(); // fn
        let params = self.parse_param_list()?;
        let return_type = if self.eat(&TokenKind::Arrow) {
            Some(self.parse_type_expr()?)
        } else {
            None
        };
        if self.eat(&TokenKind::FatArrow) {
            let body = self.parse_expr()?;
            let span = start.merge(body.span);
            return Some(Expr {
                kind: ExprKind::Lambda {
                    params,
                    return_type,
                    body: Box::new(body),
                },
                span,
            });
        }
        let lbr = self.expect_token(TokenKind::LBrace, "`{` or `=>`")?;
        let block = self.with_cleared_stop_flags(|p| p.finish_brace_block_expr(lbr.span))?;
        let span = start.merge(block.span);
        Some(Expr {
            kind: ExprKind::Lambda {
                params,
                return_type,
                body: Box::new(block),
            },
            span,
        })
    }

    fn parse_pipe_lambda(&mut self, start: Span) -> Option<Expr> {
        self.advance(); // |
        let mut params = Vec::new();
        while !self.is_eof() && !matches!(self.peek(), TokenKind::Pipe) {
            let pstart = self.peek_span();
            let name = self.expect_ident("lambda parameter")?;
            let ty = if self.eat(&TokenKind::Colon) {
                Some(self.parse_type_expr()?)
            } else {
                None
            };
            params.push(Param {
                name,
                ownership: OwnershipMode::Default,
                ty,
                span: pstart,
            });
            if !self.eat(&TokenKind::Comma) {
                break;
            }
        }
        self.expect_token(TokenKind::Pipe, "`|`")?;
        let body = self.parse_expr()?;
        let span = start.merge(body.span);
        Some(Expr {
            kind: ExprKind::Lambda {
                params,
                return_type: None,
                body: Box::new(body),
            },
            span,
        })
    }

    fn parse_paren_or_tuple(&mut self, start: Span) -> Option<Expr> {
        self.advance(); // (
        if self.eat(&TokenKind::RParen) {
            return Some(Expr {
                kind: ExprKind::Literal(Literal::Nothing),
                span: start.merge(self.prev_span()),
            });
        }
        self.with_cleared_stop_flags(|p| {
            let first = p.parse_expr()?;
            if p.eat(&TokenKind::Comma) {
                let mut items = vec![first];
                while !p.is_eof() && !matches!(p.peek(), TokenKind::RParen) {
                    items.push(p.parse_expr()?);
                    if !p.eat(&TokenKind::Comma) {
                        break;
                    }
                }
                let rpar = p.expect_token(TokenKind::RParen, "`)`")?;
                return Some(Expr {
                    kind: ExprKind::Tuple(items),
                    span: start.merge(rpar.span),
                });
            }
            p.expect_token(TokenKind::RParen, "`)`")?;
            Some(first)
        })
    }

    fn parse_list_literal(&mut self, start: Span) -> Option<Expr> {
        self.advance(); // [
        self.with_cleared_stop_flags(|p| {
            let mut items = Vec::new();
            while !p.is_eof() && !matches!(p.peek(), TokenKind::RBracket) {
                items.push(p.parse_expr()?);
                if !p.eat(&TokenKind::Comma) {
                    break;
                }
            }
            let rbr = p.expect_token(TokenKind::RBracket, "`]`")?;
            Some(Expr {
                kind: ExprKind::List(items),
                span: start.merge(rbr.span),
            })
        })
    }

    fn parse_map_or_block(&mut self, start: Span) -> Option<Expr> {
        self.advance(); // {
        if let Some(rbr) = self.eat_token(&TokenKind::RBrace) {
            return Some(Expr {
                kind: ExprKind::Map(Vec::new()),
                span: start.merge(rbr.span),
            });
        }
        self.with_cleared_stop_flags(|p| {
            // Peek ahead: if `<expr> :` -> Map literal, else Block
            let saved = p.pos;
            let saved_diags = p.diagnostics.len();
            if let Some(first_key) = p.parse_expr()
                && p.eat(&TokenKind::Colon) {
                    let first_val = p.parse_expr()?;
                    let mut pairs = vec![(first_key, first_val)];
                    while p.eat(&TokenKind::Comma) {
                        if matches!(p.peek(), TokenKind::RBrace) {
                            break;
                        }
                        let k = p.parse_expr()?;
                        p.expect_token(TokenKind::Colon, "`:`")?;
                        let v = p.parse_expr()?;
                        pairs.push((k, v));
                    }
                    let rbr = p.expect_token(TokenKind::RBrace, "`}`")?;
                    return Some(Expr {
                        kind: ExprKind::Map(pairs),
                        span: start.merge(rbr.span),
                    });
                }
            p.pos = saved;
            p.diagnostics.truncate(saved_diags);
            p.finish_brace_block_expr(start)
        })
    }

    fn parse_async_block(&mut self, start: Span) -> Option<Expr> {
        self.advance(); // {
        if let Some(rbr) = self.eat_token(&TokenKind::RBrace) {
            return Some(Expr {
                kind: ExprKind::Block {
                    stmts: Vec::new(),
                    tail: None,
                },
                span: start.merge(rbr.span),
            });
        }
        self.with_cleared_stop_flags(|p| p.finish_brace_block_expr(start))
    }

    fn finish_brace_block_expr(&mut self, start: Span) -> Option<Expr> {
        let mut stmts = self.parse_brace_block_stmts()?;
        let mut idx = self.pos.saturating_sub(1); // at RBrace
        while idx > 0 {
            idx -= 1;
            if !matches!(self.tokens[idx].kind, TokenKind::Newline) {
                break;
            }
        }
        let ended_with_terminator = self
            .tokens
            .get(idx)
            .is_some_and(|t| matches!(t.kind, TokenKind::Dot | TokenKind::Semicolon));
        let tail = if !ended_with_terminator
            && matches!(stmts.last().map(|s| &s.kind), Some(StmtKind::Expr(_)))
        {
            match stmts.pop() {
                Some(Stmt { kind: StmtKind::Expr(e), .. }) => Some(Box::new(e)),
                _ => None,
            }
        } else {
            None
        };
        Some(Expr {
            kind: ExprKind::Block { stmts, tail },
            span: start.merge(self.prev_span()),
        })
    }

    fn parse_record_literal(&mut self, name: String, start: Span) -> Option<Expr> {
        self.with_cleared_stop_flags(|p| {
            let mut fields = Vec::new();
            while !p.is_eof() && !matches!(p.peek(), TokenKind::RBrace) {
                let fname = p.expect_ident("record field name")?;
                p.expect_token(TokenKind::Colon, "`:`")?;
                let val = p.parse_expr()?;
                fields.push((fname, val));
                if !p.eat(&TokenKind::Comma) {
                    break;
                }
            }
            let rbr = p.expect_token(TokenKind::RBrace, "`}`")?;
            Some(Expr {
                kind: ExprKind::RecordLit { name, fields },
                span: start.merge(rbr.span),
            })
        })
    }

    fn eat_token(&mut self, kind: &TokenKind) -> Option<Token> {
        if self.peek() == kind {
            Some(self.advance())
        } else {
            None
        }
    }

    fn expect_member_name(&mut self, role: &str) -> Option<(String, Span)> {
        let tok = self.peek_non_newline_at(0).clone();
        match &tok.kind {
            TokenKind::Ident(s) => {
                self.advance();
                Some((s.clone(), tok.span))
            }
            TokenKind::IntLit(i) if *i >= 0 => {
                self.advance();
                Some((i.to_string(), tok.span))
            }
            _ if is_lowercase_keyword_token(&tok) => {
                self.advance();
                Some((tok.lexeme, tok.span))
            }
            _ => {
                self.error(
                    "E0104",
                    "Expected identifier",
                    format!("Expected {}, found `{}`.", role, tok.lexeme),
                    tok.span,
                    None,
                );
                None
            }
        }
    }

    fn expect_path_segment(&mut self, role: &str) -> Option<(String, Span)> {
        let tok = self.peek_non_newline_at(0).clone();
        match &tok.kind {
            TokenKind::Ident(s) => {
                self.advance();
                Some((s.clone(), tok.span))
            }
            TokenKind::KwSet => {
                self.advance();
                Some((tok.lexeme, tok.span))
            }
            _ if is_lowercase_keyword_token(&tok) => {
                self.advance();
                Some((tok.lexeme, tok.span))
            }
            _ => {
                self.error(
                    "E0104",
                    "Expected identifier",
                    format!("Expected {}, found `{}`.", role, tok.lexeme),
                    tok.span,
                    None,
                );
                None
            }
        }
    }

    fn expect_ident(&mut self, role: &str) -> Option<String> {
        let tok = self.peek_non_newline_at(0).clone();
        match tok.kind {
            TokenKind::Ident(s) => {
                self.advance();
                Some(s)
            }
            _ => {
                self.error(
                    "E0104",
                    "Expected identifier",
                    format!("Expected {}, found `{}`.", role, tok.lexeme),
                    tok.span,
                    None,
                );
                None
            }
        }
    }

    fn expect_token(&mut self, expected: TokenKind, label: &str) -> Option<Token> {
        if self.peek() == &expected {
            Some(self.advance())
        } else {
            let tok = self.peek_non_newline_at(0).clone();
            self.error(
                "E0104",
                "Unexpected token",
                format!("Expected {}, found `{}`.", label, tok.lexeme),
                tok.span,
                None,
            );
            None
        }
    }
}

fn is_lowercase_keyword_token(tok: &Token) -> bool {
    let is_kw = matches!(
        tok.kind,
        TokenKind::KwLet
            | TokenKind::KwSet
            | TokenKind::KwCalculate
            | TokenKind::KwYield
            | TokenKind::KwPrint
            | TokenKind::KwIf
            | TokenKind::KwThen
            | TokenKind::KwElse
            | TokenKind::KwWhile
            | TokenKind::KwFor
            | TokenKind::KwRepeat
            | TokenKind::KwDo
            | TokenKind::KwEnd
            | TokenKind::KwReturn
            | TokenKind::KwBreak
            | TokenKind::KwContinue
            | TokenKind::KwDefine
            | TokenKind::KwFn
            | TokenKind::KwStruct
            | TokenKind::KwEnum
            | TokenKind::KwImpl
            | TokenKind::KwMatch
            | TokenKind::KwCase
            | TokenKind::KwUse
            | TokenKind::KwImport
            | TokenKind::KwModule
            | TokenKind::KwRequire
            | TokenKind::KwExtend
            | TokenKind::KwExtern
            | TokenKind::KwEdition
            | TokenKind::KwTest
            | TokenKind::KwAssert
            | TokenKind::KwMut
            | TokenKind::KwConst
            | TokenKind::KwSpawn
            | TokenKind::KwAwait
            | TokenKind::KwAnd
            | TokenKind::KwOr
            | TokenKind::KwNot
    );
    is_kw
        && !tok.lexeme.is_empty()
        && tok
            .lexeme
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b == b'_')
}

fn is_english_type_word(word: &str) -> bool {
    matches!(
        word.to_ascii_lowercase().as_str(),
        "integer" | "int" | "float" | "number" | "boolean" | "bool" | "string" | "text" | "character" | "char" | "bytes" | "byte" | "list" | "map" | "set" | "option" | "result" | "nothing" | "unit"
    )
}

fn normalize_type_name(word: &str) -> String {
    match word.to_ascii_lowercase().as_str() {
        "integer" | "int" | "i64" => "Integer".to_string(),
        "float" | "f64" | "number" => "Float".to_string(),
        "boolean" | "bool" => "Boolean".to_string(),
        "string" | "text" => "String".to_string(),
        "character" | "char" => "Character".to_string(),
        "bytes" | "byte" => "Bytes".to_string(),
        "nothing" | "unit" => "Unit".to_string(),
        "list" => "List".to_string(),
        "map" => "Map".to_string(),
        "set" => "Set".to_string(),
        "option" => "Option".to_string(),
        "result" => "Result".to_string(),
        _ => word.to_string(),
    }
}

fn is_infix_english_word(word: &str) -> bool {
    matches!(
        word.to_ascii_lowercase().as_str(),
        "plus" | "minus" | "times" | "multiplied" | "divided" | "modulo" | "equals" | "is" | "to" | "as"
    )
}

fn is_postfix_extension_word(word: &str, active: &HashSet<String>) -> bool {
    (active.contains("physics") && matches!(word.to_ascii_lowercase().as_str(), "squared" | "cubed"))
        || (active.contains("finance") && word.eq_ignore_ascii_case("percent"))
}

fn is_reserved_starter(word: &str) -> bool {
    matches!(
        word.to_ascii_lowercase().as_str(),
        "let" | "set" | "calculate" | "compute" | "yield" | "print" | "if" | "while" | "for" | "repeat" | "return" | "define" | "fn" | "struct" | "enum" | "impl" | "match" | "use" | "import" | "require" | "extend" | "extern" | "edition" | "test" | "assert"
    )
}

fn parse_grammar_pattern(pattern: &str) -> Result<(Vec<String>, Vec<String>), String> {
    let words: Vec<String> = pattern.split_whitespace().map(|s| s.to_string()).collect();
    if words.is_empty() {
        return Err("Grammar pattern cannot be empty.".into());
    }
    if words[0].starts_with('<') {
        return Err("Grammar pattern must begin with a deterministic keyword, not a placeholder.".into());
    }
    let mut params = Vec::new();
    for w in &words {
        if let Some(p) = w.strip_prefix('<').and_then(|s| s.strip_suffix('>')) {
            if p.is_empty() {
                return Err("Empty placeholder `<>` in grammar pattern.".into());
            }
            params.push(p.to_string());
        }
    }
    Ok((words, params))
}

fn substitute_expr(expr: &Expr, bindings: &HashMap<String, Expr>) -> Expr {
    let kind = match &expr.kind {
        ExprKind::Ident(name) => {
            if let Some(bound) = bindings.get(name) {
                return bound.clone();
            }
            ExprKind::Ident(name.clone())
        }
        ExprKind::Binary { op, left, right } => ExprKind::Binary {
            op: *op,
            left: Box::new(substitute_expr(left, bindings)),
            right: Box::new(substitute_expr(right, bindings)),
        },
        ExprKind::Unary { op, expr: inner } => ExprKind::Unary {
            op: *op,
            expr: Box::new(substitute_expr(inner, bindings)),
        },
        ExprKind::Call { callee, args } => ExprKind::Call {
            callee: Box::new(substitute_expr(callee, bindings)),
            args: args.iter().map(|a| substitute_expr(a, bindings)).collect(),
        },
        ExprKind::IfExpr { cond, then_expr, else_expr } => ExprKind::IfExpr {
            cond: Box::new(substitute_expr(cond, bindings)),
            then_expr: Box::new(substitute_expr(then_expr, bindings)),
            else_expr: Box::new(substitute_expr(else_expr, bindings)),
        },
        other => other.clone(),
    };
    Expr {
        kind,
        span: expr.span,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use syla_diagnostics::SourceMap;
    use syla_lexer::tokenize;

    #[test]
    fn parses_all_four_syntax_styles_equivalently() {
        let english = "Let price be 500.\nLet quantity be 4.\nCalculate total as price multiplied by quantity.\nYield total.";
        let conventional = "price = 500.\nquantity = 4.\ntotal = price * quantity.\nYield total.";
        let hybrid = "Let price be 500.\nquantity = 4.\ntotal = price * quantity.\nYield total.";

        for src in [english, conventional, hybrid] {
            let mut sm = SourceMap::new();
            let fid = sm.add_file("t.syla", src);
            let (toks, lex_diags) = tokenize(fid, src);
            assert!(lex_diags.is_empty(), "lex diags: {:?}", lex_diags);
            let parsed = parse(&toks);
            assert!(parsed.diagnostics.is_empty(), "parse diags: {:?}", parsed.diagnostics);
            assert_eq!(parsed.program.statements.len(), 4);
        }
    }

    #[test]
    fn rejects_ambiguous_english_sentence() {
        let src = "Make the application better.\n";
        let mut sm = SourceMap::new();
        let fid = sm.add_file("bad.syla", src);
        let (toks, _) = tokenize(fid, src);
        let parsed = parse(&toks);
        assert!(!parsed.diagnostics.is_empty());
        assert_eq!(parsed.diagnostics[0].code, "E0105");
    }

    #[test]
    fn parses_chained_dot_access_and_negative_floats_and_nested_hybrid() {
        let src = "\
Let temp be -12.5.
Let delta be -5 plus -3.5.
Yield user.profile.name.
user.profile.name = \"Ada\".
Set user.profile.age to 30.
Yield get_user().profile.tags[0].upper().
Yield tuple.0.1.
Let s: Set<Integer> = Set::new().
Yield \"ha\".repeat(3).
Yield text::repeat(\"x\", 2).
Match parsed:
    case Ok(obj) => Yield obj[\"score\"]
    case Err(e) => Yield e
End.
Let res be if (a < b and b < c) then (10 plus -2.5) else (20 * 2).
Repeat (2 times 3) times:
    Yield 1.
End.
";
        let mut sm = SourceMap::new();
        let fid = sm.add_file("hard.syla", src);
        let (toks, lex_diags) = tokenize(fid, src);
        assert!(lex_diags.is_empty(), "lex diags: {:?}", lex_diags);
        let parsed = parse(&toks);
        assert!(parsed.diagnostics.is_empty(), "parse diags: {:?}", parsed.diagnostics);
    }

    #[test]
    fn rejects_ambiguous_expressions_and_english_phrases_deterministically() {
        for (src, code) in [
            ("Add 5 and 3.", "E0105"),
            ("Let x be the sum of 1 and 2.", "E0105"),
            ("Yield the total.", "E0105"),
            ("Let ok be a < b < c.", "E0107"),
            ("Assert a is less than b is less than c.", "E0107"),
            ("Let r be 1..5..10.", "E0107"),
        ] {
            let mut sm = SourceMap::new();
            let fid = sm.add_file("ambig.syla", src);
            let (toks, _) = tokenize(fid, src);
            let parsed = parse(&toks);
            assert!(
                parsed.diagnostics.iter().any(|d| d.code == code),
                "Expected {} for {:?}, got {:?}",
                code,
                src,
                parsed.diagnostics
            );
        }
    }

    #[test]
    fn parses_async_fns_and_blocks_without_breaking_paths() {
        let src = r#"
pub async fn step(x: Integer) -> Integer {
    let f = async {
        await async::yield_now().
        x + 1
    }.
    await f
}
Define async function english_step(x: Integer) returning Integer:
    Return x + 2.
End.
"#;
        let mut sm = SourceMap::new();
        let fid = sm.add_file("async_parse.syla", src);
        let (toks, lex_diags) = tokenize(fid, src);
        assert!(lex_diags.is_empty(), "lex diags: {:?}", lex_diags);
        let parsed = parse(&toks);
        assert!(parsed.diagnostics.is_empty(), "parse diags: {:?}", parsed.diagnostics);
        assert_eq!(parsed.program.statements.len(), 2);
        match &parsed.program.statements[0] {
            Stmt {
                visibility: Visibility::Public,
                kind: StmtKind::FnDecl(f),
                ..
            } => {
                assert!(f.is_async);
                assert_eq!(f.name, "step");
            }
            other => panic!("unexpected first stmt: {:?}", other),
        }
        match &parsed.program.statements[1].kind {
            StmtKind::FnDecl(f) => {
                assert!(f.is_async);
                assert_eq!(f.name, "english_step");
            }
            other => panic!("unexpected second stmt: {:?}", other),
        }
    }
}
