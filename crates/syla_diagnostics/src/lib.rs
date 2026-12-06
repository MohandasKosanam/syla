//! Structured, human-readable and machine-readable diagnostics for the SYLA compiler.

use std::collections::HashSet;
use std::fmt;
use std::sync::{Mutex, OnceLock};

/// Identifier for a source file stored in a [`SourceMap`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct FileId(pub u32);

/// Byte-offset span within a single source file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Span {
    pub file_id: FileId,
    pub start: usize,
    pub end: usize,
}

/// Names of pre-migration `SYLE_*` variables this process has already warned about.
///
/// Warnings are emitted once per variable so a build loop does not repeat the
/// same line for every compilation unit.
fn legacy_env_warned() -> &'static Mutex<HashSet<&'static str>> {
    static WARNED: OnceLock<Mutex<HashSet<&'static str>>> = OnceLock::new();
    WARNED.get_or_init(|| Mutex::new(HashSet::new()))
}

/// Reads a SYLA environment variable, falling back to its pre-migration `SYLE_*`
/// name (SYLA-IDENTITY-001 §8).
///
/// Precedence: the canonical `SYLA_*` variable always wins, even when it is set
/// to an empty string, so a project can deliberately clear a value. The legacy
/// name is honoured only when the canonical one is absent, and that fallback
/// prints a one-time deprecation warning naming both variables, because reading
/// configuration under a name that belongs to the old identity is exactly the
/// silent inheritance this migration removes.
///
/// The legacy names are scheduled for removal in the next minor release; this
/// function is the single place that would change.
pub fn env_with_legacy(canonical: &'static str, legacy: &'static str) -> Option<String> {
    if let Some(v) = std::env::var_os(canonical) {
        return Some(v.to_string_lossy().into_owned());
    }
    let legacy_value = std::env::var_os(legacy)?;
    if let Ok(mut warned) = legacy_env_warned().lock()
        && warned.insert(legacy)
    {
        eprintln!(
            "warning: `{}` is deprecated; set `{}` instead. The legacy name is read only \
             when `{}` is unset and will be removed.",
            legacy, canonical, canonical
        );
    }
    Some(legacy_value.to_string_lossy().into_owned())
}

/// True when live C compilation is mandatory for tests (`SYLA_REQUIRE_CC=1`).
///
/// Accepts the pre-migration `SYLE_REQUIRE_CC` through [`env_with_legacy`], so an
/// existing CI configuration keeps its guarantee until it is updated.
pub fn require_cc_strict() -> bool {
    env_with_legacy("SYLA_REQUIRE_CC", "SYLE_REQUIRE_CC").as_deref() == Some("1")
}

impl Span {
    /// Creates a new span from byte offsets.
    pub const fn new(file_id: FileId, start: usize, end: usize) -> Self {
        Self { file_id, start, end }
    }

    /// Creates a synthetic dummy span when no source location applies.
    pub const fn dummy() -> Self {
        Self {
            file_id: FileId(0),
            start: 0,
            end: 0,
        }
    }

    /// Merges two spans from the same file into a span covering both.
    pub fn merge(self, other: Self) -> Self {
        if self.file_id != other.file_id {
            return self;
        }
        Self {
            file_id: self.file_id,
            start: self.start.min(other.start),
            end: self.end.max(other.end),
        }
    }
}

/// 1-based line and column location in a source file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LineCol {
    pub line: usize,
    pub column: usize,
}

/// A single registered source file with precomputed line offsets.
#[derive(Debug, Clone)]
pub struct SourceFile {
    pub id: FileId,
    pub name: String,
    pub source: String,
    line_starts: Vec<usize>,
}

impl SourceFile {
    pub fn new(id: FileId, name: impl Into<String>, source: impl Into<String>) -> Self {
        let source = source.into();
        let mut line_starts = vec![0];
        for (idx, b) in source.bytes().enumerate() {
            if b == b'\n' {
                line_starts.push(idx + 1);
            }
        }
        Self {
            id,
            name: name.into(),
            source,
            line_starts,
        }
    }

    /// Maps a byte offset to 1-based line and column coordinates.
    pub fn line_col(&self, offset: usize) -> LineCol {
        let clamped = offset.min(self.source.len());
        let line_idx = match self.line_starts.binary_search(&clamped) {
            Ok(i) => i,
            Err(i) => i.saturating_sub(1),
        };
        let line_start = self.line_starts[line_idx];
        let col = self.source[line_start..clamped].chars().count() + 1;
        LineCol {
            line: line_idx + 1,
            column: col,
        }
    }

