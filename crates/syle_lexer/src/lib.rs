//! Deterministic lexical analyzer for Syle (.syla) source code.

use syle_diagnostics::{Diagnostic, FileId, Span};

/// Every token category recognized by Syle's deterministic lexer.
#[derive(Debug, Clone, PartialEq)]
pub enum TokenKind {
    // Literals
    IntLit(i64),
    FloatLit(f64),
    StringLit(String),
    CharLit(char),
    BoolLit(bool),
    NothingLit,

    // Identifiers (including contextual English words)
    Ident(String),

    // Core Keywords (supporting lowercase & TitleCase where appropriate)
    KwLet,
    KwSet,
    KwCalculate,
    KwYield,
    KwPrint,
    KwIf,
    KwThen,
    KwElse,
    KwWhile,
    KwFor,
    KwRepeat,
    KwDo,
    KwEnd,
    KwReturn,
    KwBreak,
    KwContinue,
    KwDefine,
    KwFn,
    KwStruct,
    KwEnum,
    KwImpl,
    KwMatch,
    KwCase,
    KwUse,
    KwImport,
    KwModule,
    KwRequire,
    KwExtend,
    KwExtern,
    KwEdition,
    KwTest,
    KwAssert,
    KwMut,
    KwConst,
    KwSpawn,
    KwAwait,
    KwAnd,
    KwOr,
    KwNot,

    // Operators
    Plus,
    Minus,
    Star,
    Slash,
    Percent,
    Power,      // ** or ^
    Eq,         // =
    PlusEq,     // +=
    MinusEq,    // -=
    StarEq,     // *=
    SlashEq,    // /=
    PercentEq,  // %=
    EqEq,       // ==
    NotEq,      // !=
    Lt,         // <
    LtEq,       // <=
    Gt,         // >
    GtEq,       // >=
    AndAnd,     // &&
    OrOr,       // ||
    Bang,       // !
    Amp,        // &
    Pipe,       // |
    PipeGt,     // |>
    Question,   // ?
    Arrow,      // ->
    FatArrow,   // =>
    ColonColon, // ::
    DotDotEq,   // ..=
    DotDot,     // ..

    // Punctuation
    Dot,
    Comma,
    Colon,
    Semicolon,
    LParen,
    RParen,
    LBracket,
    RBracket,
    LBrace,
    RBrace,

    // Structure
    Newline,
    Eof,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Token {
    pub kind: TokenKind,
    pub lexeme: String,
    pub span: Span,
}

/// A source comment captured verbatim by the lexer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Comment {
    /// Exact source text, including the leading `#`, `//`, `///` or `/* ... */`.
    pub text: String,
    pub span: Span,
    /// True when only whitespace precedes the comment on its line.
    pub own_line: bool,
    /// End offset of the last token before this comment.
    pub prev_code_end: Option<usize>,
}

/// Tokenizes Syle source code into a deterministic stream of tokens.
pub fn tokenize(file_id: FileId, source: &str) -> (Vec<Token>, Vec<Diagnostic>) {
    let (tokens, diagnostics, _) = tokenize_with_comments(file_id, source);
    (tokens, diagnostics)
}

/// Tokenizes source, additionally returning every comment in source order.
pub fn tokenize_with_comments(
    file_id: FileId,
    source: &str,
) -> (Vec<Token>, Vec<Diagnostic>, Vec<Comment>) {
    let mut lexer = Lexer {
        file_id,
        src: source,
        bytes: source.as_bytes(),
        pos: 0,
        tokens: Vec::new(),
        diagnostics: Vec::new(),
        comments: Vec::new(),
    };
    lexer.run();
    (lexer.tokens, lexer.diagnostics, lexer.comments)
}

struct Lexer<'a> {
    file_id: FileId,
    src: &'a str,
    bytes: &'a [u8],
    pos: usize,
    tokens: Vec<Token>,
    diagnostics: Vec<Diagnostic>,
    comments: Vec<Comment>,
}

