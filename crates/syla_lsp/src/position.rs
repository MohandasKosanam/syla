//! 0-based LSP Position/Range utilities, UTF-16 offset mapping, URI helpers, and incremental edit application.

use std::path::{Path, PathBuf};

use crate::json::JsonValue;

/// 0-based LSP line/character position (UTF-16 code units on the line).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct LspPosition {
    pub line: u32,
    pub character: u32,
}

impl LspPosition {
    pub fn to_json(self) -> JsonValue {
        JsonValue::object([
            ("line", JsonValue::Int(self.line as i64)),
            ("character", JsonValue::Int(self.character as i64)),
        ])
    }

    pub fn from_json(val: &JsonValue) -> Option<Self> {
        let line = val.get("line")?.as_u64()? as u32;
        let character = val.get("character")?.as_u64()? as u32;
        Some(Self { line, character })
    }
}

/// 0-based half-open `[start, end)` range in an LSP document.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LspRange {
    pub start: LspPosition,
    pub end: LspPosition,
}

impl LspRange {
    pub fn to_json(self) -> JsonValue {
        JsonValue::object([
            ("start", self.start.to_json()),
            ("end", self.end.to_json()),
        ])
    }

    pub fn from_json(val: &JsonValue) -> Option<Self> {
        let start = LspPosition::from_json(val.get("start")?)?;
        let end = LspPosition::from_json(val.get("end")?)?;
        Some(Self { start, end })
    }
}

/// Precomputed line byte offsets for fast O(log N) byte <-> LSP position conversion.
#[derive(Debug, Clone)]
pub struct LineIndex {
    line_starts: Vec<usize>,
    len: usize,
}

/// Clamps a byte offset to a valid UTF-8 character boundary within `text`.
pub fn clamp_char_boundary(text: &str, offset: usize) -> usize {
    let mut idx = offset.min(text.len());
    while idx > 0 && !text.is_char_boundary(idx) {
        idx -= 1;
    }
    idx
}

/// Safely slices `text` between two byte offsets, clamping to UTF-8 boundaries and ordering.
pub fn safe_slice(text: &str, start: usize, end: usize) -> &str {
    let s = clamp_char_boundary(text, start.min(end));
    let e = clamp_char_boundary(text, start.max(end));
    &text[s..e]
}

impl LineIndex {
    pub fn new(text: &str) -> Self {
        let mut line_starts = vec![0usize];
        for (idx, b) in text.bytes().enumerate() {
            if b == b'\n' {
                line_starts.push(idx + 1);
            }
        }
        Self {
            line_starts,
            len: text.len(),
        }
    }

    pub fn offset_to_position(&self, text: &str, offset: usize) -> LspPosition {
        let clamped = clamp_char_boundary(text, offset.min(self.len));
        let line_idx = match self.line_starts.binary_search(&clamped) {
            Ok(i) => i,
            Err(i) => i.saturating_sub(1),
        };
        let line_start = clamp_char_boundary(text, self.line_starts[line_idx]).min(clamped);
        let slice = &text[line_start..clamped];
        let character: u32 = slice.chars().map(|c| c.len_utf16() as u32).sum();
        LspPosition {
            line: line_idx as u32,
            character,
        }
    }

    pub fn position_to_offset(&self, text: &str, pos: LspPosition) -> usize {
        let line_idx = pos.line as usize;
        if line_idx >= self.line_starts.len() {
            return text.len();
        }
        let line_start = clamp_char_boundary(text, self.line_starts[line_idx]);
        let raw_end = if line_idx + 1 < self.line_starts.len() {
            self.line_starts[line_idx + 1]
        } else {
            text.len()
        };
        let line_end = clamp_char_boundary(text, raw_end).max(line_start);
        let line_slice = text[line_start..line_end].trim_end_matches(['\r', '\n']);
        let mut utf16_col = 0u32;
        for (byte_idx, ch) in line_slice.char_indices() {
            if utf16_col >= pos.character {
                return line_start + byte_idx;
            }
            utf16_col += ch.len_utf16() as u32;
        }
        line_start + line_slice.len()
    }

    pub fn span_to_range(&self, text: &str, start: usize, end: usize) -> LspRange {
        let s = start.min(end);
        let e = start.max(end);
        LspRange {
            start: self.offset_to_position(text, s),
            end: self.offset_to_position(text, e),
        }
    }
}

/// Applies an LSP `textDocument/didChange` array of `TextDocumentContentChangeEvent` objects.
pub fn apply_content_changes(current: &str, changes: &[JsonValue]) -> String {
    let mut text = current.to_string();
    for change in changes {
        let Some(new_text) = change.get("text").and_then(JsonValue::as_str) else {
            continue;
        };
        if let Some(range_val) = change.get("range")
            && let Some(range) = LspRange::from_json(range_val) {
                let index = LineIndex::new(&text);
                let start = clamp_char_boundary(&text, index.position_to_offset(&text, range.start));
                let end = clamp_char_boundary(&text, index.position_to_offset(&text, range.end));
                let (s, e) = (start.min(end), start.max(end));
                text.replace_range(s..e, new_text);
                continue;
            }
        text = new_text.to_string();
    }
    text
}

/// Converts a `file://` URI into a local filesystem `PathBuf` (handling Windows drive letters and percent-decoding).
pub fn uri_to_path(uri: &str) -> Option<PathBuf> {
    let rest = uri.strip_prefix("file://")?;
    let path_part = if let Some(after_localhost) = rest.strip_prefix("localhost/") {
        format!("/{}", after_localhost)
    } else if rest.starts_with('/') {
        rest.to_string()
    } else {
        // Authority like `file://server/share` (UNC on Windows)
        return Some(PathBuf::from(format!("//{}", percent_decode(rest))));
    };

    let decoded = percent_decode(&path_part);
    let bytes = decoded.as_bytes();
    // Strip leading `/` before Windows drive letters like `/C:/Users/...`
    let normalized = if bytes.len() >= 3
        && bytes[0] == b'/'
        && bytes[1].is_ascii_alphabetic()
        && bytes[2] == b':'
    {
        &decoded[1..]
    } else {
        decoded.as_str()
    };

    Some(PathBuf::from(normalized))
}

/// Converts a filesystem path into a normalized `file://` URI.
pub fn path_to_uri(path: &Path) -> String {
    let canon = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let raw = canon.to_string_lossy();
    let stripped = raw.strip_prefix(r"\\?\").unwrap_or(&raw);
    let forward = stripped.replace('\\', "/");

    let mut out = String::from("file://");
    if forward.starts_with('/') {
        percent_encode_path(&forward, &mut out);
    } else {
        out.push('/');
        percent_encode_path(&forward, &mut out);
    }
    out
}

/// Returns a canonicalized path key for comparing open document paths vs filesystem module paths.
pub fn normalize_path_key(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len()
            && let (Some(hi), Some(lo)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2])) {
                out.push((hi << 4) | lo);
                i += 3;
                continue;
            }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn percent_encode_path(path: &str, out: &mut String) {
    for b in path.bytes() {
        match b {
            b'A'..=b'Z'
            | b'a'..=b'z'
            | b'0'..=b'9'
            | b'-'
            | b'_'
            | b'.'
            | b'~'
            | b'/'
            | b':' => out.push(b as char),
            other => {
                use std::fmt::Write as _;
                let _ = write!(out, "%{:02X}", other);
            }
        }
    }
}