    /// Returns the text of a 1-based line (without trailing `\r\n` or `\n`).
    pub fn line_text(&self, line_num: usize) -> Option<&str> {
        if line_num == 0 || line_num > self.line_starts.len() {
            return None;
        }
        let start = self.line_starts[line_num - 1];
        let end = if line_num < self.line_starts.len() {
            self.line_starts[line_num]
        } else {
            self.source.len()
        };
        let slice = &self.source[start..end];
        Some(slice.trim_end_matches(['\r', '\n']))
    }
}

/// Collection of source files used across compilation phases.
#[derive(Debug, Default, Clone)]
pub struct SourceMap {
    files: Vec<SourceFile>,
}

impl SourceMap {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn add_file(&mut self, name: impl Into<String>, source: impl Into<String>) -> FileId {
        let id = FileId(self.files.len() as u32);
        self.files.push(SourceFile::new(id, name, source));
        id
    }

    pub fn get(&self, id: FileId) -> Option<&SourceFile> {
        self.files.get(id.0 as usize)
    }
}

/// Severity level of a compiler diagnostic.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Severity {
    Error,
    Warning,
    Note,
}

impl Severity {
    pub fn as_str(&self) -> &'static str {
        match self {
            Severity::Error => "error",
            Severity::Warning => "warning",
            Severity::Note => "note",
        }
    }
}

impl fmt::Display for Severity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// A secondary labeled source range attached to a diagnostic.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Label {
    pub span: Span,
    pub message: String,
}

/// A structured compiler diagnostic containing human and tool metadata.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Diagnostic {
    pub code: String,
    pub severity: Severity,
    pub title: String,
    pub message: String,
    pub span: Span,
    pub labels: Vec<Label>,
    pub help: Option<String>,
    pub notes: Vec<String>,
}

impl Diagnostic {
    pub fn error(
        code: impl Into<String>,
        title: impl Into<String>,
        message: impl Into<String>,
        span: Span,
    ) -> Self {
        Self {
            code: code.into(),
            severity: Severity::Error,
            title: title.into(),
            message: message.into(),
            span,
            labels: Vec::new(),
            help: None,
            notes: Vec::new(),
        }
    }

    pub fn warning(
        code: impl Into<String>,
        title: impl Into<String>,
        message: impl Into<String>,
        span: Span,
    ) -> Self {
        Self {
            code: code.into(),
            severity: Severity::Warning,
            title: title.into(),
            message: message.into(),
            span,
            labels: Vec::new(),
            help: None,
            notes: Vec::new(),
        }
    }

    pub fn with_help(mut self, help: impl Into<String>) -> Self {
        self.help = Some(help.into());
        self
    }

    pub fn with_note(mut self, note: impl Into<String>) -> Self {
        self.notes.push(note.into());
        self
    }

    pub fn with_label(mut self, span: Span, message: impl Into<String>) -> Self {
        self.labels.push(Label {
            span,
            message: message.into(),
        });
        self
    }

    /// Renders a clear, multi-line human-readable diagnostic with source context.
    pub fn render_human(&self, source_map: &SourceMap) -> String {
        let mut out = String::new();
        out.push_str(&format!(
            "{}[{}]: {}\n",
            self.severity, self.code, self.title
        ));
        if !self.message.is_empty() && self.message != self.title {
            out.push_str(&format!("  {}\n", self.message));
        }

        if let Some(file) = source_map.get(self.span.file_id) {
            let start_lc = file.line_col(self.span.start);
            let end_lc = file.line_col(self.span.end.max(self.span.start));
            let line_num_width = start_lc.line.to_string().len().max(2);

            out.push_str(&format!(
                "{:>width$}--> {}:{}:{}\n",
                "",
                file.name,
                start_lc.line,
                start_lc.column,
                width = line_num_width
            ));

            if let Some(line_text) = file.line_text(start_lc.line) {
                out.push_str(&format!("{:>width$} |\n", "", width = line_num_width));
                out.push_str(&format!(
                    "{:>width$} | {}\n",
                    start_lc.line,
                    line_text,
                    width = line_num_width
                ));

                let caret_start = start_lc.column.saturating_sub(1);
                let caret_len = if start_lc.line == end_lc.line {
                    end_lc.column.saturating_sub(start_lc.column).max(1)
                } else {
                    line_text.chars().count().saturating_sub(caret_start).max(1)
                };
                let spaces = " ".repeat(caret_start);
                let carets = "^".repeat(caret_len);
                out.push_str(&format!(
                    "{:>width$} | {}{} {}\n",
                    "",
                    spaces,
                    carets,
                    self.message,
                    width = line_num_width
                ));
            }
        }

        for label in &self.labels {
            if let Some(file) = source_map.get(label.span.file_id) {
                let lc = file.line_col(label.span.start);
                out.push_str(&format!(
                    "  note ({}:{}:{}): {}\n",
                    file.name, lc.line, lc.column, label.message
                ));
            }
        }

        if let Some(help) = &self.help {
            out.push_str(&format!("  = help: {}\n", help));
        }
        for note in &self.notes {
            out.push_str(&format!("  = note: {}\n", note));
        }
        out
    }