impl<'a> Lexer<'a> {
    fn is_eof(&self) -> bool {
        self.pos >= self.bytes.len()
    }

    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    fn peek_at(&self, offset: usize) -> Option<u8> {
        self.bytes.get(self.pos + offset).copied()
    }

    fn advance(&mut self) -> Option<u8> {
        let b = self.peek()?;
        self.pos += 1;
        Some(b)
    }

    fn span(&self, start: usize, end: usize) -> Span {
        Span::new(self.file_id, start, end)
    }

    fn push_token(&mut self, kind: TokenKind, start: usize, end: usize) {
        let lexeme = self.src[start..end].to_string();
        self.tokens.push(Token {
            kind,
            lexeme,
            span: self.span(start, end),
        });
    }

    fn run(&mut self) {
        while !self.is_eof() {
            let b = self.bytes[self.pos];
            match b {
                b' ' | b'\t' | b'\r' => {
                    self.pos += 1;
                }
                b'\n' => {
                    let start = self.pos;
                    self.pos += 1;
                    self.push_token(TokenKind::Newline, start, self.pos);
                }
                b'#' => self.lex_line_comment(),
                b'/' if self.peek_at(1) == Some(b'/') => self.lex_line_comment(),
                b'/' if self.peek_at(1) == Some(b'*') => self.lex_block_comment(),
                b'"' => self.lex_string(),
                b'\'' => self.lex_char(),
                b'0'..=b'9' => self.lex_number(),
                c if is_ident_start(c) => self.lex_ident_or_keyword(),
                _ => self.lex_operator_or_punct(),
            }
        }
        self.push_token(TokenKind::Eof, self.pos, self.pos);
    }

    /// Records a comment starting at the current position.
    fn push_comment(&mut self, start: usize) {
        let text = self.src[start..self.pos].to_string();
        let own_line = self.src[..start]
            .rsplit_once('\n')
            .map(|(_, tail)| tail.trim().is_empty())
            .unwrap_or_else(|| self.src[..start].trim().is_empty());
        self.comments.push(Comment {
            text,
            span: self.span(start, self.pos),
            own_line,
            prev_code_end: self.tokens.last().map(|t| t.span.end),
        });
    }

    fn lex_line_comment(&mut self) {
        let start = self.pos;
        while let Some(b) = self.peek() {
            if b == b'\n' {
                break;
            }
            self.pos += 1;
        }
        self.push_comment(start);
    }

    fn lex_block_comment(&mut self) {
        let start = self.pos;
        self.pos += 2;
        let mut depth = 1usize;
        while !self.is_eof() && depth > 0 {
            if self.peek() == Some(b'/') && self.peek_at(1) == Some(b'*') {
                depth += 1;
                self.pos += 2;
            } else if self.peek() == Some(b'*') && self.peek_at(1) == Some(b'/') {
                depth -= 1;
                self.pos += 2;
            } else {
                self.pos += 1;
            }
        }
        if depth > 0 {
            self.diagnostics.push(
                Diagnostic::error(
                    "E0001",
                    "Unterminated block comment",
                    "Block comment started here was not closed with `*/`.",
                    self.span(start, self.pos),
                )
                .with_help("Add a matching `*/` to close the block comment."),
            );
        }
        if depth == 0 {
            self.push_comment(start);
        }
    }

