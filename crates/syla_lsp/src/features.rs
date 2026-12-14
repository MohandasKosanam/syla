//! Additional v0.3 Language Server features for SYLA:
//! - `textDocument/completion`
//! - `textDocument/codeAction`
//! - `textDocument/rename`

use std::collections::{HashMap, HashSet};

use syla_ast::{Expr, ExprKind, Literal, Pattern, Stmt, StmtKind, Visibility};
use syla_diagnostics::Diagnostic;
use syla_lexer::{Token, TokenKind, tokenize};
use syla_parser::parse;
use syla_types::{Capability, Type};

use crate::analysis::{
    DeclKind, DocumentAnalysis, OpenDocument, compute_definition, find_token_at_offset,
    type_expr_to_type,
};
use crate::json::JsonValue;
use crate::position::{LineIndex, LspPosition, LspRange, clamp_char_boundary, path_to_uri, safe_slice};

const CAPABILITY_INFO: &[(&str, &str)] = &[
    ("Console", "Standard output via `Yield` (default allowed)"),
    ("FileRead", "Filesystem reads (`fs::read_file`, `fs::exists`)"),
    ("FileWrite", "Filesystem writes/deletes (`fs::write_file`, `fs::remove_file`)"),
    ("Network", "Network requests (`net::http_get`)"),
    ("SystemEnv", "Environment variables and CLI arguments (`sys::env`, `sys::args`)"),
    ("Process", "Spawning external OS processes (`sys::exec`)"),
    ("PythonHost", "Host Python JSON bridge (`py::eval_json`, `py::call`; distinct from `Process`)"),
    ("Time", "Wall-clock time and sleep (`time::now_millis`, `time::sleep_ms`)"),
    ("Concurrency", "Concurrent tasks and channels (`spawn`, `Channel::new`)"),
    ("Ffi", "Foreign Function Interface (`extern \"C\" fn ...`)"),
];

const STDLIB_NAMESPACES: &[(&str, &str)] = &[
    ("math::", "Deterministic math functions (`abs`, `abs_int`, `sqrt`, `pow`, `min`, `max`, `sin`, `cos`, `floor`, `ceil`, `round`)"),
    ("text::", "String utilities (`split`, `split_once`, `join`, `trim`, `upper`, `lower`, `pad_left`, `pad_right`, `repeat`, `lines`, `index_of`, `chars`, `substring`)"),
    ("path::", "Pure string path utilities (`join`, `basename`, `dirname`, `extension`, `normalize`)"),
    ("collections::", "Collection utilities (`set_new`, `union`, `intersection`, `sum`, `sort`, `reverse`)"),
    ("fs::", "Capability-gated filesystem (`read_file`, `write_file`, `exists`, `remove_file`)"),
    ("json::", "JSON encoding & parsing (`stringify`, `parse`)"),
    ("time::", "Capability-gated time (`now_millis`, `sleep_ms`)"),
    ("sys::", "System & environment (`platform`, `env`, `args`, `exec`)"),
    ("net::", "Capability-gated HTTP (`http_get`)"),
    ("py::", "Capability-gated Python JSON bridge (`eval_json`, `call`)"),
    ("reactive::", "Reactive dataflow signals (`cell`, `get`, `set`, `derive`, `computed`, `dispose`)"),
];

fn stdlib_namespace_items(ns: &str) -> Vec<(&'static str, &'static str, &'static str)> {
    match ns {
        "math" => vec![
            ("abs", "fn(Float) -> Float", "Floating-point absolute value"),
            ("abs_int", "fn(Integer) -> Integer", "Integer absolute value"),
            ("sqrt", "fn(Float) -> Result<Float, String>", "Checked square root"),
            ("pow", "fn(Float, Float) -> Float", "Exponentiation"),
            ("sin", "fn(Float) -> Float", "Sine (radians)"),
            ("cos", "fn(Float) -> Float", "Cosine (radians)"),
            ("tan", "fn(Float) -> Float", "Tangent (radians)"),
            ("floor", "fn(Float) -> Float", "Floor to nearest integer float"),
            ("ceil", "fn(Float) -> Float", "Ceiling to nearest integer float"),
            ("round", "fn(Float) -> Float", "Round to nearest integer float"),
            ("log", "fn(Float) -> Float", "Natural logarithm"),
            ("min", "fn(Integer, Integer) -> Integer", "Minimum of two integers"),
            ("max", "fn(Integer, Integer) -> Integer", "Maximum of two integers"),
        ],
        "text" => vec![
            ("split", "fn(&String, &String) -> List<String>", "Split string by separator"),
            ("join", "fn(&List<String>, &String) -> String", "Join strings with separator"),
            ("trim", "fn(&String) -> String", "Trim surrounding whitespace"),
            ("upper", "fn(&String) -> String", "Convert string to uppercase"),
            ("lower", "fn(&String) -> String", "Convert string to lowercase"),
            ("contains", "fn(&String, &String) -> Boolean", "Check substring presence"),
            ("starts_with", "fn(&String, &String) -> Boolean", "Check prefix"),
            ("ends_with", "fn(&String, &String) -> Boolean", "Check suffix"),
            ("replace", "fn(&String, &String, &String) -> String", "Replace all occurrences"),
            ("pad_left", "fn(&String, Integer, &String) -> String", "Left-pad to width"),
            ("pad_right", "fn(&String, Integer, &String) -> String", "Right-pad to width"),
            ("repeat", "fn(&String, Integer) -> String", "Repeat string N times"),
            ("lines", "fn(&String) -> List<String>", "Split text into lines"),
            ("index_of", "fn(&String, &String) -> Option<Integer>", "Find substring char index"),
            ("split_once", "fn(&String, &String) -> Option<(String, String)>", "Split on first separator occurrence"),
            ("chars", "fn(&String) -> List<Character>", "Collect Unicode characters"),
            ("substring", "fn(&String, Integer, Integer) -> String", "Extract character slice"),
            ("parse_int", "fn(&String) -> Result<Integer, String>", "Parse trimmed integer from string"),
        ],
        "path" => vec![
            ("join", "fn(&String, &String) -> String", "Join two path segments"),
            ("basename", "fn(&String) -> String", "Extract final path component"),
            ("dirname", "fn(&String) -> String", "Extract parent directory path"),
            ("extension", "fn(&String) -> Option<String>", "Extract file extension"),
            ("normalize", "fn(&String) -> String", "Normalize `.` and `..` segments cleanly"),
        ],
        "collections" => vec![
            ("set_new", "fn() -> Set<T>", "Create a deterministic ordered Set"),
            ("union", "fn(&Set<T>, &Set<T>) -> Set<T>", "Deterministic sorted union"),
            ("intersection", "fn(&Set<T>, &Set<T>) -> Set<T>", "Deterministic sorted intersection"),
            ("sum", "fn(&List<Integer>) -> Integer", "Sum list of integers"),
            ("sort", "fn(&List<T>) -> List<T>", "Return sorted copy of list"),
            ("reverse", "fn(&List<T>) -> List<T>", "Return reversed copy of list"),
        ],
        "fs" => vec![
            ("read_file", "fn(&String) -> Result<String, String>", "Read UTF-8 file [FileRead]"),
            ("write_file", "fn(&String, &String) -> Result<Unit, String>", "Write UTF-8 file [FileWrite]"),
            ("exists", "fn(&String) -> Boolean", "Check file existence [FileRead]"),
            ("remove_file", "fn(&String) -> Result<Unit, String>", "Remove file [FileWrite]"),
        ],
        "json" => vec![
            ("stringify", "fn(&Any) -> String", "Deterministic JSON serialization"),
            ("parse", "fn(&String) -> Result<Any, String>", "Parse JSON string"),
        ],
        "time" => vec![
            ("now_millis", "fn() -> Integer", "Current UNIX timestamp in ms [Time]"),
            ("sleep_ms", "fn(Integer) -> Unit", "Sleep N milliseconds [Time]"),
        ],
        "sys" => vec![
            ("platform", "fn() -> String", "Target operating system name"),
            ("env", "fn(&String) -> Option<String>", "Read environment variable [SystemEnv]"),
            ("args", "fn() -> List<String>", "Command-line arguments [SystemEnv]"),
            ("read_line", "fn(&String) -> String", "Print prompt and read one line from stdin [Console]"),
            ("exec", "fn(&String, &List<String>) -> Result<String, String>", "Run OS command [Process]"),
        ],
        "net" => vec![
            ("http_get", "fn(&String) -> Result<String, String>", "HTTP GET request [Network]"),
        ],
        "py" => vec![
            ("eval_json", "fn(&String, &String) -> Result<String, String>", "Evaluate Python code with JSON input [PythonHost]"),
            ("call", "fn(&String, &String, &String) -> Result<String, String>", "Call Python module function with JSON args [PythonHost]"),
        ],
        "Set" => vec![("new", "fn() -> Set<T>", "Create empty Set")],
        "Channel" => vec![
            ("new", "fn() -> Channel<T>", "Create unbounded typed channel [Concurrency]"),
            ("bounded", "fn(capacity: Integer) -> Channel<T>", "Create bounded typed channel with backpressure [Concurrency]"),
        ],
        "TaskScope" => vec![
            ("run", "fn(body: fn(TaskScope) -> R) -> Result<R, String>", "Run structured task scope that joins all child tasks [Concurrency]"),
            ("run_limited", "fn(max_tasks: Integer, body: fn(TaskScope) -> R) -> Result<R, String>", "Run bounded structured task scope [Concurrency]"),
        ],
        "CancellationToken" => vec![
            ("new", "fn() -> CancellationToken", "Create cooperative cancellation token [Concurrency]"),
        ],
        "Concurrency" => vec![
            ("active_tasks", "fn() -> Integer", "Active spawned task count [Concurrency]"),
            ("max_tasks", "fn() -> Integer", "Global concurrent task limit [Concurrency]"),
            ("max_channel_capacity", "fn() -> Integer", "Maximum bounded channel capacity [Concurrency]"),
            ("is_cancelled", "fn() -> Boolean", "Check whether current task token is cancelled"),
            ("check_cancelled", "fn() -> Result<Unit, String>", "Return Err if current task token is cancelled"),
        ],
        "Option" => vec![
            ("Some", "Some(value)", "Present Option variant"),
            ("None", "None", "Empty Option variant"),
        ],
        "Result" => vec![
            ("Ok", "Ok(value)", "Success Result variant"),
            ("Err", "Err(error)", "Error Result variant"),
        ],
        "reactive" => vec![
            ("cell", "fn(T) -> Signal<T>", "Create reactive source cell"),
            ("get", "fn(&Signal<T>) -> T", "Read reactive signal value"),
            ("set", "fn(&mut Signal<T>, T) -> Unit", "Update reactive signal and propagate"),
            ("derive", "fn(&Signal<T>, fn(T) -> U) -> Signal<U>", "Create derived signal"),
            ("computed", "fn(fn() -> T) -> Signal<T>", "Create dynamically tracked computed signal"),
            ("dispose", "fn(&mut Signal<T>) -> Unit", "Dispose reactive signal"),
        ],
        _ => Vec::new(),
    }
}