    /// Serializes this diagnostic as a deterministic JSON object string.
    pub fn render_json(&self, source_map: &SourceMap) -> String {
        let (file_name, line, col, end_line, end_col) =
            if let Some(file) = source_map.get(self.span.file_id) {
                let s = file.line_col(self.span.start);
                let e = file.line_col(self.span.end.max(self.span.start));
                (file.name.as_str(), s.line, s.column, e.line, e.column)
            } else {
                ("<unknown>", 0, 0, 0, 0)
            };

        let help_json = match &self.help {
            Some(h) => format!("\"{}\"", escape_json(h)),
            None => "null".to_string(),
        };

        let labels_json: Vec<String> = self
            .labels
            .iter()
            .map(|l| {
                let (lname, ll, lc) = if let Some(f) = source_map.get(l.span.file_id) {
                    let p = f.line_col(l.span.start);
                    (f.name.as_str(), p.line, p.column)
                } else {
                    ("<unknown>", 0, 0)
                };
                format!(
                    "{{\"file\":\"{}\",\"line\":{},\"column\":{},\"message\":\"{}\"}}",
                    escape_json(lname),
                    ll,
                    lc,
                    escape_json(&l.message)
                )
            })
            .collect();

        format!(
            "{{\"code\":\"{}\",\"severity\":\"{}\",\"title\":\"{}\",\"message\":\"{}\",\"location\":{{\"file\":\"{}\",\"line\":{},\"column\":{},\"end_line\":{},\"end_column\":{},\"start_byte\":{},\"end_byte\":{}}},\"help\":{},\"labels\":[{}]}}",
            escape_json(&self.code),
            self.severity.as_str(),
            escape_json(&self.title),
            escape_json(&self.message),
            escape_json(file_name),
            line,
            col,
            end_line,
            end_col,
            self.span.start,
            self.span.end,
            help_json,
            labels_json.join(",")
        )
    }
}

/// Accumulates diagnostics emitted across compiler stages.
#[derive(Debug, Default, Clone)]
pub struct DiagnosticBag {
    items: Vec<Diagnostic>,
}

impl DiagnosticBag {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn push(&mut self, diag: Diagnostic) {
        self.items.push(diag);
    }

    pub fn extend(&mut self, other: impl IntoIterator<Item = Diagnostic>) {
        self.items.extend(other);
    }