    fn lex_string(&mut self) {
        let start = self.pos;
        self.pos += 1; // opening quote
        let mut value = String::new();
        while !self.is_eof() {
            let ch = self.src[self.pos..].chars().next().unwrap();
            if ch == '"' {
                self.pos += 1;
                self.tokens.push(Token {
                    kind: TokenKind::StringLit(value),
                    lexeme: self.src[start..self.pos].to_string(),
                    span: self.span(start, self.pos),
                });
                return;
            }
            if ch == '\\' {
                self.pos += 1;
                match self.peek() {
                    Some(b'"') => {
                        value.push('"');
                        self.pos += 1;
                    }
                    Some(b'\\') => {
                        value.push('\\');
                        self.pos += 1;
                    }
                    Some(b'n') => {
                        value.push('\n');
                        self.pos += 1;
                    }
                    Some(b'r') => {
                        value.push('\r');
                        self.pos += 1;
                    }
                    Some(b't') => {
                        value.push('\t');
                        self.pos += 1;
                    }
                    Some(b'0') => {
                        value.push('\0');
                        self.pos += 1;
                    }
                    Some(other) => {
                        let err_start = self.pos - 1;
                        self.pos += 1;
                        self.diagnostics.push(
                            Diagnostic::error(
                                "E0002",
                                "Invalid escape sequence",
                                format!("Unknown escape sequence `\\{}` in string literal.", other as char),
                                self.span(err_start, self.pos),
                            )
                            .with_help("Supported escapes are `\\\"`, `\\\\`, `\\n`, `\\r`, `\\t`, and `\\0`."),
                        );
                    }
                    None => break,
                }
            } else {
                value.push(ch);
                self.pos += ch.len_utf8();
            }
        }
        self.diagnostics.push(
            Diagnostic::error(
                "E0003",
                "Unterminated string literal",
                "String literal is missing a closing `\"`.",
                self.span(start, self.pos),
            )
            .with_help("Add a closing double quote `\"`."),
        );
    }

    fn lex_char(&mut self) {
        let start = self.pos;
        self.pos += 1; // opening '
        let ch = match self.src[self.pos..].chars().next() {
            Some('\\') => {
                self.pos += 1;
                match self.peek() {
                    Some(b'\'') => {
                        self.pos += 1;
                        '\''
                    }
                    Some(b'\\') => {
                        self.pos += 1;
                        '\\'
                    }
                    Some(b'n') => {
                        self.pos += 1;
                        '\n'
                    }
                    Some(b'r') => {
                        self.pos += 1;
                        '\r'
                    }
                    Some(b't') => {
                        self.pos += 1;
                        '\t'
                    }
                    Some(b'0') => {
                        self.pos += 1;
                        '\0'
                    }
                    _ => {
                        self.diagnostics.push(Diagnostic::error(
                            "E0004",
                            "Invalid character escape",
                            "Invalid escape sequence in character literal.",
                            self.span(start, self.pos),
                        ));
                        '\0'
                    }
                }
            }
            Some(c) if c != '\'' && c != '\n' => {
                self.pos += c.len_utf8();
                c
            }
            _ => {
                self.diagnostics.push(Diagnostic::error(
                    "E0005",
                    "Empty or invalid character literal",
                    "Expected a single character inside single quotes.",
                    self.span(start, self.pos),
                ));
                return;
            }
        };

        if self.peek() == Some(b'\'') {
            self.pos += 1;
            self.tokens.push(Token {
                kind: TokenKind::CharLit(ch),
                lexeme: self.src[start..self.pos].to_string(),
                span: self.span(start, self.pos),
            });
        } else {
            self.diagnostics.push(
                Diagnostic::error(
                    "E0006",
                    "Unterminated character literal",
                    "Character literal must close with `'`. Use double quotes `\"...\"` for strings.",
                    self.span(start, self.pos),
                )
                .with_help("Close the character literal with `'` or switch to `\"...\"` for text."),
            );
        }
    }

