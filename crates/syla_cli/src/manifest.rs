//! Pure-std `syla.toml` project manifest parser, upward discovery, and `syla init` scaffolding.

use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use syla_stdlib::RuntimePolicy;
use syla_types::Capability;

pub const SUPPORTED_EDITION: &str = "2026";
pub const MANIFEST_FILE_NAME: &str = "syla.toml";
/// Pre-migration project manifest name, read-only compatibility (SYLA-IDENTITY-001 §13).
/// A project that still uses it loads with a deprecation warning; `syla init` and
/// `syla pkg lock` only ever write the canonical name.
pub const LEGACY_MANIFEST_FILE_NAME: &str = "syle.toml";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackageConfig {
    pub name: String,
    pub version: String,
    pub edition: String,
    pub entry: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CapabilitiesConfig {
    /// If `Some`, only these capabilities (plus implicit `Console` unless denied) may be declared/used.
    pub allow: Option<Vec<Capability>>,
    /// Capabilities explicitly denied statically and at runtime (overrides `allow`).
    pub deny: Vec<Capability>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DependencySpec {
    pub name: String,
    pub path: String,
    pub version: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SylaManifest {
    pub root_dir: PathBuf,
    pub manifest_path: PathBuf,
    pub package: PackageConfig,
    pub raw_module_paths: Vec<String>,
    pub module_paths: Vec<PathBuf>,
    pub capabilities: CapabilitiesConfig,
    pub dependencies: BTreeMap<String, DependencySpec>,
}

fn warn_legacy_manifest(path: &Path) {
    eprintln!(
        "warning: `{}` uses the deprecated `{}` project manifest name; rename it to `{}`.",
        path.display(),
        LEGACY_MANIFEST_FILE_NAME,
        MANIFEST_FILE_NAME
    );
}

impl SylaManifest {
    /// Discovers `syla.toml` by walking upward from `start_path` (file or directory).
    ///
    /// At each directory the canonical `syla.toml` wins; the legacy `syle.toml`
    /// is accepted only when the canonical file is absent, and using it emits a
    /// deprecation warning. Renaming is a one-line change for the project.
    pub fn discover(start_path: &Path) -> Result<Option<Self>, String> {
        let abs = make_absolute(start_path);
        let mut cursor = if abs.is_file() {
            abs.parent().map(Path::to_path_buf)
        } else if abs.is_dir() {
            Some(abs)
        } else {
            // File may not exist yet or be relative to a parent; start from parent if possible.
            abs.parent().map(Path::to_path_buf).or(Some(abs))
        };

        while let Some(dir) = cursor {
            let candidate = dir.join(MANIFEST_FILE_NAME);
            if candidate.is_file() {
                let manifest = Self::from_file(&candidate)?;
                return Ok(Some(manifest));
            }
            let legacy = dir.join(LEGACY_MANIFEST_FILE_NAME);
            if legacy.is_file() {
                warn_legacy_manifest(&legacy);
                let manifest = Self::from_file(&legacy)?;
                return Ok(Some(manifest));
            }
            cursor = dir.parent().map(Path::to_path_buf);
        }
        Ok(None)
    }

    /// Reads and parses a `syla.toml` file from disk.
    pub fn from_file(manifest_path: &Path) -> Result<Self, String> {
        if manifest_path.file_name().and_then(|n| n.to_str()) == Some(LEGACY_MANIFEST_FILE_NAME) {
            warn_legacy_manifest(manifest_path);
        }
        let content = fs::read_to_string(manifest_path)
            .map_err(|e| format!("Failed to read `{}`: {}", manifest_path.display(), e))?;
        let root_dir = manifest_path
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| PathBuf::from("."));
        Self::parse(&content, &root_dir, manifest_path)
    }

    /// Parses `syla.toml` source text for the given project `root_dir`.
    pub fn parse(src: &str, root_dir: &Path, manifest_path: &Path) -> Result<Self, String> {
        let default_name = root_dir
            .file_name()
            .and_then(|s| s.to_str())
            .filter(|s| !s.is_empty())
            .unwrap_or("syla_app")
            .to_string();

        let mut package = PackageConfig {
            name: default_name,
            version: "0.1.0".to_string(),
            edition: SUPPORTED_EDITION.to_string(),
            entry: "src/main.syla".to_string(),
        };
        let mut raw_module_paths: Option<Vec<String>> = None;
        let mut capabilities = CapabilitiesConfig::default();
        let mut dependencies: BTreeMap<String, DependencySpec> = BTreeMap::new();

        let items = tokenize_toml_entries(src)?;
        let mut section = String::new();

        for item in items {
            match item {
                TomlItem::Section(name) => {
                    section = name;
                }
                TomlItem::KeyValue { line, key, value } => {
                    match (section.as_str(), key.as_str()) {
                        ("package", "name") => {
                            let s = value.into_string(line, &key)?;
                            if s.trim().is_empty() {
                                return Err(format!(
                                    "`{}` line {}: `[package].name` cannot be empty.",
                                    manifest_path.display(),
                                    line
                                ));
                            }
                            package.name = s;
                        }
                        ("package", "version") => {
                            package.version = value.into_string(line, &key)?;
                        }
                        ("package", "edition") => {
                            let ed = value.into_edition_string(line, &key)?;
                            if ed != SUPPORTED_EDITION {
                                return Err(format!(
                                    "`{}` line {}: Unsupported edition `{}` (supported editions: {}).",
                                    manifest_path.display(),
                                    line,
                                    ed,
                                    SUPPORTED_EDITION
                                ));
                            }
                            package.edition = ed;
                        }
                        ("package", "entry") => {
                            let entry = value.into_string(line, &key)?;
                            if entry.trim().is_empty() {
                                return Err(format!(
                                    "`{}` line {}: `[package].entry` cannot be empty.",
                                    manifest_path.display(),
                                    line
                                ));
                            }
                            package.entry = entry;
                        }
                        ("paths", "module_paths")
                        | ("paths", "paths")
                        | ("paths", "search_paths")
                        | ("", "module_paths")
                        | ("package", "module_paths") => {
                            raw_module_paths = Some(value.into_string_array(line, &key)?);
                        }
                        ("capabilities", "allow") => {
                            let names = value.into_string_array(line, &key)?;
                            capabilities.allow = Some(parse_capabilities(
                                &names,
                                manifest_path,
                                line,
                                "allow",
                            )?);
                        }
                        ("capabilities", "deny") => {
                            let names = value.into_string_array(line, &key)?;
                            capabilities.deny =
                                parse_capabilities(&names, manifest_path, line, "deny")?;
                        }
                        // Allow benign package metadata keys (`description`, `authors`, `license`).
                        ("package", "description" | "license" | "authors") => {}
                        ("dependencies", dep_name) => {
                            let spec = match value {
                                TomlValue::Str(path) => DependencySpec {
                                    name: dep_name.to_string(),
                                    path,
                                    version: None,
                                },
                                TomlValue::InlineTable(mut tbl) => {
                                    let Some(path) = tbl.remove("path") else {
                                        return Err(format!(
                                            "`{}` line {}: Dependency `{}` must specify `path = \"...\"`.",
                                            manifest_path.display(),
                                            line,
                                            dep_name
                                        ));
                                    };
                                    let version = tbl.remove("version");
                                    if let Some((unknown, _)) = tbl.into_iter().next() {
                                        return Err(format!(
                                            "`{}` line {}: Unsupported dependency attribute `{}` for `{}`.",
                                            manifest_path.display(),
                                            line,
                                            unknown,
                                            dep_name
                                        ));
                                    }
                                    DependencySpec {
                                        name: dep_name.to_string(),
                                        path,
                                        version,
                                    }
                                }
                                _ => {
                                    return Err(format!(
                                        "`{}` line {}: Dependency `{}` must be a path string or `{{ path = \"...\" }}` inline table.",
                                        manifest_path.display(),
                                        line,
                                        dep_name
                                    ));
                                }
                            };
                            dependencies.insert(dep_name.to_string(), spec);
                        }
                        (sec, k) => {
                            let qualified = if sec.is_empty() {
                                k.to_string()
                            } else {
                                format!("[{}].{}", sec, k)
                            };
                            return Err(format!(
                                "`{}` line {}: Unknown manifest key `{}`.",
                                manifest_path.display(),
                                line,
                                qualified
                            ));
                        }
                    }
                }
            }
        }

        let raw_paths = raw_module_paths.unwrap_or_else(|| vec!["src".to_string()]);
        let module_paths = raw_paths
            .iter()
            .map(|p| resolve_manifest_subpath(root_dir, p))
            .collect();

        Ok(Self {
            root_dir: root_dir.to_path_buf(),
            manifest_path: manifest_path.to_path_buf(),
            package,
            raw_module_paths: raw_paths,
            module_paths,
            capabilities,
            dependencies,
        })
    }

    /// Returns the resolved path to `[package].entry` relative to `root_dir`.
    pub fn entry_path(&self) -> PathBuf {
        resolve_manifest_subpath(&self.root_dir, &self.package.entry)
    }

    /// Checks whether a capability is permitted by `[capabilities]` allow/deny lists.
    /// Returns `Ok(())` if permitted, or `Err((error_code, title, message))` if blocked.
    pub fn check_capability(
        &self,
        cap: Capability,
        explicitly_requested: bool,
    ) -> Result<(), (&'static str, &'static str, String)> {
        if self.capabilities.deny.contains(&cap) {
            return Err((
                "E0403",
                "Capability denied by project manifest",
                format!(
                    "Capability `{}` is explicitly denied by `[capabilities].deny` in `{}`.",
                    cap.canonical_name(),
                    self.manifest_path.display()
                ),
            ));
        }
        if let Some(allow) = &self.capabilities.allow {
            // `Console` is granted implicitly unless explicitly declared or denied.
            if (explicitly_requested || cap != Capability::Console) && !allow.contains(&cap) {
                return Err((
                    "E0401",
                    "Capability not permitted by project manifest",
                    format!(
                        "Capability `{}` is not listed in `[capabilities].allow` in `{}`.",
                        cap.canonical_name(),
                        self.manifest_path.display()
                    ),
                ));
            }
        }
        Ok(())
    }

    /// Applies manifest `[capabilities]` allow/deny restrictions onto a [`RuntimePolicy`].
    pub fn apply_to_runtime_policy(&self, policy: &mut RuntimePolicy) {
        for &cap in &self.capabilities.deny {
            policy.denied.insert(cap);
            policy.allowed.remove(&cap);
        }
        if let Some(allow) = &self.capabilities.allow {
            for cap in all_capabilities() {
                if cap != Capability::Console && !allow.contains(&cap) {
                    policy.denied.insert(cap);
                    policy.allowed.remove(&cap);
                }
            }
            for &cap in allow {
                if !self.capabilities.deny.contains(&cap) && !policy.denied.contains(&cap) {
                    policy.allowed.insert(cap);
                }
            }
        }
    }
}

/// Scaffolds a new SYLA project directory containing `syla.toml`, `src/main.syla`,
/// `tests/basic_test.syla`, and `.gitignore`.
pub fn scaffold_project(target: &str) -> Result<PathBuf, String> {
    let trimmed = target.trim();
    if trimmed.is_empty() {
        return Err("Project name cannot be empty. Usage: syla init <name>".to_string());
    }

    let project_dir = PathBuf::from(trimmed);
    let abs_dir = make_absolute(&project_dir);
    let pkg_name = abs_dir
        .file_name()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("syla_app")
        .to_string();

    let manifest_path = project_dir.join(MANIFEST_FILE_NAME);
    if manifest_path.exists() {
        return Err(format!(
            "Cannot initialize project: `{}` already exists.",
            manifest_path.display()
        ));
    }

    let src_dir = project_dir.join("src");
    let tests_dir = project_dir.join("tests");
    fs::create_dir_all(&src_dir)
        .map_err(|e| format!("Failed to create `{}`: {}", src_dir.display(), e))?;
    fs::create_dir_all(&tests_dir)
        .map_err(|e| format!("Failed to create `{}`: {}", tests_dir.display(), e))?;

    let manifest_content = format!(
        "[package]\n\
         name = {:?}\n\
         version = \"0.1.0\"\n\
         edition = {:?}\n\
         entry = \"src/main.syla\"\n\
         \n\
         [paths]\n\
         module_paths = [\"src\"]\n\
         \n\
         [capabilities]\n\
         allow = [\"Console\"]\n\
         deny = []\n",
        pkg_name, SUPPORTED_EDITION
    );
    fs::write(&manifest_path, manifest_content)
        .map_err(|e| format!("Failed to write `{}`: {}", manifest_path.display(), e))?;

    let main_syla = "Edition 2026.\n\n\
        Define function greet(target: String) returning String:\n\
        \x20\x20\x20\x20Return \"Hello, \" + target + \"!\".\n\
        End.\n\n\
        Let message be greet(\"SYLA\").\n\
        Yield message.\n";
    let main_path = src_dir.join("main.syla");
    if !main_path.exists() {
        fs::write(&main_path, main_syla)
            .map_err(|e| format!("Failed to write `{}`: {}", main_path.display(), e))?;
    }

    let test_syla = "Edition 2026.\n\n\
        Test \"basic arithmetic and assertions\":\n\
        \x20\x20\x20\x20Let a be 20.\n\
        \x20\x20\x20\x20Let b be 22.\n\
        \x20\x20\x20\x20Calculate total as a plus b.\n\
        \x20\x20\x20\x20Assert total equals 42.\n\
        End.\n";
    let test_path = tests_dir.join("basic_test.syla");
    if !test_path.exists() {
        fs::write(&test_path, test_syla)
            .map_err(|e| format!("Failed to write `{}`: {}", test_path.display(), e))?;
    }

    let gitignore = "/target/\n*.exe\n*.wasm\n*.wat\n*.out\n";
    let gitignore_path = project_dir.join(".gitignore");
    if !gitignore_path.exists() {
        fs::write(&gitignore_path, gitignore)
            .map_err(|e| format!("Failed to write `{}`: {}", gitignore_path.display(), e))?;
    }

    Ok(project_dir)
}

pub fn make_absolute(path: &Path) -> PathBuf {
    let joined = if path.is_absolute() {
        path.to_path_buf()
    } else if let Ok(cwd) = std::env::current_dir() {
        cwd.join(path)
    } else {
        path.to_path_buf()
    };
    fs::canonicalize(&joined).unwrap_or(joined)
}

fn resolve_manifest_subpath(root_dir: &Path, sub: &str) -> PathBuf {
    let raw = Path::new(sub);
    if raw.is_absolute() {
        return raw.to_path_buf();
    }
    let mut out = root_dir.to_path_buf();
    for seg in sub.split(['/', '\\']) {
        if !seg.is_empty() && seg != "." {
            out.push(seg);
        }
    }
    out
}

fn all_capabilities() -> [Capability; 9] {
    [
        Capability::Console,
        Capability::FileRead,
        Capability::FileWrite,
        Capability::Network,
        Capability::SystemEnv,
        Capability::Process,
        Capability::Time,
        Capability::Concurrency,
        Capability::Ffi,
    ]
}

fn parse_capabilities(
    names: &[String],
    manifest_path: &Path,
    line: usize,
    field: &str,
) -> Result<Vec<Capability>, String> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for name in names {
        let cap = Capability::from_name(name.trim()).ok_or_else(|| {
            format!(
                "`{}` line {}: Unknown capability `{}` in `[capabilities].{}`.",
                manifest_path.display(),
                line,
                name,
                field
            )
        })?;
        if seen.insert(cap) {
            out.push(cap);
        }
    }
    Ok(out)
}

#[derive(Debug)]
enum TomlItem {
    Section(String),
    KeyValue {
        line: usize,
        key: String,
        value: TomlValue,
    },
}

#[derive(Debug)]
enum TomlValue {
    Str(String),
    Bare(String),
    Array(Vec<String>),
    InlineTable(BTreeMap<String, String>),
}

impl TomlValue {
    fn into_string(self, line: usize, key: &str) -> Result<String, String> {
        match self {
            TomlValue::Str(s) => Ok(s),
            _ => Err(format!("Line {}: Expected string value for `{}`.", line, key)),
        }
    }

    fn into_edition_string(self, line: usize, key: &str) -> Result<String, String> {
        match self {
            TomlValue::Str(s) => Ok(s),
            TomlValue::Bare(b) if b.chars().all(|c| c.is_ascii_digit()) => Ok(b),
            _ => Err(format!("Line {}: Expected edition string or year for `{}`.", line, key)),
        }
    }

    fn into_string_array(self, line: usize, key: &str) -> Result<Vec<String>, String> {
        match self {
            TomlValue::Array(items) => Ok(items),
            _ => Err(format!("Line {}: Expected string array `[...]` for `{}`.", line, key)),
        }
    }
}

fn tokenize_toml_entries(src: &str) -> Result<Vec<TomlItem>, String> {
    let mut items = Vec::new();
    let lines: Vec<&str> = src.lines().collect();
    let mut idx = 0usize;

    while idx < lines.len() {
        let line_num = idx + 1;
        let stripped = strip_toml_comment(lines[idx]).trim();
        idx += 1;
        if stripped.is_empty() {
            continue;
        }
        if stripped.starts_with('[') {
            if !stripped.ends_with(']') {
                return Err(format!("Line {}: Unterminated TOML section header.", line_num));
            }
            let sec = stripped[1..stripped.len() - 1].trim().to_string();
            if sec.is_empty() {
                return Err(format!("Line {}: Empty TOML section header.", line_num));
            }
            items.push(TomlItem::Section(sec));
            continue;
        }
        let Some((raw_key, raw_val)) = stripped.split_once('=') else {
            return Err(format!(
                "Line {}: Expected `key = value` or `[section]` in syla.toml.",
                line_num
            ));
        };
        let key = raw_key.trim().to_string();
        if key.is_empty() {
            return Err(format!("Line {}: Missing key before `=`.", line_num));
        }
        let mut val_buf = raw_val.trim().to_string();
        while val_buf.starts_with('[') && !array_is_closed(&val_buf) {
            if idx >= lines.len() {
                return Err(format!(
                    "Line {}: Unterminated array for `{}`.",
                    line_num, key
                ));
            }
            val_buf.push(' ');
            val_buf.push_str(strip_toml_comment(lines[idx]).trim());
            idx += 1;
        }
        let value = parse_toml_value(&val_buf, line_num)?;
        items.push(TomlItem::KeyValue {
            line: line_num,
            key,
            value,
        });
    }

    Ok(items)
}

fn strip_toml_comment(line: &str) -> &str {
    let mut in_double = false;
    let mut in_single = false;
    let mut escape = false;
    for (idx, ch) in line.char_indices() {
        if escape {
            escape = false;
            continue;
        }
        match ch {
            '\\' if in_double => escape = true,
            '"' if !in_single => in_double = !in_double,
            '\'' if !in_double => in_single = !in_single,
            '#' if !in_double && !in_single => return &line[..idx],
            _ => {}
        }
    }
    line
}

fn array_is_closed(s: &str) -> bool {
    let mut in_double = false;
    let mut in_single = false;
    let mut escape = false;
    let mut depth = 0i32;
    for ch in s.chars() {
        if escape {
            escape = false;
            continue;
        }
        match ch {
            '\\' if in_double => escape = true,
            '"' if !in_single => in_double = !in_double,
            '\'' if !in_double => in_single = !in_single,
            '[' if !in_double && !in_single => depth += 1,
            ']' if !in_double && !in_single => {
                depth -= 1;
                if depth <= 0 {
                    return true;
                }
            }
            _ => {}
        }
    }
    false
}

fn parse_toml_value(raw: &str, line: usize) -> Result<TomlValue, String> {
    let s = raw.trim();
    if s.starts_with('"') || s.starts_with('\'') {
        let (parsed, rest) = parse_toml_string(s, line)?;
        if !rest.trim().is_empty() {
            return Err(format!("Line {}: Unexpected trailing tokens after string.", line));
        }
        return Ok(TomlValue::Str(parsed));
    }
    if s.starts_with('[') {
        if !s.ends_with(']') {
            return Err(format!("Line {}: Unterminated TOML array.", line));
        }
        let mut inner = s[1..s.len() - 1].trim();
        let mut out = Vec::new();
        while !inner.is_empty() {
            let (elem, rest) = parse_toml_string(inner, line)?;
            out.push(elem);
            let trimmed_rest = rest.trim_start();
            if trimmed_rest.is_empty() {
                break;
            }
            if let Some(after_comma) = trimmed_rest.strip_prefix(',') {
                inner = after_comma.trim();
            } else {
                return Err(format!("Line {}: Expected `,` between array elements.", line));
            }
        }
        return Ok(TomlValue::Array(out));
    }
    if s.starts_with('{') {
        if !s.ends_with('}') {
            return Err(format!("Line {}: Unterminated TOML inline table.", line));
        }
        let mut inner = s[1..s.len() - 1].trim();
        let mut map = BTreeMap::new();
        while !inner.is_empty() {
            let Some((k_raw, rest_after_eq)) = inner.split_once('=') else {
                return Err(format!("Line {}: Expected `key = \"value\"` inside inline table.", line));
            };
            let k = k_raw.trim().to_string();
            let rest_trimmed = rest_after_eq.trim_start();
            let (val_str, after_val) = parse_toml_string(rest_trimmed, line)?;
            map.insert(k, val_str);
            let tail = after_val.trim_start();
            if tail.is_empty() {
                break;
            }
            if let Some(next) = tail.strip_prefix(',') {
                inner = next.trim();
            } else {
                return Err(format!("Line {}: Expected `,` between inline table entries.", line));
            }
        }
        return Ok(TomlValue::InlineTable(map));
    }
    if s.is_empty() {
        return Err(format!("Line {}: Missing value after `=`.", line));
    }
    Ok(TomlValue::Bare(s.to_string()))
}

fn parse_toml_string(s: &str, line: usize) -> Result<(String, &str), String> {
    let mut chars = s.char_indices();
    let Some((_, quote)) = chars.next() else {
        return Err(format!("Line {}: Expected string literal.", line));
    };
    if quote != '"' && quote != '\'' {
        return Err(format!(
            "Line {}: Expected string literal starting with `\"` or `'`, found `{}`.",
            line, s
        ));
    }
    let mut out = String::new();
    let mut escape = false;
    for (idx, ch) in chars {
        if escape {
            escape = false;
            match ch {
                '"' => out.push('"'),
                '\\' => out.push('\\'),
                'n' => out.push('\n'),
                'r' => out.push('\r'),
                't' => out.push('\t'),
                other => out.push(other),
            }
            continue;
        }
        if ch == '\\' && quote == '"' {
            escape = true;
            continue;
        }
        if ch == quote {
            return Ok((out, &s[idx + ch.len_utf8()..]));
        }
        out.push(ch);
    }
    Err(format!("Line {}: Unterminated string literal.", line))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_manifest_sections_and_multiline_arrays() {
        let toml = r#"
# SYLA project config
[package]
name = "demo_app"
version = "0.2.0"
edition = "2026"
entry = "src/app.syla"

[paths]
module_paths = [
    "src", # primary source
    "lib/shared",
]

[capabilities]
allow = ["Console", "FileRead"]
deny = ["Network", "Process"]
"#;
        let root = Path::new("/tmp/demo");
        let manifest = SylaManifest::parse(toml, root, &root.join("syla.toml")).unwrap();
        assert_eq!(manifest.package.name, "demo_app");
        assert_eq!(manifest.package.version, "0.2.0");
        assert_eq!(manifest.package.edition, "2026");
        assert_eq!(manifest.package.entry, "src/app.syla");
        assert_eq!(manifest.raw_module_paths, vec!["src", "lib/shared"]);
        assert_eq!(
            manifest.capabilities.allow,
            Some(vec![Capability::Console, Capability::FileRead])
        );
        assert_eq!(
            manifest.capabilities.deny,
            vec![Capability::Network, Capability::Process]
        );
        assert!(manifest.check_capability(Capability::FileRead, true).is_ok());
        assert!(manifest.check_capability(Capability::FileWrite, true).is_err());
        assert!(manifest.check_capability(Capability::Network, true).is_err());
    }

    #[test]
    fn rejects_unsupported_edition_and_unknown_capability() {
        let bad_ed = "[package]\nname = \"x\"\nedition = \"2024\"\n";
        assert!(SylaManifest::parse(bad_ed, Path::new("."), Path::new("syla.toml")).is_err());

        let bad_cap = "[capabilities]\nallow = [\"LaserBeam\"]\n";
        assert!(SylaManifest::parse(bad_cap, Path::new("."), Path::new("syla.toml")).is_err());
    }

    #[test]
    fn scaffolds_and_discovers_project_upward() {
        let base = std::env::temp_dir().join(format!(
            "syla_manifest_test_{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        let proj = base.join("my_proj");
        scaffold_project(proj.to_str().unwrap()).unwrap();

        assert!(proj.join("syla.toml").is_file());
        assert!(proj.join("src").join("main.syla").is_file());
        assert!(proj.join("tests").join("basic_test.syla").is_file());
        assert!(proj.join(".gitignore").is_file());

        let discovered = SylaManifest::discover(&proj.join("src").join("main.syla"))
            .unwrap()
            .expect("expected upward manifest discovery");
        assert_eq!(discovered.package.name, "my_proj");
        assert_eq!(discovered.package.edition, "2026");
        assert_eq!(discovered.package.entry, "src/main.syla");

        let _ = fs::remove_dir_all(&base);
    }
}