    pub fn has_errors(&self) -> bool {
        self.items.iter().any(|d| d.severity == Severity::Error)
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    pub fn items(&self) -> &[Diagnostic] {
        &self.items
    }

    pub fn render_all_human(&self, source_map: &SourceMap) -> String {
        self.items
            .iter()
            .map(|d| d.render_human(source_map))
            .collect::<Vec<_>>()
            .join("\n")
    }

    pub fn render_all_json(&self, source_map: &SourceMap) -> String {
        let entries: Vec<String> = self
            .items
            .iter()
            .map(|d| d.render_json(source_map))
            .collect();
        format!("[{}]", entries.join(","))
    }
}

/// Returns `true` if a relative module path attempts parent-directory escape (`..`),
/// prefix/root components, or embedded NUL bytes.
pub fn rel_path_has_escape(rel: &std::path::Path) -> bool {
    if rel.to_string_lossy().contains('\0') {
        return true;
    }
    rel.components().any(|c| {
        matches!(
            c,
            std::path::Component::ParentDir
                | std::path::Component::Prefix(_)
                | std::path::Component::RootDir
        )
    })
}

/// Canonicalizes `candidate` and verifies that it resides inside at least one
/// canonicalized directory root in `allowed_roots`. Fails closed (`false`) if
/// `candidate` does not exist or cannot be canonicalized.
pub fn module_path_is_confined(
    candidate: &std::path::Path,
    allowed_roots: &[&std::path::Path],
) -> bool {
    if candidate.to_string_lossy().contains('\0') {
        return false;
    }
    let Ok(canon) = std::fs::canonicalize(candidate) else {
        return false;
    };
    allowed_roots
        .iter()
        .any(|root| std::fs::canonicalize(root).is_ok_and(|cr| canon.starts_with(&cr)))
}

/// Canonical SYLA source file extension (`syla`).
pub const CANONICAL_SOURCE_EXT: &str = "syla";

/// Legacy SYLA source extension retained only for explicit migration warnings (`syl`).
pub const LEGACY_SOURCE_EXT: &str = "syl";

pub fn is_canonical_source_path(path: &std::path::Path) -> bool {
    path.extension()
        .and_then(|s| s.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case(CANONICAL_SOURCE_EXT))
}

pub fn is_legacy_source_path(path: &std::path::Path) -> bool {
    path.extension()
        .and_then(|s| s.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case(LEGACY_SOURCE_EXT))
}

pub fn is_supported_source_path(path: &std::path::Path) -> bool {
    is_canonical_source_path(path) || is_legacy_source_path(path)
}

pub fn trim_source_extension(name: &str) -> &str {
    name.strip_suffix(".syla")
        .or_else(|| name.strip_suffix(".syl"))
        .unwrap_or(name)
}

pub fn build_module_rel_path(path: &[String]) -> std::path::PathBuf {
    if path.len() == 1 && (path[0].ends_with(".syla") || path[0].ends_with(".syl")) {
        std::path::PathBuf::from(&path[0])
    } else {
        let mut p = std::path::PathBuf::new();
        for seg in path {
            p.push(seg);
        }
        p.set_extension(CANONICAL_SOURCE_EXT);
        p
    }
}

/// Resolves a module path inside `dir`, preferring `.syla`, rejecting
/// simultaneous `.syla` + `.syl` ambiguity, and flagging legacy `.syl` files.
pub fn resolve_module_in_dir(
    dir: &std::path::Path,
    logical_segs: &[String],
) -> Result<Option<(std::path::PathBuf, bool)>, String> {
    if logical_segs.len() == 1
        && (logical_segs[0].ends_with(".syla") || logical_segs[0].ends_with(".syl"))
    {
        let cand = dir.join(&logical_segs[0]);
        if cand.is_file() {
            let legacy = is_legacy_source_path(&cand);
            return Ok(Some((cand, legacy)));
        }
        return Ok(None);
    }
    let mut base = dir.to_path_buf();
    for seg in logical_segs {
        base.push(seg);
    }
    let canon = base.with_extension(CANONICAL_SOURCE_EXT);
    let legacy = base.with_extension(LEGACY_SOURCE_EXT);
    match (canon.is_file(), legacy.is_file()) {
        (true, true) => Err(format!(
            "Ambiguous module files for `{}`: both `{}` and legacy `{}` exist; remove or migrate `{}`.",
            logical_segs.join("::"),
            canon.display(),
            legacy.display(),
            legacy.display()
        )),
        (true, false) => Ok(Some((canon, false))),
        (false, true) => Ok(Some((legacy, true))),
        (false, false) => Ok(None),
    }
}

pub fn escape_json(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c.is_control() => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_undefined_variable_diagnostic() {
        let mut sm = SourceMap::new();
        let fid = sm.add_file("example.syla", "total = price * quantity.\n");
        let start = "total = price * ".len();
        let end = start + "quantity".len();
        let diag = Diagnostic::error(
            "E0201",
            "Undefined variable",
            "The variable `quantity` has no accessible declaration.",
            Span::new(fid, start, end),
        )
        .with_help("Declare `quantity` before referencing it in this expression.");

        let rendered = diag.render_human(&sm);
        assert!(rendered.contains("Undefined variable"));
        assert!(rendered.contains("total = price * quantity."));
        assert!(rendered.contains("^^^^^^^^"));
        assert!(rendered.contains("Declare `quantity`"));

        let json = diag.render_json(&sm);
        assert!(json.contains("\"code\":\"E0201\""));
        assert!(json.contains("\"line\":1"));
        assert!(json.contains("\"column\":17"));
    }
}