    fn lex_number(&mut self) {
        let start = self.pos;
        if self.peek() == Some(b'0') {
            match self.peek_at(1) {
                Some(b'x' | b'X') => {
                    self.pos += 2;
                    let hex_start = self.pos;
                    while let Some(b) = self.peek() {
                        if b.is_ascii_hexdigit() || b == b'_' {
                            self.pos += 1;
                        } else {
                            break;
                        }
                    }
                    let digits: String = self.src[hex_start..self.pos]
                        .chars()
                        .filter(|&c| c != '_')
                        .collect();
                    if digits.is_empty() {
                        self.diagnostics.push(Diagnostic::error(
                            "E0007",
                            "Invalid hexadecimal literal",
                            "Expected hexadecimal digits after `0x`.",
                            self.span(start, self.pos),
                        ));
                        return;
                    }
                    match i64::from_str_radix(&digits, 16) {
                        Ok(val) => self.push_token(TokenKind::IntLit(val), start, self.pos),
                        Err(_) => self.diagnostics.push(Diagnostic::error(
                            "E0008",
                            "Integer literal overflow",
                            "Hexadecimal literal exceeds 64-bit signed integer range.",
                            self.span(start, self.pos),
                        )),
                    }
                    return;
                }
                Some(b'b' | b'B') => {
                    self.pos += 2;
                    let bin_start = self.pos;
                    while let Some(b) = self.peek() {
                        if b == b'0' || b == b'1' || b == b'_' {
                            self.pos += 1;
                        } else {
                            break;
                        }
                    }
                    let digits: String = self.src[bin_start..self.pos]
                        .chars()
                        .filter(|&c| c != '_')
                        .collect();
                    if digits.is_empty() {
                        self.diagnostics.push(Diagnostic::error(
                            "E0007",
                            "Invalid binary literal",
                            "Expected binary digits after `0b`.",
                            self.span(start, self.pos),
                        ));
                        return;
                    }
                    match i64::from_str_radix(&digits, 2) {
                        Ok(val) => self.push_token(TokenKind::IntLit(val), start, self.pos),
                        Err(_) => self.diagnostics.push(Diagnostic::error(
                            "E0008",
                            "Integer literal overflow",
                            "Binary literal exceeds 64-bit signed integer range.",
                            self.span(start, self.pos),
                        )),
                    }
                    return;
                }
                _ => {}
            }
        }

        while let Some(b) = self.peek() {
            if b.is_ascii_digit() || b == b'_' {
                self.pos += 1;
            } else {
                break;
            }
        }

        let after_adjacent_dot = self
            .tokens
            .last()
            .is_some_and(|t| matches!(t.kind, TokenKind::Dot) && t.span.end == start);

        let mut is_float = false;
        // CRITICAL: Only consume `.` as decimal point if immediately followed by a digit
        // and not immediately following an adjacent member-access `.` (e.g. `pair.0.1.`).
        // That way `price = 99.50.` lexes `99.50` followed by statement terminator `.`.
        if !after_adjacent_dot
            && self.peek() == Some(b'.')
            && self.peek_at(1).is_some_and(|c| c.is_ascii_digit())
        {
            is_float = true;
            self.pos += 1;
            while let Some(b) = self.peek() {
                if b.is_ascii_digit() || b == b'_' {
                    self.pos += 1;
                } else {
                    break;
                }
            }
        }

        if matches!(self.peek(), Some(b'e' | b'E')) {
            is_float = true;
            self.pos += 1;
            if matches!(self.peek(), Some(b'+' | b'-')) {
                self.pos += 1;
            }
            let exp_start = self.pos;
            while let Some(b) = self.peek() {
                if b.is_ascii_digit() || b == b'_' {
                    self.pos += 1;
                } else {
                    break;
                }
            }
            if self.pos == exp_start {
                self.diagnostics.push(Diagnostic::error(
                    "E0009",
                    "Invalid float exponent",
                    "Expected exponent digits after `e`.",
                    self.span(start, self.pos),
                ));
                return;
            }
        }

        if is_float && self.peek() == Some(b'.') && self.peek_at(1).is_some_and(|c| c.is_ascii_digit()) {
            while let Some(b) = self.peek() {
                if b.is_ascii_digit() || b == b'.' || b == b'_' {
                    if b == b'.' && !self.peek_at(1).is_some_and(|c| c.is_ascii_digit()) {
                        break;
                    }
                    self.pos += 1;
                } else {
                    break;
                }
            }
            self.diagnostics.push(Diagnostic::error(
                "E0010",
                "Invalid floating-point literal",
                format!(
                    "Malformed numeric literal `{}` with multiple decimal points.",
                    &self.src[start..self.pos]
                ),
                self.span(start, self.pos),
            ));
            return;
        }

        let cleaned: String = self.src[start..self.pos]
            .chars()
            .filter(|&c| c != '_')
            .collect();
        if is_float {
            match cleaned.parse::<f64>() {
                Ok(val) if val.is_finite() => {
                    self.push_token(TokenKind::FloatLit(val), start, self.pos);
                }
                _ => self.diagnostics.push(Diagnostic::error(
                    "E0010",
                    "Invalid floating-point literal",
                    format!("Could not parse `{}` as a finite 64-bit float.", cleaned),
                    self.span(start, self.pos),
                )),
            }
        } else {
            match cleaned.parse::<i64>() {
                Ok(val) => self.push_token(TokenKind::IntLit(val), start, self.pos),
                Err(_) => self.diagnostics.push(Diagnostic::error(
                    "E0008",
                    "Integer literal overflow",
                    format!("Integer `{}` exceeds 64-bit signed integer range.", cleaned),
                    self.span(start, self.pos),
                )),
            }
        }
    }