fn completion_item(
    label: &str,
    kind: i64,
    detail: &str,
    insert_text: Option<&str>,
    is_snippet: bool,
) -> JsonValue {
    let mut entries = vec![
        ("label", JsonValue::String(label.to_string())),
        ("kind", JsonValue::Int(kind)),
        ("detail", JsonValue::String(detail.to_string())),
    ];
    if let Some(ins) = insert_text {
        entries.push(("insertText", JsonValue::String(ins.to_string())));
    }
    if is_snippet {
        entries.push(("insertTextFormat", JsonValue::Int(2)));
    }
    JsonValue::object(entries)
}

/// Computes context-aware `textDocument/completion` items at `pos`.
pub fn compute_completion(analysis: &DocumentAnalysis, pos: LspPosition) -> Vec<JsonValue> {
    let raw_offset = analysis.line_index.position_to_offset(&analysis.text, pos);
    let offset = clamp_char_boundary(&analysis.text, raw_offset);
    let before_cursor = &analysis.text[..offset];
    let line_start = before_cursor.rfind('\n').map(|i| i + 1).unwrap_or(0);
    let line_prefix = &before_cursor[line_start..];
    let trimmed_line = line_prefix.trim_start();

    let mut items = Vec::new();
    let mut seen = HashSet::new();

    // 1. Capability completion after `Require capability ...`
    let lower_line = trimmed_line.to_ascii_lowercase();
    if lower_line.starts_with("require capability") || lower_line.starts_with("require capabilities") {
        for (cap, desc) in CAPABILITY_INFO {
            if seen.insert((*cap).to_string()) {
                items.push(completion_item(cap, 20, desc, None, false));
            }
        }
        return items;
    }

    // 1b. Module import completion after `Use module ...`
    if lower_line.starts_with("use module ") || lower_line.starts_with("import ") {
        let after_kw = trimmed_line
            .split_whitespace()
            .last()
            .filter(|_| !trimmed_line.ends_with(char::is_whitespace))
            .unwrap_or("");
        for std_mod in [
            "std::math",
            "std::text",
            "std::collections",
            "std::fs",
            "std::json",
            "std::time",
            "std::sys",
            "std::net",
            "std::concurrency",
            "std::path",
            "std::reactive",
            "std::py",
        ] {
            if std_mod.starts_with(after_kw) && seen.insert(std_mod.to_string()) {
                items.push(completion_item(std_mod, 9, "Built-in SYLA module", None, false));
            }
        }
        for dir in &analysis.search_dirs {
            if let Ok(read) = std::fs::read_dir(dir) {
                for entry in read.filter_map(Result::ok) {
                    let p = entry.path();
                    if p.is_file()
                        && syla_diagnostics::is_canonical_source_path(&p)
                        && let Some(stem) = p.file_stem().and_then(|s| s.to_str())
                        && stem.starts_with(after_kw)
                        && seen.insert(stem.to_string())
                    {
                        items.push(completion_item(stem, 9, "Workspace SYLA module", None, false));
                    }
                }
            }
        }
        if !items.is_empty() {
            return items;
        }
    }

    // 2. Namespace / Imported Module / Choice path completion (`ns::prefix` or `mod::Choice::prefix`)
    if let Some(colon_pos) = line_prefix.rfind("::") {
        let head = &line_prefix[..colon_pos];
        let full_ns_chain = extract_path_chain_tail(head);
        let ns = full_ns_chain
            .rsplit("::")
            .next()
            .unwrap_or("")
            .to_string();
        let typed_suffix = &line_prefix[colon_pos + 2..];
        let mut matched_ns = false;

        for (name, detail, doc) in stdlib_namespace_items(&ns) {
            matched_ns = true;
            if name.starts_with(typed_suffix) && seen.insert(name.to_string()) {
                items.push(completion_item(
                    name,
                    3,
                    &format!("{} — {}", detail, doc),
                    None,
                    false,
                ));
            }
        }

        // Imported module symbols (functions, externs, constants, records, choices, traits)
        if !ns.is_empty() {
            for entry in &analysis.index.decls {
                if entry.visibility == Visibility::Private && entry.uri != analysis.uri {
                    continue;
                }
                if entry.aliases.iter().any(|a| a == &ns)
                    && entry.name.starts_with(typed_suffix)
                    && seen.insert(entry.name.clone())
                {
                    matched_ns = true;
                    let kind_num = decl_completion_kind(&entry.kind);
                    let detail = entry
                        .signature
                        .clone()
                        .or_else(|| entry.ty.as_ref().map(|t| t.to_string()))
                        .unwrap_or_else(|| format!("Symbol from `{}`", ns));
                    items.push(completion_item(&entry.name, kind_num, &detail, None, false));
                }
            }
        }

        // User-defined Choice variants (`Choice::Var` and `mod::Choice::Var`) & Record methods
        let choice_qual = full_ns_chain.rsplit("::").next().unwrap_or(&ns);
        for entry in &analysis.index.decls {
            if entry.visibility == Visibility::Private && entry.uri != analysis.uri {
                continue;
            }
            match &entry.kind {
                DeclKind::ChoiceVariant(ch) if ch == &ns || ch == choice_qual => {
                    matched_ns = true;
                    if entry.name.starts_with(typed_suffix) && seen.insert(entry.name.clone()) {
                        let sig = entry.signature.as_deref().unwrap_or("Choice variant");
                        items.push(completion_item(&entry.name, 20, sig, None, false));
                    }
                }
                DeclKind::Method(rec) if rec == &ns || rec == choice_qual => {
                    matched_ns = true;
                    if entry.name.starts_with(typed_suffix) && seen.insert(entry.name.clone()) {
                        let sig = entry.signature.as_deref().unwrap_or("Record method");
                        items.push(completion_item(&entry.name, 2, sig, None, false));
                    }
                }
                DeclKind::TraitMethod(tr) if tr == &ns || tr == choice_qual => {
                    matched_ns = true;
                    if entry.name.starts_with(typed_suffix) && seen.insert(entry.name.clone()) {
                        let sig = entry.signature.as_deref().unwrap_or("Trait method");
                        items.push(completion_item(&entry.name, 2, sig, None, false));
                    }
                }
                _ => {}
            }
        }
        if matched_ns {
            return items;
        }
    }

    // 3. Member completion after `.` (`receiver.prefix`, including chained `a.b.` & `self.`)
    if let Some(dot_pos) = line_prefix.rfind('.') {
        let after_dot = &line_prefix[dot_pos + 1..];
        let before_dot = line_prefix[..dot_pos].trim_end();
        if !before_dot.is_empty() && after_dot.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
            let scoped_locals = collect_scoped_local_map(analysis, offset);
            let recv_ty = infer_receiver_chain_type(analysis, before_dot, offset, &scoped_locals);
            push_member_completions(analysis, recv_ty.as_ref(), after_dot, &mut seen, &mut items);
            if !items.is_empty() {
                return items;
            }
        }
    }

    // 4. General statement/expression context: Controlled English, keywords, namespaces, symbols
    let word_prefix: String = line_prefix
        .chars()
        .rev()
        .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
        .collect::<String>()
        .chars()
        .rev()
        .collect();
    let lower_prefix = word_prefix.to_ascii_lowercase();

    let english_snippets: &[(&str, &str, &str)] = &[
        ("Let be", "Controlled English immutable binding", "Let ${1:name} be ${2:value}."),
        ("Let mutable be", "Controlled English mutable binding", "Let mutable ${1:name} be ${2:value}."),
        ("Calculate as", "Controlled English calculation", "Calculate ${1:result} as ${2:expr}."),
        ("Set to", "Controlled English reassignment", "Set ${1:target} to ${2:value}."),
        ("Yield", "Controlled English output statement", "Yield ${1:expr}."),
        ("Define function", "Controlled English function declaration", "Define function ${1:name}(${2:x: Integer}) returning ${3:Integer}:\n    Return ${4:x}.\nEnd."),
        ("Define record", "Controlled English record type", "Define record ${1:Name} with\n    ${2:field}: ${3:Integer}\nEnd."),
        ("Define choice", "Controlled English choice (sum) type", "Define choice ${1:Name} with\n    ${2:Variant}\nEnd."),
        ("Define trait", "Controlled English trait definition", "Define trait ${1:Name} with\n    Define function ${2:method}(self) returning ${3:Unit}.\nEnd."),
        ("To given", "Natural-language function declaration", "To ${1:name} given ${2:x: Integer} returning ${3:Integer}:\n    Return ${4:x}.\nEnd."),
        ("If then", "Controlled English conditional block", "If ${1:cond} then:\n    ${2}\nEnd."),
        ("For from to inclusive", "Controlled English inclusive range loop", "For ${1:i} from ${2:1} to ${3:10} inclusive do:\n    ${4}\nEnd."),
        ("Repeat times", "Controlled English counted loop", "Repeat ${1:3} times:\n    ${2}\nEnd."),
        ("Require capability", "Declare static security capability", "Require capability ${1:FileRead}."),
        ("Use module", "Import local or standard library module", "Use module ${1:name}."),
        ("Borrow", "Shared borrow expression", "Borrow ${1:value}"),
        ("Mutably borrow", "Exclusive mutable borrow expression", "Mutably borrow ${1:value}"),
        ("Clone", "Explicit deep clone expression", "Clone ${1:value}"),
    ];

    for (label, detail, snippet) in english_snippets {
        if (word_prefix.is_empty() || label.to_ascii_lowercase().starts_with(&lower_prefix))
            && seen.insert((*label).to_string())
        {
            items.push(completion_item(label, 15, detail, Some(snippet), true));
        }
    }

    for kw in [
        "fn", "let", "mut", "mutable", "if", "else", "while", "for", "match", "case", "return",
        "impl", "trait", "record", "choice", "spawn", "await", "Test", "Assert", "Edition",
        "true", "false", "nothing",
    ] {
        if (word_prefix.is_empty() || kw.to_ascii_lowercase().starts_with(&lower_prefix))
            && seen.insert(kw.to_string())
        {
            items.push(completion_item(kw, 14, "SYLA keyword", None, false));
        }
    }

    for (ns, doc) in STDLIB_NAMESPACES {
        if (word_prefix.is_empty() || ns.to_ascii_lowercase().starts_with(&lower_prefix))
            && seen.insert((*ns).to_string())
        {
            items.push(completion_item(ns, 9, doc, None, false));
        }
    }

    // Imported module aliases (`alias::`)
    for mod_alias in analysis.index.modules_by_path.keys() {
        let ns_label = format!("{}::", mod_alias);
        if (word_prefix.is_empty() || ns_label.to_ascii_lowercase().starts_with(&lower_prefix))
            && seen.insert(ns_label.clone())
        {
            items.push(completion_item(
                &ns_label,
                9,
                &format!("Imported module `{}`", mod_alias),
                None,
                false,
            ));
        }
    }

    // Channel methods come from the same authoritative table `syla_sema` types
    // against, so the editor cannot suggest a method the compiler rejects.
    for method in syla_types::CHANNEL_METHODS {
        if (word_prefix.is_empty()
            || method.name.to_ascii_lowercase().starts_with(&lower_prefix))
            && seen.insert(method.name.to_string())
        {
            items.push(completion_item(
                method.name,
                2,
                "Channel<T> method",
                None,
                false,
            ));
        }
    }

    // Bytes methods come from the same authoritative table as the compiler.
    for method in syla_types::BYTES_METHODS {
        if (word_prefix.is_empty()
            || method.name.to_ascii_lowercase().starts_with(&lower_prefix))
            && seen.insert(method.name.to_string())
        {
            items.push(completion_item(
                method.name,
                2,
                "Bytes method",
                None,
                false,
            ));
        }
    }

    for builtin in [
        "Set::new()", "Channel::new()", "Channel::bounded", "Some", "None", "Ok", "Err", "len",
        "to_string", "parse_int", "parse_float", "range", "type_of", "TaskScope::run",
        "TaskScope::run_limited", "CancellationToken::new", "Concurrency::active_tasks",
        "Concurrency::max_tasks", "Concurrency::max_channel_capacity",
    ] {
        if (word_prefix.is_empty() || builtin.to_ascii_lowercase().starts_with(&lower_prefix))
            && seen.insert(builtin.to_string())
        {
            items.push(completion_item(builtin, 3, "Builtin", None, false));
        }
    }

    // If cursor is inside an `impl <Trait> for <Type>` block, surface that trait's methods
    if let Some(enclosing_trait) = find_enclosing_impl_trait(&analysis.primary_ast.statements, offset) {
        for entry in &analysis.index.decls {
            if let DeclKind::TraitMethod(tr) = &entry.kind
                && tr == &enclosing_trait
                && (word_prefix.is_empty() || entry.name.to_ascii_lowercase().starts_with(&lower_prefix))
                && seen.insert(entry.name.clone())
            {
                let det = entry.signature.as_deref().unwrap_or("Trait method");
                items.push(completion_item(&entry.name, 2, det, None, false));
            }
        }
    }

    // All accessible declared symbols from SymbolIndex (excluding private cross-module items)
    for entry in &analysis.index.decls {
        if matches!(
            entry.kind,
            DeclKind::RecordField(_) | DeclKind::Method(_) | DeclKind::TraitMethod(_)
        ) {
            continue;
        }
        if entry.visibility == Visibility::Private && entry.uri != analysis.uri {
            continue;
        }
        if !word_prefix.is_empty() && !entry.name.to_ascii_lowercase().starts_with(&lower_prefix) {
            continue;
        }
        if seen.insert(entry.name.clone()) {
            let kind_num = decl_completion_kind(&entry.kind);
            let detail = entry
                .signature
                .clone()
                .or_else(|| entry.ty.as_ref().map(|t| t.to_string()))
                .unwrap_or_else(|| "SYLA symbol".to_string());
            items.push(completion_item(&entry.name, kind_num, &detail, None, false));
        }
    }

    // Scope-aware in-scope local bindings & parameters at cursor offset
    let scoped = collect_scoped_local_map(analysis, offset);
    let mut local_entries: Vec<(&String, &(Type, &'static str))> = scoped.iter().collect();
    local_entries.sort_by(|a, b| a.0.cmp(b.0));
    for (name, (ty, role)) in local_entries {
        if (word_prefix.is_empty() || name.to_ascii_lowercase().starts_with(&lower_prefix))
            && seen.insert(name.clone())
        {
            let detail = if *ty == Type::Any {
                (*role).to_string()
            } else {
                format!("{}: {}", role, ty)
            };
            items.push(completion_item(name, 6, &detail, None, false));
        }
    }

    items
}

fn decl_completion_kind(kind: &DeclKind) -> i64 {
    match kind {
        DeclKind::Function | DeclKind::ExternFn => 3,
        DeclKind::Method(_) | DeclKind::TraitMethod(_) => 2,
        DeclKind::Record => 22,
        DeclKind::Choice => 13,
        DeclKind::Trait => 8,
        DeclKind::ChoiceVariant(_) => 20,
        DeclKind::RecordField(_) => 5,
        DeclKind::Constant => 21,
        DeclKind::Module => 9,
        DeclKind::Variable | DeclKind::Parameter => 6,
    }
}

fn extract_path_chain_tail(head: &str) -> String {
    let trimmed = head.trim_end();
    let bytes = trimmed.as_bytes();
    let mut i = bytes.len();
    while i > 0 {
        let b = bytes[i - 1];
        if b.is_ascii_alphanumeric() || b == b'_' || b == b':' {
            i -= 1;
        } else {
            break;
        }
    }
    trimmed[i..].to_string()
}

fn find_enclosing_impl_trait(stmts: &[Stmt], offset: usize) -> Option<String> {
    for stmt in stmts {
        if let StmtKind::ImplBlock {
            trait_name: Some(tr),
            ..
        } = &stmt.kind
            && offset >= stmt.span.start
            && offset <= stmt.span.end
        {
            return Some(tr.clone());
        }
    }
    None
}

fn infer_receiver_chain_type(
    analysis: &DocumentAnalysis,
    before_dot: &str,
    offset: usize,
    scoped_locals: &HashMap<String, (Type, &'static str)>,
) -> Option<Type> {
    // Handle chained member path such as `user.profile` or `r` or `func()`
    let trimmed = before_dot.trim_end();
    if let Some(call_start) = trimmed.strip_suffix("()") {
        let callee = extract_path_chain_tail(call_start);
        if let Some(&id) = analysis.index.top_level_by_name.get(&callee)
            && let Some(Type::Function { ret, .. }) = analysis.index.decls[id].ty.as_ref()
        {
            return Some((**ret).clone());
        }
        if let Some(sig) = syla_sema::lookup_builtin_function(&callee) {
            return Some(sig.ret.clone());
        }
    }

    // Collect contiguous `a.b.c` chain ending right before `.`
    let chain_start = trimmed
        .rfind(|c: char| !c.is_ascii_alphanumeric() && c != '_' && c != '.' && c != ':')
        .map(|i| i + 1)
        .unwrap_or(0);
    let chain = trimmed[chain_start..].trim();
    if chain.is_empty() {
        return None;
    }
    let parts: Vec<&str> = chain.split('.').filter(|s| !s.is_empty()).collect();
    if parts.is_empty() {
        return None;
    }

    let mut cur_ty = infer_single_ident_type(analysis, parts[0], offset, scoped_locals)?;
    for field in &parts[1..] {
        let bare_name = match &cur_ty {
            Type::Reference { inner, .. } => match inner.as_ref() {
                Type::Record { name, .. } => name.as_str(),
                _ => return None,
            },
            Type::Record { name, .. } => name.as_str(),
            _ => return None,
        };
        cur_ty = lookup_record_field_type(analysis, bare_name, field)?;
    }
    Some(cur_ty)
}

fn infer_single_ident_type(
    analysis: &DocumentAnalysis,
    recv_name: &str,
    _offset: usize,
    scoped_locals: &HashMap<String, (Type, &'static str)>,
) -> Option<Type> {
    if let Some((ty, _)) = scoped_locals.get(recv_name)
        && *ty != Type::Any
    {
        return Some(ty.clone());
    }
    if let Some(&id) = analysis.index.top_level_by_name.get(recv_name)
        && let Some(ty) = analysis.index.decls[id].ty.clone()
    {
        return Some(ty);
    }
    if let Some(checked) = &analysis.checked {
        for tok in &analysis.primary_tokens {
            if let TokenKind::Ident(ref id_name) = tok.kind
                && id_name == recv_name
                && let Some(ty) = checked.expr_types.get(&(tok.span.start, tok.span.end))
            {
                return Some(ty.clone());
            }
        }
    }
    for entry in &analysis.index.decls {
        if entry.name == recv_name
            && let Some(ref ty) = entry.ty
        {
            return Some(ty.clone());
        }
    }
    None
}

fn lookup_record_field_type(
    analysis: &DocumentAnalysis,
    rec_name: &str,
    field: &str,
) -> Option<Type> {
    let bare = rec_name.rsplit("::").next().unwrap_or(rec_name);
    if let Some(checked) = &analysis.checked
        && let Some(rec) = checked.records.get(bare)
        && let Some((_, fty)) = rec.fields.iter().find(|(n, _)| n == field)
    {
        return Some(fty.clone());
    }
    if let Some(&id) = analysis
        .index
        .fields_by_key
        .get(&(bare.to_string(), field.to_string()))
        && let Some(ty) = analysis.index.decls[id].ty.clone()
    {
        return Some(ty);
    }
    None
}

fn push_member_completions(
    analysis: &DocumentAnalysis,
    ty_opt: Option<&Type>,
    prefix: &str,
    seen: &mut HashSet<String>,
    items: &mut Vec<JsonValue>,
) {
    let bare = ty_opt.map(|t| match t {
        Type::Reference { inner, .. } => inner.as_ref(),
        other => other,
    });

    if matches!(bare, Some(Type::Set(_))) {
        for (m, det) in [
            ("insert", "fn(&mut self, item: T) -> Boolean"),
            ("contains", "fn(&self, item: &T) -> Boolean"),
            ("remove", "fn(&mut self, item: &T) -> Boolean"),
            ("to_list", "fn(&self) -> List<T>"),
            ("len", "fn(&self) -> Integer"),
            ("is_empty", "fn(&self) -> Boolean"),
        ] {
            if m.starts_with(prefix) && seen.insert(m.to_string()) {
                items.push(completion_item(m, 2, det, None, false));
            }
        }
        return;
    }

    if let Some(Type::Record { name, .. } | Type::Choice { name, .. }) = bare {
        let short_name = name.rsplit("::").next().unwrap_or(name);
        if let Some(checked) = &analysis.checked
            && let Some(rec) = checked.records.get(short_name)
        {
            for (fname, fty) in &rec.fields {
                if fname.starts_with(prefix) && seen.insert(fname.clone()) {
                    items.push(completion_item(
                        fname,
                        5,
                        &format!("{}: {}", fname, fty),
                        None,
                        false,
                    ));
                }
            }
        }
        let impl_traits: Vec<String> = analysis
            .index
            .trait_impls
            .iter()
            .filter(|(_, tgt)| tgt == short_name || tgt == name)
            .map(|(tr, _)| tr.clone())
            .collect();
        for entry in &analysis.index.decls {
            match &entry.kind {
                DeclKind::RecordField(rec)
                    if (rec == short_name || rec == name)
                        && entry.name.starts_with(prefix)
                        && seen.insert(entry.name.clone()) =>
                {
                    let det = entry
                        .ty
                        .as_ref()
                        .map(|t| format!("{}: {}", entry.name, t))
                        .unwrap_or_else(|| "Record field".to_string());
                    items.push(completion_item(&entry.name, 5, &det, None, false));
                }
                DeclKind::Method(rec)
                    if (rec == short_name || rec == name)
                        && entry.name.starts_with(prefix)
                        && seen.insert(entry.name.clone()) =>
                {
                    let det = entry.signature.as_deref().unwrap_or("Method");
                    items.push(completion_item(&entry.name, 2, det, None, false));
                }
                DeclKind::TraitMethod(tr)
                    if impl_traits.iter().any(|t| t == tr)
                        && entry.name.starts_with(prefix)
                        && seen.insert(entry.name.clone()) =>
                {
                    let det = entry.signature.as_deref().unwrap_or("Trait method");
                    items.push(completion_item(&entry.name, 2, det, None, false));
                }
                _ => {}
            }
        }
        return;
    }

    if let Some(Type::Tuple(elems)) = bare {
        for (idx, ety) in elems.iter().enumerate() {
            let lbl = idx.to_string();
            if lbl.starts_with(prefix) && seen.insert(lbl.clone()) {
                items.push(completion_item(
                    &lbl,
                    5,
                    &format!("tuple.{}: {}", idx, ety),
                    None,
                    false,
                ));
            }
        }
        return;
    }

    let builtin_methods: &[(&str, &str)] = match bare {
        Some(Type::String) => &[
            ("len", "fn(&self) -> Integer"),
            ("trim", "fn(&self) -> String"),
            ("upper", "fn(&self) -> String"),
            ("lower", "fn(&self) -> String"),
            ("split", "fn(&self, sep: &String) -> List<String>"),
            ("contains", "fn(&self, sub: &String) -> Boolean"),
            ("starts_with", "fn(&self, prefix: &String) -> Boolean"),
            ("ends_with", "fn(&self, suffix: &String) -> Boolean"),
            ("replace", "fn(&self, from: &String, to: &String) -> String"),
            ("pad_left", "fn(&self, width: Integer, pad: &String) -> String"),
            ("pad_right", "fn(&self, width: Integer, pad: &String) -> String"),
            ("repeat", "fn(&self, count: Integer) -> String"),
            ("lines", "fn(&self) -> List<String>"),
            ("index_of", "fn(&self, sub: &String) -> Option<Integer>"),
            ("split_once", "fn(&self, sep: &String) -> Option<(String, String)>"),
        ],
        Some(Type::Bytes) => &[
            ("len", "fn(&self) -> Integer"),
            ("is_empty", "fn(&self) -> Boolean"),
            ("get", "fn(&self, idx: Integer) -> Option<Integer>"),
            ("slice", "fn(&self, start: Integer, end: Integer) -> Result<Bytes, String>"),
            ("concat", "fn(&self, other: Bytes) -> Bytes"),
            ("to_text", "fn(&self) -> Result<String, String>"),
            ("hex", "fn(&self) -> String"),
        ],
        Some(Type::List(_)) => &[
            ("push", "fn(&mut self, item: T) -> Unit"),
            ("pop", "fn(&mut self) -> Option<T>"),
            ("len", "fn(&self) -> Integer"),
            ("is_empty", "fn(&self) -> Boolean"),
            ("contains", "fn(&self, item: &T) -> Boolean"),
            ("get", "fn(&self, idx: Integer) -> Option<T>"),
            ("first", "fn(&self) -> Option<T>"),
            ("last", "fn(&self) -> Option<T>"),
            ("slice", "fn(&self, start: Integer, end: Integer) -> List<T>"),
            ("map", "fn(&self, f: fn(T) -> U) -> List<U>"),
            ("filter", "fn(&self, f: fn(&T) -> Boolean) -> List<T>"),
            ("fold", "fn(&self, init: A, f: fn(A, T) -> A) -> A"),
            ("any", "fn(&self, f: fn(T) -> Boolean) -> Boolean"),
            ("all", "fn(&self, f: fn(T) -> Boolean) -> Boolean"),
            ("find", "fn(&self, f: fn(T) -> Boolean) -> Option<T>"),
            ("enumerate", "fn(&self) -> List<(Integer, T)>"),
            ("zip", "fn(&self, other: List<U>) -> List<(T, U)>"),
            ("reverse", "fn(&self) -> List<T>"),
            ("sort", "fn(&self) -> List<T>"),
            ("join", "fn(&self, sep: &String) -> String"),
        ],
        Some(Type::Map(_, _)) => &[
            ("insert", "fn(&mut self, k: K, v: V) -> Unit"),
            ("get", "fn(&self, k: &K) -> Option<V>"),
            ("contains_key", "fn(&self, k: &K) -> Boolean"),
            ("remove", "fn(&mut self, k: &K) -> Option<V>"),
            ("keys", "fn(&self) -> List<K>"),
            ("values", "fn(&self) -> List<V>"),
            ("entries", "fn(&self) -> List<(K, V)>"),
            ("len", "fn(&self) -> Integer"),
            ("is_empty", "fn(&self) -> Boolean"),
        ],
        Some(Type::Set(_)) => &[
            ("insert", "fn(&mut self, item: T) -> Boolean"),
            ("contains", "fn(&self, item: &T) -> Boolean"),
            ("remove", "fn(&mut self, item: &T) -> Boolean"),
            ("to_list", "fn(&self) -> List<T>"),
            ("len", "fn(&self) -> Integer"),
            ("is_empty", "fn(&self) -> Boolean"),
        ],
        Some(Type::Option(_)) => &[
            ("is_some", "fn(&self) -> Boolean"),
            ("is_none", "fn(&self) -> Boolean"),
            ("unwrap", "fn(&self) -> T"),
            ("unwrap_or", "fn(&self, default: T) -> T"),
            ("expect", "fn(&self, msg: &String) -> T"),
            ("ok_or", "fn(&self, err: E) -> Result<T, E>"),
            ("map", "fn(&self, f: fn(T) -> U) -> Option<U>"),
            ("and_then", "fn(&self, f: fn(T) -> Option<U>) -> Option<U>"),
        ],
        Some(Type::Result(_, _)) => &[
            ("is_ok", "fn(&self) -> Boolean"),
            ("is_err", "fn(&self) -> Boolean"),
            ("unwrap", "fn(&self) -> T"),
            ("unwrap_or", "fn(&self, default: T) -> T"),
            ("expect", "fn(&self, msg: &String) -> T"),
            ("ok", "fn(&self) -> Option<T>"),
            ("err", "fn(&self) -> Option<E>"),
            ("context", "fn(&self, prefix: &String) -> Result<T, String>"),
            ("map", "fn(&self, f: fn(T) -> U) -> Result<U, E>"),
            ("map_err", "fn(&self, f: fn(E) -> E2) -> Result<T, E2>"),
            ("and_then", "fn(&self, f: fn(T) -> Result<U, E>) -> Result<U, E>"),
        ],
        Some(Type::Channel(_)) => &[
            ("send", "fn(&self, item: T) -> Unit"),
            ("try_send", "fn(&self, item: T) -> Result<Unit, String>"),
            ("send_result", "fn(&self, item: T) -> Result<Unit, String>"),
            ("recv", "fn(&self) -> T"),
            ("recv_result", "fn(&self) -> Result<T, String>"),
            ("try_recv", "fn(&self) -> Result<Option<T>, String>"),
            ("close", "fn(&self) -> Boolean"),
            ("is_closed", "fn(&self) -> Boolean"),
            ("len", "fn(&self) -> Integer"),
            ("is_empty", "fn(&self) -> Boolean"),
            ("capacity", "fn(&self) -> Option<Integer>"),
        ],
        Some(Type::TaskScope) => &[
            ("spawn", "fn(&self, worker: fn() -> T) -> Task<T>"),
            ("cancel", "fn(&self) -> Boolean"),
            ("is_cancelled", "fn(&self) -> Boolean"),
            ("token", "fn(&self) -> CancellationToken"),
            ("active_tasks", "fn(&self) -> Integer"),
        ],
        Some(Type::CancellationToken) => &[
            ("cancel", "fn(&self) -> Boolean"),
            ("is_cancelled", "fn(&self) -> Boolean"),
            ("check", "fn(&self) -> Result<Unit, String>"),
            ("child", "fn(&self) -> CancellationToken"),
            ("run", "fn(&self, body: fn() -> T) -> T"),
        ],
        _ => &[],
    };

    for (m, det) in builtin_methods {
        if m.starts_with(prefix) && seen.insert((*m).to_string()) {
            items.push(completion_item(m, 2, det, None, false));
        }
    }

    // If type wasn't resolved (incomplete expression on current line), expose record fields/methods + common methods
    if items.is_empty() {
        for entry in &analysis.index.decls {
            if let DeclKind::RecordField(_) = entry.kind {
                if entry.name.starts_with(prefix) && seen.insert(entry.name.clone()) {
                    items.push(completion_item(&entry.name, 5, "Record field", None, false));
                }
            } else if let DeclKind::Method(_) = entry.kind
                && entry.name.starts_with(prefix) && seen.insert(entry.name.clone()) {
                    let sig = entry.signature.as_deref().unwrap_or("Method");
                    items.push(completion_item(&entry.name, 2, sig, None, false));
                }
        }
        for (m, det) in [
            ("len", "fn(&self) -> Integer"),
            ("push", "fn(&mut self, item) -> Unit"),
            ("unwrap_or", "fn(&self, default) -> T"),
            ("map", "fn(&self, f) -> ..."),
            ("trim", "fn(&self) -> String"),
        ] {
            if m.starts_with(prefix) && seen.insert(m.to_string()) {
                items.push(completion_item(m, 2, det, None, false));
            }
        }
    }
}

fn infer_ast_expr_type(
    analysis: &DocumentAnalysis,
    expr: &Expr,
    locals: &HashMap<String, (Type, &'static str)>,
) -> Option<Type> {
    if let Some(checked) = &analysis.checked
        && let Some(t) = checked.expr_types.get(&(expr.span.start, expr.span.end))
    {
        return Some(t.clone());
    }
    match &expr.kind {
        ExprKind::Literal(lit) => Some(match lit {
            Literal::Int(_) => Type::Integer,
            Literal::Float(_) => Type::Float,
            Literal::String(_) => Type::String,
            Literal::Char(_) => Type::Character,
            Literal::Bool(_) => Type::Boolean,
            Literal::Nothing => Type::Unit,
        }),
        ExprKind::Ident(n) => locals
            .get(n)
            .map(|(t, _)| t.clone())
            .or_else(|| {
                analysis
                    .index
                    .top_level_by_name
                    .get(n)
                    .and_then(|&id| analysis.index.decls[id].ty.clone())
            }),
        ExprKind::RecordLit { name, .. } => Some(Type::Record {
            name: name.clone(),
            type_args: vec![],
        }),
        ExprKind::List(_) => Some(Type::List(Box::new(Type::Any))),
        ExprKind::Map(_) => Some(Type::Map(Box::new(Type::Any), Box::new(Type::Any))),
        ExprKind::Tuple(xs) => Some(Type::Tuple(
            xs.iter()
                .map(|x| infer_ast_expr_type(analysis, x, locals).unwrap_or(Type::Any))
                .collect(),
        )),
        ExprKind::FieldAccess { object, field } => {
            let obj_ty = infer_ast_expr_type(analysis, object, locals)?;
            let bare = match &obj_ty {
                Type::Reference { inner, .. } => match inner.as_ref() {
                    Type::Record { name, .. } => name.as_str(),
                    _ => return None,
                },
                Type::Record { name, .. } => name.as_str(),
                _ => return None,
            };
            lookup_record_field_type(analysis, bare, field)
        }
        ExprKind::Call { callee, .. } => {
            let cname = match &callee.kind {
                ExprKind::Ident(n) => n.clone(),
                ExprKind::Path(p) => p.join("::"),
                _ => return None,
            };
            match cname.as_str() {
                "Set::new" | "collections::set_new" => return Some(Type::Set(Box::new(Type::Any))),
                "Some" => return Some(Type::Option(Box::new(Type::Any))),
                "Ok" | "Err" => return Some(Type::Result(Box::new(Type::Any), Box::new(Type::String))),
                "Channel::new" | "Channel::bounded" | "channel" => {
                    return Some(Type::Channel(Box::new(Type::Any)))
                }
                "CancellationToken::new" => return Some(Type::CancellationToken),
                _ => {}
            }
            if let Some(&id) = analysis.index.top_level_by_name.get(&cname)
                && let Some(Type::Function { ret, .. }) = analysis.index.decls[id].ty.as_ref()
            {
                return Some((**ret).clone());
            }
            syla_sema::lookup_builtin_function(&cname).map(|sig| sig.ret.clone())
        }
        ExprKind::Borrow { expr: inner, mutable } => infer_ast_expr_type(analysis, inner, locals).map(|t| {
            Type::Reference {
                mutable: *mutable,
                inner: Box::new(t),
            }
        }),
        ExprKind::Move(inner) | ExprKind::Clone(inner) => infer_ast_expr_type(analysis, inner, locals),
        _ => None,
    }
}

fn bind_ast_pattern_locals(
    pat: &Pattern,
    ty: &Type,
    out: &mut HashMap<String, (Type, &'static str)>,
) {
    match pat {
        Pattern::Ident(n, _) => {
            out.insert(n.clone(), (ty.clone(), "pattern binding"));
        }
        Pattern::Tuple(elems, _) => {
            let elem_tys = match ty {
                Type::Tuple(ts) => ts.as_slice(),
                _ => &[],
            };
            for (i, sub) in elems.iter().enumerate() {
                let sub_ty = elem_tys.get(i).cloned().unwrap_or(Type::Any);
                bind_ast_pattern_locals(sub, &sub_ty, out);
            }
        }
        Pattern::Record { fields, .. } => {
            for (_, sub) in fields {
                bind_ast_pattern_locals(sub, &Type::Any, out);
            }
        }
        Pattern::Variant { bindings, .. } => {
            for sub in bindings {
                bind_ast_pattern_locals(sub, &Type::Any, out);
            }
        }
        Pattern::Wildcard(_) | Pattern::Literal(_, _) => {}
    }
}

fn collect_scoped_local_map(
    analysis: &DocumentAnalysis,
    offset: usize,
) -> HashMap<String, (Type, &'static str)> {
    let mut out = HashMap::new();
    collect_scoped_locals_in_stmts(analysis, &analysis.primary_ast.statements, offset, None, &mut out);
    out
}

fn collect_scoped_locals_in_stmts(
    analysis: &DocumentAnalysis,
    stmts: &[Stmt],
    offset: usize,
    enclosing_self: Option<&str>,
    out: &mut HashMap<String, (Type, &'static str)>,
) {
    for stmt in stmts {
        if stmt.span.start > offset {
            break;
        }
        match &stmt.kind {
            StmtKind::VarDecl {
                name,
                mutable,
                ty,
                value,
                ..
            } => {
                let inferred = ty
                    .as_ref()
                    .map(type_expr_to_type)
                    .or_else(|| infer_ast_expr_type(analysis, value, out))
                    .unwrap_or(Type::Any);
                let role = if *mutable { "mutable variable" } else { "variable" };
                out.insert(name.clone(), (inferred, role));
                if offset >= value.span.start && offset <= value.span.end {
                    collect_scoped_locals_in_expr(analysis, value, offset, enclosing_self, out);
                    return;
                }
            }
            StmtKind::ConstDecl { name, ty, value } => {
                let inferred = ty
                    .as_ref()
                    .map(type_expr_to_type)
                    .or_else(|| infer_ast_expr_type(analysis, value, out))
                    .unwrap_or(Type::Any);
                out.insert(name.clone(), (inferred, "constant"));
            }
            StmtKind::LetPattern { pattern, ty, value } => {
                let inferred = ty
                    .as_ref()
                    .map(type_expr_to_type)
                    .or_else(|| infer_ast_expr_type(analysis, value, out))
                    .unwrap_or(Type::Any);
                bind_ast_pattern_locals(pattern, &inferred, out);
            }
            StmtKind::FnDecl(f) if offset >= f.span.start && offset <= f.span.end => {
                for p in &f.params {
                    let pty = if p.name == "self" && p.ty.is_none() {
                        enclosing_self
                            .map(|n| Type::Record {
                                name: n.to_string(),
                                type_args: vec![],
                            })
                            .unwrap_or(Type::Any)
                    } else {
                        p.ty.as_ref().map(type_expr_to_type).unwrap_or(Type::Any)
                    };
                    out.insert(p.name.clone(), (pty, "parameter"));
                }
                collect_scoped_locals_in_stmts(analysis, &f.body, offset, enclosing_self, out);
                return;
            }
            StmtKind::ImplBlock { target, methods, .. }
                if offset >= stmt.span.start && offset <= stmt.span.end =>
            {
                for m in methods {
                    if offset >= m.span.start && offset <= m.span.end {
                        for p in &m.params {
                            let pty = if p.name == "self" && p.ty.is_none() {
                                Type::Record {
                                    name: target.clone(),
                                    type_args: vec![],
                                }
                            } else {
                                p.ty.as_ref().map(type_expr_to_type).unwrap_or(Type::Any)
                            };
                            out.insert(p.name.clone(), (pty, "parameter"));
                        }
                        collect_scoped_locals_in_stmts(analysis, &m.body, offset, Some(target), out);
                        return;
                    }
                }
            }
            StmtKind::If {
                cond,
                then_branch,
                else_branch,
            } if offset >= stmt.span.start && offset <= stmt.span.end => {
                collect_scoped_locals_in_expr(analysis, cond, offset, enclosing_self, out);
                collect_scoped_locals_in_stmts(analysis, then_branch, offset, enclosing_self, out);
                if let Some(eb) = else_branch {
                    collect_scoped_locals_in_stmts(analysis, eb, offset, enclosing_self, out);
                }
                return;
            }
            StmtKind::While { body, .. }
            | StmtKind::Repeat { body, .. }
            | StmtKind::TestBlock { body, .. }
                if offset >= stmt.span.start && offset <= stmt.span.end =>
            {
                collect_scoped_locals_in_stmts(analysis, body, offset, enclosing_self, out);
                return;
            }
            StmtKind::ForEach { var, iterable, body }
                if offset >= stmt.span.start && offset <= stmt.span.end =>
            {
                let elem_ty = match infer_ast_expr_type(analysis, iterable, out) {
                    Some(Type::List(t)) | Some(Type::Set(t)) => *t,
                    Some(Type::Map(k, v)) => Type::Tuple(vec![*k, *v]),
                    Some(Type::String) => Type::Character,
                    _ => Type::Any,
                };
                out.insert(var.clone(), (elem_ty, "loop variable"));
                collect_scoped_locals_in_stmts(analysis, body, offset, enclosing_self, out);
                return;
            }
            StmtKind::ForEachPattern {
                pattern,
                iterable,
                body,
            } if offset >= stmt.span.start && offset <= stmt.span.end => {
                let elem_ty = match infer_ast_expr_type(analysis, iterable, out) {
                    Some(Type::List(t)) | Some(Type::Set(t)) => *t,
                    Some(Type::Map(k, v)) => Type::Tuple(vec![*k, *v]),
                    Some(Type::String) => Type::Character,
                    _ => Type::Any,
                };
                bind_ast_pattern_locals(pattern, &elem_ty, out);
                collect_scoped_locals_in_stmts(analysis, body, offset, enclosing_self, out);
                return;
            }
            StmtKind::ForRange { var, body, .. }
                if offset >= stmt.span.start && offset <= stmt.span.end =>
            {
                out.insert(var.clone(), (Type::Integer, "loop variable"));
                collect_scoped_locals_in_stmts(analysis, body, offset, enclosing_self, out);
                return;
            }
            StmtKind::Yield(e) | StmtKind::Return(Some(e)) | StmtKind::Expr(e)
                if offset >= e.span.start && offset <= e.span.end =>
            {
                collect_scoped_locals_in_expr(analysis, e, offset, enclosing_self, out);
            }
            _ => {}
        }
    }
}

fn collect_scoped_locals_in_expr(
    analysis: &DocumentAnalysis,
    expr: &Expr,
    offset: usize,
    enclosing_self: Option<&str>,
    out: &mut HashMap<String, (Type, &'static str)>,
) {
    match &expr.kind {
        ExprKind::Lambda { params, body, .. }
            if offset >= expr.span.start && offset <= expr.span.end =>
        {
            for p in params {
                let pty = p.ty.as_ref().map(type_expr_to_type).unwrap_or(Type::Any);
                out.insert(p.name.clone(), (pty, "lambda parameter"));
            }
            collect_scoped_locals_in_expr(analysis, body, offset, enclosing_self, out);
        }
        ExprKind::Match { scrutinee, arms }
            if offset >= expr.span.start && offset <= expr.span.end =>
        {
            let scr_ty = infer_ast_expr_type(analysis, scrutinee, out).unwrap_or(Type::Any);
            for arm in arms {
                if offset >= arm.span.start && offset <= arm.span.end.max(arm.body.span.end) {
                    bind_ast_pattern_locals(&arm.pattern, &scr_ty, out);
                    collect_scoped_locals_in_expr(analysis, &arm.body, offset, enclosing_self, out);
                    break;
                }
            }
        }
        ExprKind::Block { stmts, tail }
            if offset >= expr.span.start && offset <= expr.span.end =>
        {
            collect_scoped_locals_in_stmts(analysis, stmts, offset, enclosing_self, out);
            if let Some(t) = tail {
                collect_scoped_locals_in_expr(analysis, t, offset, enclosing_self, out);
            }
        }
        ExprKind::Spawn(stmts) if offset >= expr.span.start && offset <= expr.span.end => {
            collect_scoped_locals_in_stmts(analysis, stmts, offset, enclosing_self, out);
        }
        _ => {}
    }
}

// ---- `textDocument/codeAction` ----

fn ranges_overlap(a: LspRange, b: LspRange) -> bool {
    if a.end.line < b.start.line || b.end.line < a.start.line {
        return false;
    }
    if a.end.line == b.start.line && a.end.character < b.start.character {
        return false;
    }
    if b.end.line == a.start.line && b.end.character < a.start.character {
        return false;
    }
    true
}

fn code_action_with_edit(
    title: &str,
    diag_json: Option<JsonValue>,
    uri: &str,
    edit_range: LspRange,
    new_text: &str,
) -> JsonValue {
    let mut entries = vec![
        ("title", JsonValue::String(title.to_string())),
        ("kind", JsonValue::String("quickfix".to_string())),
        (
            "edit",
            JsonValue::object([(
                "changes",
                JsonValue::object([(
                    uri.to_string(),
                    JsonValue::Array(vec![JsonValue::object([
                        ("range", edit_range.to_json()),
                        ("newText", JsonValue::String(new_text.to_string())),
                    ])]),
                )]),
            )]),
        ),
    ];
    if let Some(d) = diag_json {
        entries.push(("diagnostics", JsonValue::Array(vec![d])));
    }
    JsonValue::object(entries)
}

fn extract_backticked_ident(s: &str) -> Option<String> {
    let start = s.find('`')? + 1;
    let rest = &s[start..];
    let end = rest.find('`')?;
    let inner = rest[..end].trim();
    if inner.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') && !inner.is_empty() {
        Some(inner.to_string())
    } else {
        None
    }
}

fn find_var_decl_span(stmts: &[Stmt], target: &str) -> Option<syla_diagnostics::Span> {
    for stmt in stmts {
        match &stmt.kind {
            StmtKind::VarDecl { name, mutable, .. } if name == target && !*mutable => {
                return Some(stmt.span);
            }
            StmtKind::FnDecl(f) => {
                if let Some(sp) = find_var_decl_span(&f.body, target) {
                    return Some(sp);
                }
            }
            StmtKind::ImplBlock { methods, .. } => {
                for m in methods {
                    if let Some(sp) = find_var_decl_span(&m.body, target) {
                        return Some(sp);
                    }
                }
            }
            StmtKind::If {
                then_branch,
                else_branch,
                ..
            } => {
                if let Some(sp) = find_var_decl_span(then_branch, target) {
                    return Some(sp);
                }
                if let Some(eb) = else_branch
                    && let Some(sp) = find_var_decl_span(eb, target) {
                        return Some(sp);
                    }
            }
            StmtKind::While { body, .. }
            | StmtKind::Repeat { body, .. }
            | StmtKind::ForEach { body, .. }
            | StmtKind::ForEachPattern { body, .. }
            | StmtKind::ForRange { body, .. }
            | StmtKind::TestBlock { body, .. } => {
                if let Some(sp) = find_var_decl_span(body, target) {
                    return Some(sp);
                }
            }
            _ => {}
        }
    }
    None
}

fn insert_mutable_position(analysis: &DocumentAnalysis, var_name: &str) -> Option<LspPosition> {
    let decl_span = find_var_decl_span(&analysis.primary_ast.statements, var_name)?;
    for tok in &analysis.primary_tokens {
        if tok.span.start >= decl_span.start
            && tok.span.end <= decl_span.end
            && matches!(&tok.kind, TokenKind::Ident(id) if id == var_name)
        {
            return Some(
                analysis
                    .line_index
                    .offset_to_position(&analysis.text, tok.span.start),
            );
        }
    }
    None
}

fn find_capability_insert_pos(analysis: &DocumentAnalysis) -> LspPosition {
    for stmt in &analysis.primary_ast.statements {
        if matches!(stmt.kind, StmtKind::EditionDecl(_)) {
            let line = analysis
                .line_index
                .offset_to_position(&analysis.text, stmt.span.end)
                .line;
            return LspPosition {
                line: line + 1,
                character: 0,
            };
        }
    }
    LspPosition {
        line: 0,
        character: 0,
    }
}

fn build_actions_for_diag(
    analysis: &DocumentAnalysis,
    diag: &Diagnostic,
) -> Vec<JsonValue> {
    let mut actions = Vec::new();
    let diag_range = analysis
        .line_index
        .span_to_range(&analysis.text, diag.span.start, diag.span.end);

    match diag.code.as_str() {
        "E0101" => {
            // Insert missing `.` at end of statement
            let insert_offset = diag.span.end.min(analysis.text.len());
            let mut line_end = insert_offset;
            for (idx, b) in analysis.text.as_bytes()[insert_offset..].iter().enumerate() {
                if *b == b'\n' || *b == b'\r' {
                    line_end = insert_offset + idx;
                    break;
                }
                line_end = insert_offset + idx + 1;
            }
            let pos = analysis
                .line_index
                .offset_to_position(&analysis.text, line_end);
            actions.push(code_action_with_edit(
                "Insert missing `.` statement terminator",
                None,
                &analysis.uri,
                LspRange {
                    start: pos,
                    end: pos,
                },
                ".",
            ));
        }
        "E0205" | "E0303" => {
            if let Some(var_name) = extract_backticked_ident(&diag.message)
                .or_else(|| diag.help.as_deref().and_then(extract_backticked_ident))
                && let Some(pos) = insert_mutable_position(analysis, &var_name) {
                    actions.push(code_action_with_edit(
                        &format!("Make `{}` mutable (`mutable {}`)", var_name, var_name),
                        None,
                        &analysis.uri,
                        LspRange {
                            start: pos,
                            end: pos,
                        },
                        "mutable ",
                    ));
                }
        }
        "E0301" => {
            // Suggest `Borrow` or `Clone` at the move location recorded in label (if in primary file)
            if let Some(var_name) = extract_backticked_ident(&diag.message) {
                for label in &diag.labels {
                    if label.span.file_id == analysis.primary_fid {
                        let move_range = analysis.line_index.span_to_range(
                            &analysis.text,
                            label.span.start,
                            label.span.end,
                        );
                        actions.push(code_action_with_edit(
                            &format!("Clone `{}` at move site (`Clone {}`)", var_name, var_name),
                            None,
                            &analysis.uri,
                            LspRange {
                                start: move_range.start,
                                end: move_range.start,
                            },
                            "Clone ",
                        ));
                        actions.push(code_action_with_edit(
                            &format!("Borrow `{}` at move site (`Borrow {}`)", var_name, var_name),
                            None,
                            &analysis.uri,
                            LspRange {
                                start: move_range.start,
                                end: move_range.start,
                            },
                            "Borrow ",
                        ));
                        break;
                    }
                }
            }
        }
        "E0401" => {
            // Parse capability name from help `Require capability <Cap>.` or message
            let cap_name = diag
                .help
                .as_deref()
                .and_then(|h| {
                    let marker = "Require capability ";
                    let idx = h.find(marker)?;
                    let rest = &h[idx + marker.len()..];
                    let end = rest.find(|c: char| !c.is_ascii_alphanumeric() && c != '_')?;
                    Capability::from_name(&rest[..end]).map(|c| c.canonical_name().to_string())
                })
                .or_else(|| {
                    Capability::from_name(extract_backticked_ident(&diag.message).as_deref()?)
                        .map(|c| c.canonical_name().to_string())
                });
            if let Some(cap) = cap_name {
                let ins_pos = find_capability_insert_pos(analysis);
                actions.push(code_action_with_edit(
                    &format!("Add `Require capability {}.`", cap),
                    None,
                    &analysis.uri,
                    LspRange {
                        start: ins_pos,
                        end: ins_pos,
                    },
                    &format!("Require capability {}.\n", cap),
                ));
            }
        }
        _ => {
            if let Some(ref help) = diag.help
                && help.contains("to_string(") {
                    actions.push(code_action_with_edit(
                        &format!("[{}] {}", diag.code, help),
                        None,
                        &analysis.uri,
                        diag_range,
                        safe_slice(&analysis.text, diag.span.start, diag.span.end),
                    ));
                }
        }
    }

    actions
}

/// Computes `textDocument/codeAction` quick-fixes for diagnostics intersecting `range`.
pub fn compute_code_actions(analysis: &DocumentAnalysis, range: LspRange) -> Vec<JsonValue> {
    let mut actions = Vec::new();
    for diag in &analysis.diagnostics {
        if diag.span.file_id != analysis.primary_fid {
            continue;
        }
        let diag_range = analysis
            .line_index
            .span_to_range(&analysis.text, diag.span.start, diag.span.end);
        if ranges_overlap(diag_range, range) || diag_range.start.line == range.start.line {
            actions.extend(build_actions_for_diag(analysis, diag));
        }
    }
    actions
}

// ---- `textDocument/rename` ----

fn is_valid_syla_ident(name: &str) -> bool {
    let mut chars = name.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    if !(first.is_ascii_alphabetic() || first == '_') {
        return false;
    }
    if !chars.all(|c| c.is_ascii_alphanumeric() || c == '_') {
        return false;
    }
    // Reject tokens that lex as keywords rather than Ident
    let (toks, _) = tokenize(syla_diagnostics::FileId(0), name);
    toks.iter()
        .any(|t| matches!(&t.kind, TokenKind::Ident(s) if s == name))
}

fn find_enclosing_fn_body_span(stmts: &[Stmt], offset: usize) -> Option<(usize, usize)> {
    for stmt in stmts {
        match &stmt.kind {
            StmtKind::FnDecl(_) if offset >= stmt.span.start && offset <= stmt.span.end => {
                return Some((stmt.span.start, stmt.span.end));
            }
            StmtKind::ImplBlock { methods, .. }
                if offset >= stmt.span.start && offset <= stmt.span.end =>
            {
                for m in methods {
                    if offset >= m.span.start && offset <= m.span.end {
                        return Some((m.span.start, m.span.end));
                    }
                }
            }
            StmtKind::TestBlock { .. } if offset >= stmt.span.start && offset <= stmt.span.end => {
                return Some((stmt.span.start, stmt.span.end));
            }
            _ => {}
        }
    }
    None
}

fn is_member_dot_token(tokens: &[Token], idx: usize) -> bool {
    if idx == 0 {
        return false;
    }
    let mut prev = idx - 1;
    while prev > 0 && matches!(tokens[prev].kind, TokenKind::Newline) {
        prev -= 1;
    }
    matches!(tokens[prev].kind, TokenKind::Dot)
}

fn is_top_level_decl(analysis: &DocumentAnalysis, name: &str) -> bool {
    analysis.index.top_level_by_name.contains_key(name)
        || analysis.index.types_by_name.contains_key(name)
        || matches_top_level_ast(&analysis.primary_ast.statements, name)
}

fn matches_top_level_ast(stmts: &[Stmt], name: &str) -> bool {
    stmts.iter().any(|s| match &s.kind {
        StmtKind::FnDecl(f) => f.name == name,
        StmtKind::RecordDecl { name: n, .. } | StmtKind::ChoiceDecl { name: n, .. } => n == name,
        StmtKind::VarDecl { name: n, .. } | StmtKind::ConstDecl { name: n, .. } => n == name,
        _ => false,
    })
}

fn _uses_expr_kind(_k: &ExprKind) {}

fn collect_symbol_locations(
    analysis: &DocumentAnalysis,
    open_docs: &HashMap<String, OpenDocument>,
    pos: LspPosition,
    include_declaration: bool,
) -> Option<(String, Vec<(String, LspRange)>)> {
    let offset = analysis
        .line_index
        .position_to_offset(&analysis.text, pos);
    let tok = find_token_at_offset(&analysis.primary_tokens, offset)?;
    let sym_name = match &tok.kind {
        TokenKind::Ident(s) => s.clone(),
        _ => return None,
    };

    let def_loc = compute_definition(analysis, pos);
    let def_in_primary = def_loc
        .as_ref()
        .map(|l| l.uri == analysis.uri)
        .unwrap_or(true);
    let def_offset = def_loc
        .as_ref()
        .filter(|l| l.uri == analysis.uri)
        .map(|l| {
            analysis
                .line_index
                .position_to_offset(&analysis.text, l.range.start)
        })
        .unwrap_or(offset);

    let local_scope_span = if def_in_primary && !is_top_level_decl(analysis, &sym_name) {
        find_enclosing_fn_body_span(&analysis.primary_ast.statements, def_offset)
    } else {
        None
    };

    let mut hits: Vec<(String, LspRange)> = Vec::new();
    let is_decl_loc = |uri: &str, r: &LspRange| -> bool {
        if include_declaration {
            return false;
        }
        def_loc
            .as_ref()
            .is_some_and(|dl| dl.uri == uri && dl.range == *r)
    };

    // Primary document matches
    for (idx, t) in analysis.primary_tokens.iter().enumerate() {
        if let TokenKind::Ident(ref s) = t.kind {
            if s != &sym_name || is_member_dot_token(&analysis.primary_tokens, idx) {
                continue;
            }
            if let Some((s_start, s_end)) = local_scope_span
                && (t.span.start < s_start || t.span.end > s_end)
            {
                continue;
            }
            let r = analysis
                .line_index
                .span_to_range(&analysis.text, t.span.start, t.span.end);
            if !is_decl_loc(&analysis.uri, &r) {
                hits.push((analysis.uri.clone(), r));
            }
        }
    }

    // Cross-file matches across imported modules & open documents
    if local_scope_span.is_none() {
        let mut scanned_uris = HashSet::new();
        scanned_uris.insert(analysis.uri.clone());
        for mu in &analysis.module_units {
            scanned_uris.insert(mu.uri.clone());
            if let Some(txt) = analysis.file_texts.get(&mu.fid) {
                let li = analysis
                    .file_line_indices
                    .get(&mu.fid)
                    .cloned()
                    .unwrap_or_else(|| LineIndex::new(txt));
                for (idx, t) in mu.tokens.iter().enumerate() {
                    if let TokenKind::Ident(ref s) = t.kind
                        && s == &sym_name
                        && !is_member_dot_token(&mu.tokens, idx)
                    {
                        let r = li.span_to_range(txt, t.span.start, t.span.end);
                        if !is_decl_loc(&mu.uri, &r) {
                            hits.push((mu.uri.clone(), r));
                        }
                    }
                }
            }
        }
        if let Some(ref loc) = def_loc {
            for (doc_uri, doc) in open_docs {
                if scanned_uris.contains(doc_uri) {
                    continue;
                }
                let (toks, _) = tokenize(syla_diagnostics::FileId(0), &doc.text);
                if doc_uri == &loc.uri {
                    let li = LineIndex::new(&doc.text);
                    for (idx, t) in toks.iter().enumerate() {
                        if let TokenKind::Ident(ref s) = t.kind
                            && s == &sym_name
                            && !is_member_dot_token(&toks, idx)
                        {
                            let r = li.span_to_range(&doc.text, t.span.start, t.span.end);
                            if !is_decl_loc(doc_uri, &r) {
                                hits.push((doc_uri.clone(), r));
                            }
                        }
                    }
                }
            }
        }
    }

    let _ = parse;
    Some((sym_name, hits))
}

fn find_ident_selection_range(
    analysis: &DocumentAnalysis,
    outer_span: syla_diagnostics::Span,
    name: &str,
) -> LspRange {
    let outer_range = analysis
        .line_index
        .span_to_range(&analysis.text, outer_span.start, outer_span.end);
    for tok in &analysis.primary_tokens {
        if tok.span.start >= outer_span.start
            && tok.span.end <= outer_span.end
            && matches!(&tok.kind, TokenKind::Ident(id) if id == name)
        {
            return analysis
                .line_index
                .span_to_range(&analysis.text, tok.span.start, tok.span.end);
        }
    }
    outer_range
}

fn doc_symbol_json(
    name: String,
    detail: Option<String>,
    kind: i64,
    range: LspRange,
    selection_range: LspRange,
    children: Vec<JsonValue>,
) -> JsonValue {
    let mut fields = vec![
        ("name", JsonValue::String(name)),
        ("kind", JsonValue::Int(kind)),
        ("range", range.to_json()),
        ("selectionRange", selection_range.to_json()),
    ];
    if let Some(d) = detail {
        fields.push(("detail", JsonValue::String(d)));
    }
    if !children.is_empty() {
        fields.push(("children", JsonValue::Array(children)));
    }
    JsonValue::object(fields)
}

/// Computes `textDocument/documentSymbol` hierarchy from the document AST & analysis.
pub fn compute_document_symbols(analysis: &DocumentAnalysis) -> JsonValue {
    let mut symbols = Vec::new();
    for stmt in &analysis.primary_ast.statements {
        let range = analysis
            .line_index
            .span_to_range(&analysis.text, stmt.span.start, stmt.span.end);
        let vis_tag = match stmt.visibility {
            syla_ast::Visibility::Public => "public ",
            syla_ast::Visibility::Private => "private ",
            syla_ast::Visibility::Default => "",
        };
        match &stmt.kind {
            StmtKind::FnDecl(f) => {
                let sel = find_ident_selection_range(analysis, f.span, &f.name);
                symbols.push(doc_symbol_json(
                    f.name.clone(),
                    Some(format!("{}fn({})", vis_tag, f.params.len())),
                    12,
                    range,
                    sel,
                    Vec::new(),
                ));
            }
            StmtKind::ExternFn { name, abi, .. } => {
                let sel = find_ident_selection_range(analysis, stmt.span, name);
                symbols.push(doc_symbol_json(
                    name.clone(),
                    Some(format!("extern \"{}\"", abi)),
                    12,
                    range,
                    sel,
                    Vec::new(),
                ));
            }
            StmtKind::RecordDecl { name, fields, .. } => {
                let sel = find_ident_selection_range(analysis, stmt.span, name);
                let children = fields
                    .iter()
                    .map(|f| {
                        let fr = analysis
                            .line_index
                            .span_to_range(&analysis.text, f.span.start, f.span.end);
                        let fsel = find_ident_selection_range(analysis, f.span, &f.name);
                        doc_symbol_json(f.name.clone(), None, 8, fr, fsel, Vec::new())
                    })
                    .collect();
                symbols.push(doc_symbol_json(
                    name.clone(),
                    Some(format!("{}record", vis_tag)),
                    23,
                    range,
                    sel,
                    children,
                ));
            }
            StmtKind::ChoiceDecl { name, variants, .. } => {
                let sel = find_ident_selection_range(analysis, stmt.span, name);
                let children = variants
                    .iter()
                    .map(|v| {
                        let vr = analysis
                            .line_index
                            .span_to_range(&analysis.text, v.span.start, v.span.end);
                        let vsel = find_ident_selection_range(analysis, v.span, &v.name);
                        doc_symbol_json(v.name.clone(), None, 22, vr, vsel, Vec::new())
                    })
                    .collect();
                symbols.push(doc_symbol_json(
                    name.clone(),
                    Some(format!("{}choice", vis_tag)),
                    10,
                    range,
                    sel,
                    children,
                ));
            }
            StmtKind::TraitDecl { name, methods, .. } => {
                let sel = find_ident_selection_range(analysis, stmt.span, name);
                let children = methods
                    .iter()
                    .map(|m| {
                        let mr = analysis
                            .line_index
                            .span_to_range(&analysis.text, m.span.start, m.span.end);
                        let msel = find_ident_selection_range(analysis, m.span, &m.name);
                        doc_symbol_json(m.name.clone(), None, 6, mr, msel, Vec::new())
                    })
                    .collect();
                symbols.push(doc_symbol_json(
                    name.clone(),
                    Some(format!("{}trait", vis_tag)),
                    11,
                    range,
                    sel,
                    children,
                ));
            }
            StmtKind::ImplBlock {
                trait_name,
                target,
                methods,
                ..
            } => {
                let label = match trait_name {
                    Some(tr) => format!("impl {} for {}", tr, target),
                    None => format!("impl {}", target),
                };
                let sel = find_ident_selection_range(analysis, stmt.span, target);
                let children = methods
                    .iter()
                    .map(|m| {
                        let mr = analysis
                            .line_index
                            .span_to_range(&analysis.text, m.span.start, m.span.end);
                        let msel = find_ident_selection_range(analysis, m.span, &m.name);
                        doc_symbol_json(m.name.clone(), None, 6, mr, msel, Vec::new())
                    })
                    .collect();
                symbols.push(doc_symbol_json(label, None, 5, range, sel, children));
            }
            StmtKind::ConstDecl { name, .. } => {
                let sel = find_ident_selection_range(analysis, stmt.span, name);
                symbols.push(doc_symbol_json(
                    name.clone(),
                    Some(format!("{}constant", vis_tag)),
                    14,
                    range,
                    sel,
                    Vec::new(),
                ));
            }
            StmtKind::VarDecl { name, .. } => {
                let sel = find_ident_selection_range(analysis, stmt.span, name);
                symbols.push(doc_symbol_json(
                    name.clone(),
                    if vis_tag.is_empty() { None } else { Some(vis_tag.trim().to_string()) },
                    13,
                    range,
                    sel,
                    Vec::new(),
                ));
            }
            StmtKind::TestBlock { name, .. } => {
                symbols.push(doc_symbol_json(
                    format!("Test \"{}\"", name),
                    None,
                    12,
                    range,
                    range,
                    Vec::new(),
                ));
            }
            _ => {}
        }
    }
    JsonValue::Array(symbols)
}

/// Computes `textDocument/references` Location array for the symbol at `pos`.
pub fn compute_references(
    analysis: &DocumentAnalysis,
    open_docs: &HashMap<String, OpenDocument>,
    pos: LspPosition,
    include_declaration: bool,
) -> JsonValue {
    let Some((_, hits)) = collect_symbol_locations(analysis, open_docs, pos, include_declaration)
    else {
        return JsonValue::Array(Vec::new());
    };
    let locs = hits
        .into_iter()
        .map(|(uri, range)| {
            JsonValue::object([
                ("uri", JsonValue::String(uri)),
                ("range", range.to_json()),
            ])
        })
        .collect();
    JsonValue::Array(locs)
}

/// Computes a `WorkspaceEdit` for `textDocument/rename`.
pub fn compute_rename(
    analysis: &DocumentAnalysis,
    open_docs: &HashMap<String, OpenDocument>,
    pos: LspPosition,
    new_name: &str,
) -> Result<JsonValue, (i64, String)> {
    if !is_valid_syla_ident(new_name) {
        return Err((
            -32602,
            format!("Invalid SYLA identifier `{}` for rename", new_name),
        ));
    }

    let Some((_, hits)) = collect_symbol_locations(analysis, open_docs, pos, true) else {
        return Ok(JsonValue::Null);
    };
    let mut changes: HashMap<String, Vec<JsonValue>> = HashMap::new();
    for (uri, range) in hits {
        changes.entry(uri).or_default().push(JsonValue::object([
            ("range", range.to_json()),
            ("newText", JsonValue::String(new_name.to_string())),
        ]));
    }

    let _ = path_to_uri;
    if changes.is_empty() {
        return Ok(JsonValue::Null);
    }

    let change_entries: Vec<(String, JsonValue)> = changes
        .into_iter()
        .map(|(u, edits)| (u, JsonValue::Array(edits)))
        .collect();
    Ok(JsonValue::object([("changes", JsonValue::object(change_entries))]))
}