    fn lex_ident_or_keyword(&mut self) {
        let start = self.pos;
        while let Some(b) = self.peek() {
            if is_ident_continue(b) {
                self.pos += 1;
            } else {
                break;
            }
        }
        let text = &self.src[start..self.pos];
        let kind = match text {
            "let" | "Let" => TokenKind::KwLet,
            "set" | "Set" => TokenKind::KwSet,
            "calculate" | "Calculate" | "compute" | "Compute" => TokenKind::KwCalculate,
            "yield" | "Yield" => TokenKind::KwYield,
            "print" | "Print" | "say" | "Say" => TokenKind::KwPrint,
            "if" | "If" => TokenKind::KwIf,
            "then" | "Then" => TokenKind::KwThen,
            "else" | "Else" => TokenKind::KwElse,
            "while" | "While" => TokenKind::KwWhile,
            "for" | "For" => TokenKind::KwFor,
            "repeat" | "Repeat" => TokenKind::KwRepeat,
            "do" | "Do" => TokenKind::KwDo,
            "return" | "Return" => TokenKind::KwReturn,
            "break" | "Break" => TokenKind::KwBreak,
            "continue" | "Continue" => TokenKind::KwContinue,
            "define" | "Define" => TokenKind::KwDefine,
            "fn" => TokenKind::KwFn,
            "struct" => TokenKind::KwStruct,
            "enum" => TokenKind::KwEnum,
            "impl" => TokenKind::KwImpl,
            "match" | "Match" => TokenKind::KwMatch,
            "case" | "Case" => TokenKind::KwCase,
            "use" | "Use" => TokenKind::KwUse,
            "import" | "Import" => TokenKind::KwImport,
            "module" | "Module" => TokenKind::KwModule,
            "require" | "Require" => TokenKind::KwRequire,
            "extend" | "Extend" => TokenKind::KwExtend,
            "extern" | "Extern" => TokenKind::KwExtern,
            "edition" | "Edition" => TokenKind::KwEdition,
            "test" | "Test" => TokenKind::KwTest,
            "assert" | "Assert" => TokenKind::KwAssert,
            "mut" => TokenKind::KwMut,
            "const" => TokenKind::KwConst,
            "spawn" | "Spawn" => TokenKind::KwSpawn,
            "await" | "Await" => TokenKind::KwAwait,
            "and" | "And" => TokenKind::KwAnd,
            "or" | "Or" => TokenKind::KwOr,
            "not" | "Not" => TokenKind::KwNot,
            "true" | "True" => TokenKind::BoolLit(true),
            "false" | "False" => TokenKind::BoolLit(false),
            "nothing" | "Nothing" => TokenKind::NothingLit,
            "end" | "End" => {
                // Allow `end` as an identifier when immediately used as `end = ...`
                if self.next_non_space_byte() == Some(b'=') {
                    TokenKind::Ident(text.to_string())
                } else {
                    TokenKind::KwEnd
                }
            }
            _ => TokenKind::Ident(text.to_string()),
        };
        self.push_token(kind, start, self.pos);
    }

    fn next_non_space_byte(&self) -> Option<u8> {
        let mut p = self.pos;
        while let Some(&b) = self.bytes.get(p) {
            if b == b' ' || b == b'\t' {
                p += 1;
            } else {
                return Some(b);
            }
        }
        None
    }

    fn lex_operator_or_punct(&mut self) {
        let start = self.pos;
        let b = self.advance().unwrap();
        let next = self.peek();
        let kind = match (b, next) {
            (b'*', Some(b'*')) => {
                self.pos += 1;
                TokenKind::Power
            }
            (b'^', _) => TokenKind::Power,
            (b'+', Some(b'=')) => {
                self.pos += 1;
                TokenKind::PlusEq
            }
            (b'-', Some(b'=')) => {
                self.pos += 1;
                TokenKind::MinusEq
            }
            (b'-', Some(b'>')) => {
                self.pos += 1;
                TokenKind::Arrow
            }
            (b'*', Some(b'=')) => {
                self.pos += 1;
                TokenKind::StarEq
            }
            (b'/', Some(b'=')) => {
                self.pos += 1;
                TokenKind::SlashEq
            }
            (b'%', Some(b'=')) => {
                self.pos += 1;
                TokenKind::PercentEq
            }
            (b'=', Some(b'=')) => {
                self.pos += 1;
                TokenKind::EqEq
            }
            (b'=', Some(b'>')) => {
                self.pos += 1;
                TokenKind::FatArrow
            }
            (b'!', Some(b'=')) => {
                self.pos += 1;
                TokenKind::NotEq
            }
            (b'<', Some(b'=')) => {
                self.pos += 1;
                TokenKind::LtEq
            }
            (b'>', Some(b'=')) => {
                self.pos += 1;
                TokenKind::GtEq
            }
            (b'&', Some(b'&')) => {
                self.pos += 1;
                TokenKind::AndAnd
            }
            (b'|', Some(b'|')) => {
                self.pos += 1;
                TokenKind::OrOr
            }
            (b'|', Some(b'>')) => {
                self.pos += 1;
                TokenKind::PipeGt
            }
            (b':', Some(b':')) => {
                self.pos += 1;
                TokenKind::ColonColon
            }
            (b'.', Some(b'.')) => {
                self.pos += 1;
                if self.peek() == Some(b'=') {
                    self.pos += 1;
                    TokenKind::DotDotEq
                } else {
                    TokenKind::DotDot
                }
            }
            (b'+', _) => TokenKind::Plus,
            (b'-', _) => TokenKind::Minus,
            (b'*', _) => TokenKind::Star,
            (b'/', _) => TokenKind::Slash,
            (b'%', _) => TokenKind::Percent,
            (b'=', _) => TokenKind::Eq,
            (b'<', _) => TokenKind::Lt,
            (b'>', _) => TokenKind::Gt,
            (b'!', _) => TokenKind::Bang,
            (b'&', _) => TokenKind::Amp,
            (b'|', _) => TokenKind::Pipe,
            (b'?', _) => TokenKind::Question,
            (b'.', _) => TokenKind::Dot,
            (b',', _) => TokenKind::Comma,
            (b':', _) => TokenKind::Colon,
            (b';', _) => TokenKind::Semicolon,
            (b'(', _) => TokenKind::LParen,
            (b')', _) => TokenKind::RParen,
            (b'[', _) => TokenKind::LBracket,
            (b']', _) => TokenKind::RBracket,
            (b'{', _) => TokenKind::LBrace,
            (b'}', _) => TokenKind::RBrace,
            _ => {
                // Handle UTF-8 multi-byte unknown character gracefully
                let ch = self.src[start..].chars().next().unwrap();
                self.pos = start + ch.len_utf8();
                self.diagnostics.push(
                    Diagnostic::error(
                        "E0011",
                        "Unexpected character",
                        format!("Unexpected character `{}` in source input.", ch),
                        self.span(start, self.pos),
                    )
                    .with_help("Remove or replace this character with valid Syle syntax."),
                );
                return;
            }
        };
        self.push_token(kind, start, self.pos);
    }
}

fn is_ident_start(b: u8) -> bool {
    b.is_ascii_alphabetic() || b == b'_'
}

fn is_ident_continue(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

#[cfg(test)]
mod tests {
    use super::*;
    use syle_diagnostics::SourceMap;

    #[test]
    fn lexes_float_followed_by_statement_dot() {
        let mut sm = SourceMap::new();
        let fid = sm.add_file("test.syla", "price = 99.50.\n");
        let (toks, diags) = tokenize(fid, "price = 99.50.\n");
        assert!(diags.is_empty());
        assert_eq!(toks[0].kind, TokenKind::Ident("price".into()));
        assert_eq!(toks[1].kind, TokenKind::Eq);
        assert_eq!(toks[2].kind, TokenKind::FloatLit(99.50));
        assert_eq!(toks[3].kind, TokenKind::Dot);
    }

    #[test]
    fn keeps_a_and_result_as_identifiers() {
        let mut sm = SourceMap::new();
        let fid = sm.add_file("test.syla", "a = 10. result = a + 5.");
        let (toks, diags) = tokenize(fid, "a = 10. result = a + 5.");
        assert!(diags.is_empty());
        assert_eq!(toks[0].kind, TokenKind::Ident("a".into()));
        assert_eq!(toks[4].kind, TokenKind::Ident("result".into()));
    }

    #[test]
    fn lexes_chained_member_dots_and_negative_float_english_phrase() {
        let src = "Let temp be -12.5.\nYield user.profile.name.\nYield tuple.0.1.\n";
        let mut sm = SourceMap::new();
        let fid = sm.add_file("chained.syla", src);
        let (toks, diags) = tokenize(fid, src);
        assert!(diags.is_empty(), "{:?}", diags);
        // Let temp be - 12.5 .
        assert_eq!(toks[0].kind, TokenKind::KwLet);
        assert_eq!(toks[3].kind, TokenKind::Minus);
        assert_eq!(toks[4].kind, TokenKind::FloatLit(12.5));
        assert_eq!(toks[5].kind, TokenKind::Dot);
        // Yield user . profile . name .
        assert_eq!(toks[8].kind, TokenKind::Ident("user".into()));
        assert_eq!(toks[9].kind, TokenKind::Dot);
        assert_eq!(toks[10].kind, TokenKind::Ident("profile".into()));
        assert_eq!(toks[11].kind, TokenKind::Dot);
        assert_eq!(toks[12].kind, TokenKind::Ident("name".into()));
        assert_eq!(toks[13].kind, TokenKind::Dot);
        // Yield tuple . 0 . 1 .
        assert_eq!(toks[16].kind, TokenKind::Ident("tuple".into()));
        assert_eq!(toks[17].kind, TokenKind::Dot);
        assert_eq!(toks[18].kind, TokenKind::IntLit(0));
        assert_eq!(toks[19].kind, TokenKind::Dot);
        assert_eq!(toks[20].kind, TokenKind::IntLit(1));
        assert_eq!(toks[21].kind, TokenKind::Dot);
    }

    #[test]
    fn rejects_malformed_multi_dot_float() {
        let mut sm = SourceMap::new();
        let fid = sm.add_file("bad_float.syla", "x = 12.5.0.");
        let (_toks, diags) = tokenize(fid, "x = 12.5.0.");
        assert_eq!(diags.len(), 1);
        assert_eq!(diags[0].code, "E0010");
    }
}
