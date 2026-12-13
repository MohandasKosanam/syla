//! Transitive dependency graph and incremental compilation cache for `syla`.
//!
//! # Architecture
//!
//! The cache lives in `<project-root>/.syla-cache` and provides two cooperating
//! layers:
//!
//! 1. **Per-module incremental frontend/IR cache** (`.syla-cache/modules/`):
//!    - Resolves exact transitive `Use module` dependency edges (`ModuleDepGraph`)
//!      with content SHA-256 digests, search-path precedence probes, edition and
//!      capability-policy keys, and compiler/schema versions.
//!    - Stores per-module parsed token/comment/import/diagnostic artifacts
//!      (`.parsed`) keyed by `(module_key, content_sha256, edition)` and
//!      checked/IR compilation artifacts (`.ir`) keyed by `(entry_key,
//!      transitive_hash, edition, policy_hash, opt_level)`.
//!    - Editing module `B` in `A -> B` invalidates `B`'s parsed cache and `A`'s
//!      transitive checked/IR cache, while independent/sibling module `C` retains
//!      its parsed, IR, and target cache hits.
//! 2. **Whole-artifact build cache** (`.syla-cache/<key>-<target>.{bin,meta}`):
//!    - Fingerprints ONLY the entry's transitive `Use module` dependency closure
//!      (not unrelated sibling `.syla` files in the workspace), plus target, opt
//!      level, execution profile, manifest/lockfile, and compiler/toolchain identity.
//!
//! # Integrity & Safety Guarantees
//!
//! - Every cache key and target name is strictly validated against path traversal
//!   (`..`, `/`, `\`, NUL, drive letters, oversized keys) before any path join.
//! - Cache root and entry paths are verified to be confined within the project
//!   root without escaping through symlinks.
//! - Every serialized blob carries a magic header, schema version, compiler
//!   identity, explicit length bounds, and a trailing SHA-256 integrity digest.
//!   Corrupted, truncated, mismatched-version, mismatched-policy, or
//!   same-length-tampered entries are rejected cleanly as cache misses.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

use syla_ast::{BinaryOp, Program, StmtKind, UnaryOp};
use syla_diagnostics::{Diagnostic, FileId, Label, Severity, Span};
use syla_ir::{
    BasicBlock, CallTarget, CastKind, IrConst, IrExportFn, IrExternFn, IrFunction, IrInstr,
    IrModule, IrTest, Terminator,
};
use syla_lexer::{Comment, Token, TokenKind, tokenize_with_comments};
use syla_opt::OptLevel;
use syla_parser::parse_with_comments;
use syla_types::Capability;

use crate::manifest::SylaManifest;

const BUILD_SCHEMA: &str = "syla-build-cache-v3";
const MODULE_SCHEMA_VERSION: u32 = 3;
const PARSED_MAGIC: &[u8; 8] = b"SYLMP003";
const IR_MAGIC: &[u8; 8] = b"SYLMI003";

const CACHE_DIR: &str = ".syla-cache";
const MODULES_SUBDIR: &str = "modules";
const MAX_ENTRIES: usize = 64;
const MAX_MODULE_FILES: usize = 512;
const STALE_TMP_SECS: u64 = 60 * 60;
const MAX_KEY_LEN: usize = 128;
const MAX_BLOB_BYTES: usize = 64 * 1024 * 1024;
const MAX_COLLECTION_LEN: usize = 1_000_000;

/// Controls stderr `[cache]` tracing (`SYLA_CACHE_TRACE=1`).
pub fn trace_enabled() -> bool {
    match std::env::var("SYLA_CACHE_TRACE") {
        Ok(v) => {
            let v = v.trim();
            !v.is_empty() && v != "0"
        }
        Err(_) => false,
    }
}

fn emit_trace(line: &str) {
    if trace_enabled() {
        eprintln!("[cache] {}", line);
    }
}

/// Per-compilation cache telemetry exposed on `CompilationUnit` and via `SYLA_CACHE_TRACE=1`.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct CacheCompileReport {
    pub enabled: bool,
    pub parsed_hits: usize,
    pub parsed_misses: usize,
    pub ir_hits: usize,
    pub ir_misses: usize,
    pub hit_modules: Vec<String>,
    pub missed_modules: Vec<String>,
}

/// Validates that a cache key contains only safe ASCII identifier characters
/// and cannot traverse directories or inject path separators/NUL bytes.
pub fn validate_cache_key(key: &str) -> Result<(), String> {
    if key.is_empty() {
        return Err("cache key cannot be empty".into());
    }
    if key.len() > MAX_KEY_LEN {
        return Err(format!("cache key exceeds maximum length {}", MAX_KEY_LEN));
    }
    if key.contains("..") || key == "." {
        return Err(format!("cache key `{}` contains disallowed traversal", key));
    }
    if !key
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
    {
        return Err(format!(
            "cache key `{}` contains disallowed characters",
            key
        ));
    }
    Ok(())
}

/// Validates a target string for safe file-name construction and metadata comparison.
fn validate_target_name(target: &str) -> Result<String, String> {
    if target.is_empty() || target.len() > 64 {
        return Err("invalid cache target name length".into());
    }
    if target.contains("..") || target.contains('/') || target.contains('\\') || target.contains('\0')
    {
        return Err(format!("target `{}` contains disallowed path characters", target));
    }
    let safe: String = target
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '_' })
        .collect();
    Ok(safe)
}

/// Checks that `dir` is not a symlink escaping `root` and resolves strictly under `root`.
fn verify_cache_dir_confinement(root: &Path, dir: &Path) -> Result<PathBuf, String> {
    if let Ok(meta) = fs::symlink_metadata(dir)
        && meta.file_type().is_symlink()
    {
        return Err(format!(
            "Refusing symlinked cache directory `{}`",
            dir.display()
        ));
    }
    let canon_root = fs::canonicalize(root)
        .map_err(|e| format!("Cannot resolve project root `{}`: {}", root.display(), e))?;
    let canon_dir = fs::canonicalize(dir)
        .map_err(|e| format!("Cannot resolve cache directory `{}`: {}", dir.display(), e))?;
    if !canon_dir.starts_with(&canon_root) {
        return Err(format!(
            "Build cache `{}` escapes project root `{}`",
            canon_dir.display(),
            canon_root.display()
        ));
    }
    Ok(canon_dir)
}

/// A single local `Use module` import statement extracted from a module.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CachedImportSpec {
    pub path: Vec<String>,
    pub alias: Option<String>,
    pub span_start: usize,
    pub span_end: usize,
}

/// A parsed single-module frontend artifact cached on disk.
#[derive(Debug, Clone)]
pub struct CachedParsedModule {
    pub module_key: String,
    pub content_sha256: String,
    pub edition: Option<String>,
    pub local_imports: Vec<CachedImportSpec>,
    pub tokens: Vec<Token>,
    pub comments: Vec<Comment>,
    pub lex_diagnostics: Vec<Diagnostic>,
    pub parse_diagnostics: Vec<Diagnostic>,
}

/// Directed `Use module` edge recorded in a dependency graph.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModuleGraphEdge {
    pub qualifier: String,
    pub import_path: Vec<String>,
    pub target_key: String,
}

/// One node in the transitive `Use module` dependency graph.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModuleGraphNode {
    pub key: String,
    pub path: PathBuf,
    pub content_sha256: String,
    pub edition: Option<String>,
    pub edges: Vec<ModuleGraphEdge>,
    pub shadowed_probes: Vec<String>,
    pub transitive_hash: String,
    pub parsed_cache_hit: bool,
}

/// Exact transitive `Use module` dependency closure rooted at an entry file.
#[derive(Debug, Clone)]
pub struct ModuleDepGraph {
    pub root: PathBuf,
    pub entry_key: String,
    pub nodes: BTreeMap<String, ModuleGraphNode>,
    pub ordered_keys: Vec<String>,
    pub transitive_hash: String,
    pub parsed_hits: usize,
    pub parsed_misses: usize,
}

/// Cached checked/lowered IR artifact for an entry module's transitive closure.
#[derive(Debug, Clone)]
pub struct CachedIrArtifact {
    pub entry_key: String,
    pub transitive_hash: String,
    pub edition: String,
    pub policy_hash: String,
    pub opt_level: OptLevel,
    pub warnings: Vec<Diagnostic>,
    pub ir: IrModule,
}

/// A project-local incremental build and module cache.
pub struct BuildCache {
    dir: PathBuf,
    root: PathBuf,
}

impl BuildCache {
    /// Creates a cache rooted at the project directory.
    ///
    /// Returns `None` when the project uses external package dependencies (whose
    /// sources are not covered by the project-root transitive graph), when the
    /// project root is a filesystem root, or when the root cannot be resolved.
    pub fn for_entry(entry: &Path, manifest: Option<&SylaManifest>) -> Option<Self> {
        if manifest.is_some_and(|m| !m.dependencies.is_empty()) {
            return None;
        }
        let root = match manifest {
            Some(m) => m.root_dir.clone(),
            None => entry
                .parent()
                .filter(|p| !p.as_os_str().is_empty())
                .unwrap_or_else(|| Path::new("."))
                .to_path_buf(),
        };
        root.parent()?;
        let root = fs::canonicalize(&root).ok()?;
        root.parent()?;
        let dir = root.join(CACHE_DIR);
        Some(Self { dir, root })
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    #[cfg(test)]
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// True when the cache is disabled by the environment.
    pub fn disabled_by_env() -> bool {
        if crate::timing::enabled() {
            return true;
        }
        match std::env::var("SYLA_NO_INCREMENTAL") {
            Ok(v) => {
                let v = v.trim();
                !v.is_empty() && v != "0"
            }
            Err(_) => false,
        }
    }

    fn modules_dir(&self) -> PathBuf {
        self.dir.join(MODULES_SUBDIR)
    }

    fn ensure_modules_dir(&self) -> Result<PathBuf, String> {
        fs::create_dir_all(&self.dir)
            .map_err(|e| format!("Cannot create build cache `{}`: {}", self.dir.display(), e))?;
        let canon_cache = verify_cache_dir_confinement(&self.root, &self.dir)?;
        let mdir = canon_cache.join(MODULES_SUBDIR);
        fs::create_dir_all(&mdir)
            .map_err(|e| format!("Cannot create module cache `{}`: {}", mdir.display(), e))?;
        let canon_mdir = verify_cache_dir_confinement(&canon_cache, &mdir)?;
        Ok(canon_mdir)
    }

    /// Deterministic fingerprint of ONLY the entry's transitive `Use module`
    /// dependency closure and build configuration.
    pub fn fingerprint(
        &self,
        entry: &Path,
        target: &str,
        opt: OptLevel,
        execution_profile: Option<&str>,
    ) -> Result<String, String> {
        let manifest = SylaManifest::discover(entry).ok().flatten();
        self.fingerprint_with_manifest(entry, manifest.as_ref(), target, opt, execution_profile)
    }

    pub fn fingerprint_with_manifest(
        &self,
        entry: &Path,
        manifest: Option<&SylaManifest>,
        target: &str,
        opt: OptLevel,
        execution_profile: Option<&str>,
    ) -> Result<String, String> {
        let graph = resolve_transitive_dep_graph(entry, manifest, Some(self), false, false)?;
        let mut hasher = StableHasher::new();
        hasher.write(BUILD_SCHEMA.as_bytes());
        hasher.write(compiler_identity_string().as_bytes());
        hasher.write(target.as_bytes());
        hasher.write(if opt == OptLevel::None { b"o0" } else { b"o2" });
        hasher.write(execution_profile.unwrap_or("default").as_bytes());

        let tool = match target {
            "native" => tool_output("rustc", &["-V"]),
            "native-c" => syla_codegen::c99::find_c_compiler()
                .map(|path| tool_output(&path.to_string_lossy(), &["--version"]))
                .unwrap_or_default(),
            _ => String::new(),
        };
        hasher.write(tool.as_bytes());
        for var in ["RUSTC", "CC", "CFLAGS", "SYLA_OPT"] {
            if let Ok(value) = std::env::var(var) {
                hasher.write(var.as_bytes());
                hasher.write(value.as_bytes());
            }
        }

        hasher.write(compute_policy_hash(&self.root, manifest).as_bytes());
        hasher.write(b"entry:");
        hasher.write(graph.entry_key.as_bytes());
        hasher.write(b"dep_closure:");
        hasher.write(graph.transitive_hash.as_bytes());
        for key in &graph.ordered_keys {
            if let Some(node) = graph.nodes.get(key) {
                hasher.write(node.key.as_bytes());
                hasher.write(node.content_sha256.as_bytes());
                for p in &node.shadowed_probes {
                    hasher.write(b"probe:");
                    hasher.write(p.as_bytes());
                }
            }
        }

        let edge_count: usize = graph.nodes.values().map(|n| n.edges.len()).sum();
        emit_trace(&format!(
            "depgraph root={} entry={} nodes={} edges={} parsed_hits={} parsed_misses={} transitive_hash={}",
            graph.root.display(),
            graph.entry_key,
            graph.nodes.len(),
            edge_count,
            graph.parsed_hits,
            graph.parsed_misses,
            &graph.transitive_hash[..16]
        ));
        Ok(hasher.finish())
    }

    /// Loads a cached build artifact after validating key, confinement, metadata, and SHA-256.
    pub fn load(&self, key: &str, target: &str) -> Option<Vec<u8>> {
        if validate_cache_key(key).is_err() {
            emit_trace(&format!("build_miss key=<unsafe> target={}", target));
            return None;
        }
        let Ok(safe_tgt) = validate_target_name(target) else {
            emit_trace(&format!("build_miss key={} target=<unsafe>", key));
            return None;
        };
        if verify_cache_dir_confinement(&self.root, &self.dir).is_err() {
            return None;
        }
        let base = self.dir.join(format!("{}-{}", key, safe_tgt));
        let meta_path = base.with_extension("meta");
        let bin_path = base.with_extension("bin");
        if is_symlink_path(&meta_path) || is_symlink_path(&bin_path) {
            return None;
        }
        let meta = fs::read_to_string(&meta_path).ok()?;
        let lines: Vec<&str> = meta.lines().collect();
        if lines.len() != 5 {
            emit_trace(&format!("build_miss key={} target={} reason=bad_meta_lines", key, target));
            return None;
        }
        if lines[0] != BUILD_SCHEMA || lines[1] != key || lines[2] != target {
            emit_trace(&format!("build_miss key={} target={} reason=meta_mismatch", key, target));
            return None;
        }
        let len: usize = lines[3].parse().ok()?;
        if len > MAX_BLOB_BYTES {
            return None;
        }
        let digest = lines[4];
        if digest.len() != 64 || !digest.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        let bytes = fs::read(&bin_path).ok()?;
        if bytes.len() != len {
            emit_trace(&format!("build_miss key={} target={} reason=len_mismatch", key, target));
            return None;
        }
        if sha256_hex(&bytes) != digest {
            emit_trace(&format!("build_miss key={} target={} reason=sha256_mismatch", key, target));
            return None;
        }
        emit_trace(&format!("build_hit key={} target={}", key, target));
        Some(bytes)
    }

    /// Stores a build artifact atomically, validating key and root confinement.
    pub fn store(&self, key: &str, target: &str, bytes: &[u8]) -> Result<(), String> {
        validate_cache_key(key)?;
        let safe_tgt = validate_target_name(target)?;
        if bytes.len() > MAX_BLOB_BYTES {
            return Err("cached artifact exceeds maximum allowed size".into());
        }
        fs::create_dir_all(&self.dir)
            .map_err(|e| format!("Cannot create build cache `{}`: {}", self.dir.display(), e))?;
        let dir = verify_cache_dir_confinement(&self.root, &self.dir)?;

        let base = dir.join(format!("{}-{}", key, safe_tgt));
        let meta = base.with_extension("meta");
        let bin = base.with_extension("bin");

        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let tmp_bin = dir.join(format!(".{}.{}.tmp", key, nonce));
        let tmp_meta = dir.join(format!(".{}.{}.meta.tmp", key, nonce));
        let digest = sha256_hex(bytes);

        let write = || -> Result<(), String> {
            let mut f = fs::File::create(&tmp_bin)
                .map_err(|e| format!("Cannot write cache entry: {}", e))?;
            f.write_all(bytes)
                .map_err(|e| format!("Cannot write cache entry: {}", e))?;
            f.sync_all()
                .map_err(|e| format!("Cannot flush cache entry: {}", e))?;
            let mut m = fs::File::create(&tmp_meta)
                .map_err(|e| format!("Cannot write cache metadata: {}", e))?;
            write!(
                m,
                "{}\n{}\n{}\n{}\n{}\n",
                BUILD_SCHEMA,
                key,
                target,
                bytes.len(),
                digest
            )
            .map_err(|e| format!("Cannot write cache metadata: {}", e))?;
            m.sync_all()
                .map_err(|e| format!("Cannot flush cache metadata: {}", e))?;
            replace_file(&tmp_bin, &bin)?;
            replace_file(&tmp_meta, &meta)?;
            Ok(())
        };
        if let Err(e) = write() {
            let _ = fs::remove_file(&tmp_bin);
            let _ = fs::remove_file(&tmp_meta);
            return Err(e);
        }
        self.prune();
        Ok(())
    }

    /// Computes a safe fixed-length hex file key for a module cache slot.
    pub fn parsed_slot_key(module_key: &str) -> String {
        let h = sha256_hex(module_key.as_bytes());
        format!("p_{}", &h[..32])
    }

    pub fn ir_slot_key(entry_key: &str, opt: OptLevel) -> String {
        let opt_tag = if opt == OptLevel::None { "o0" } else { "o2" };
        let h = sha256_hex(format!("{}\0{}", entry_key, opt_tag).as_bytes());
        format!("ir_{}_{}", opt_tag, &h[..32])
    }

    /// Loads a cached per-module parsed artifact if keys, version, compiler id,
    /// content SHA-256, and trailing SHA-256 digest all verify cleanly.
    pub fn load_parsed_module(
        &self,
        slot_key: &str,
        expected_module_key: &str,
        expected_content_sha256: &str,
    ) -> Option<CachedParsedModule> {
        if validate_cache_key(slot_key).is_err() {
            return None;
        }
        let cache_canon = verify_cache_dir_confinement(&self.root, &self.dir).ok()?;
        let mdir = verify_cache_dir_confinement(&cache_canon, &self.modules_dir()).ok()?;
        let path = mdir.join(format!("{}.parsed", slot_key));
        if is_symlink_path(&path) {
            return None;
        }
        let raw = fs::read(&path).ok()?;
        let decoded = decode_parsed_module(&raw, expected_module_key, expected_content_sha256)?;
        Some(decoded)
    }

    /// Stores a per-module parsed artifact atomically in `.syla-cache/modules/`.
    pub fn store_parsed_module(
        &self,
        slot_key: &str,
        parsed: &CachedParsedModule,
    ) -> Result<(), String> {
        validate_cache_key(slot_key)?;
        let mdir = self.ensure_modules_dir()?;
        let payload = encode_parsed_module(parsed)?;
        let path = mdir.join(format!("{}.parsed", slot_key));
        write_atomic_blob(&mdir, slot_key, &path, &payload)?;
        prune_module_dir(&mdir);
        Ok(())
    }

    /// Loads a cached checked/IR artifact if transitive hash, edition, policy hash,
    /// opt level, compiler id, and SHA-256 integrity all verify cleanly.
    pub fn load_ir_artifact(
        &self,
        slot_key: &str,
        expected_entry_key: &str,
        expected_transitive_hash: &str,
        expected_edition: &str,
        expected_policy_hash: &str,
        expected_opt: OptLevel,
    ) -> Option<CachedIrArtifact> {
        if validate_cache_key(slot_key).is_err() {
            return None;
        }
        let cache_canon = verify_cache_dir_confinement(&self.root, &self.dir).ok()?;
        let mdir = verify_cache_dir_confinement(&cache_canon, &self.modules_dir()).ok()?;
        let path = mdir.join(format!("{}.ir", slot_key));
        if is_symlink_path(&path) {
            return None;
        }
        let raw = fs::read(&path).ok()?;
        decode_ir_artifact(
            &raw,
            expected_entry_key,
            expected_transitive_hash,
            expected_edition,
            expected_policy_hash,
            expected_opt,
        )
    }

    /// Stores a checked/IR artifact atomically in `.syla-cache/modules/`.
    pub fn store_ir_artifact(
        &self,
        slot_key: &str,
        artifact: &CachedIrArtifact,
    ) -> Result<(), String> {
        validate_cache_key(slot_key)?;
        let mdir = self.ensure_modules_dir()?;
        let payload = encode_ir_artifact(artifact)?;
        let path = mdir.join(format!("{}.ir", slot_key));
        write_atomic_blob(&mdir, slot_key, &path, &payload)?;
        prune_module_dir(&mdir);
        Ok(())
    }

    fn prune(&self) {
        let Ok(read) = fs::read_dir(&self.dir) else {
            return;
        };
        let mut entries: Vec<(SystemTime, PathBuf)> = Vec::new();
        let now = SystemTime::now();
        for entry in read.filter_map(Result::ok) {
            let path = entry.path();
            let Ok(meta) = entry.metadata() else {
                continue;
            };
            let modified = meta.modified().unwrap_or(now);
            if path.extension().is_some_and(|x| x == "tmp") {
                if now
                    .duration_since(modified)
                    .map(|d| d.as_secs() > STALE_TMP_SECS)
                    .unwrap_or(false)
                {
                    let _ = fs::remove_file(&path);
                }
                continue;
            }
            if path.extension().is_some_and(|x| x == "bin") {
                entries.push((modified, path));
            }
        }
        if entries.len() <= MAX_ENTRIES {
            return;
        }
        entries.sort_by_key(|(t, _)| *t);
        let remove = entries.len() - MAX_ENTRIES;
        for (_, bin) in entries.into_iter().take(remove) {
            let _ = fs::remove_file(&bin);
            let _ = fs::remove_file(bin.with_extension("meta"));
        }
    }
}

fn write_atomic_blob(dir: &Path, key: &str, dest: &Path, bytes: &[u8]) -> Result<(), String> {
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let tmp = dir.join(format!(".{}.{}.tmp", key, nonce));
    let write_res = (|| -> Result<(), String> {
        let mut f = fs::File::create(&tmp)
            .map_err(|e| format!("Cannot write module cache `{}`: {}", tmp.display(), e))?;
        f.write_all(bytes)
            .map_err(|e| format!("Cannot write module cache `{}`: {}", tmp.display(), e))?;
        f.sync_all()
            .map_err(|e| format!("Cannot flush module cache `{}`: {}", tmp.display(), e))?;
        replace_file(&tmp, dest)?;
        Ok(())
    })();
    if let Err(e) = write_res {
        let _ = fs::remove_file(&tmp);
        return Err(e);
    }
    Ok(())
}

fn prune_module_dir(dir: &Path) {
    let Ok(read) = fs::read_dir(dir) else {
        return;
    };
    let now = SystemTime::now();
    let mut files: Vec<(SystemTime, PathBuf)> = Vec::new();
    for entry in read.filter_map(Result::ok) {
        let p = entry.path();
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        let modified = meta.modified().unwrap_or(now);
        if p.extension().is_some_and(|x| x == "tmp") {
            if now
                .duration_since(modified)
                .map(|d| d.as_secs() > STALE_TMP_SECS)
                .unwrap_or(false)
            {
                let _ = fs::remove_file(&p);
            }
            continue;
        }
        if p.extension().is_some_and(|x| x == "parsed" || x == "ir") {
            files.push((modified, p));
        }
    }
    if files.len() <= MAX_MODULE_FILES {
        return;
    }
    files.sort_by_key(|(t, _)| *t);
    let drop_n = files.len() - MAX_MODULE_FILES;
    for (_, p) in files.into_iter().take(drop_n) {
        let _ = fs::remove_file(p);
    }
}

fn is_symlink_path(p: &Path) -> bool {
    fs::symlink_metadata(p).is_ok_and(|m| m.file_type().is_symlink())
}

/// Resolves the exact transitive `Use module` dependency graph starting from `entry`,
/// leveraging `BuildCache`'s per-module parsed cache when available.
pub fn resolve_transitive_dep_graph(
    entry: &Path,
    manifest: Option<&SylaManifest>,
    cache: Option<&BuildCache>,
    store_on_miss: bool,
    emit_parsed_trace: bool,
) -> Result<ModuleDepGraph, String> {
    let entry_canon = fs::canonicalize(entry)
        .map_err(|e| format!("Cannot resolve entry `{}`: {}", entry.display(), e))?;
    let root = match manifest {
        Some(m) => fs::canonicalize(&m.root_dir).unwrap_or_else(|_| m.root_dir.clone()),
        None => entry_canon
            .parent()
            .unwrap_or_else(|| Path::new("."))
            .to_path_buf(),
    };
    let mut search_paths = Vec::new();
    if let Some(m) = manifest {
        search_paths.extend(m.module_paths.iter().cloned());
        search_paths.push(m.root_dir.clone());
    }
    let dep_roots = BTreeMap::new();
    let dep_entries = BTreeMap::new();

    struct WalkCtx<'a> {
        root: &'a Path,
        search_paths: &'a [PathBuf],
        dep_roots: &'a BTreeMap<String, PathBuf>,
        dep_entries: &'a BTreeMap<String, PathBuf>,
        cache: Option<&'a BuildCache>,
        store_on_miss: bool,
        emit_parsed_trace: bool,
        nodes: BTreeMap<String, ModuleGraphNode>,
        ordered_keys: Vec<String>,
        active_stack: Vec<PathBuf>,
        visited: HashMap<PathBuf, String>,
        parsed_hits: usize,
        parsed_misses: usize,
    }

    fn normalize_key(root: &Path, path: &Path) -> String {
        path.strip_prefix(root)
            .map(|p| p.to_string_lossy().replace('\\', "/"))
            .unwrap_or_else(|_| path.to_string_lossy().replace('\\', "/"))
    }

    fn visit(canon: &Path, ctx: &mut WalkCtx<'_>) -> Result<String, String> {
        if let Some(existing_key) = ctx.visited.get(canon) {
            return Ok(existing_key.clone());
        }
        if ctx.active_stack.contains(&canon.to_path_buf()) {
            return Err(format!(
                "Circular module dependency involving `{}`",
                canon.display()
            ));
        }
        let mod_key = normalize_key(ctx.root, canon);
        let bytes = fs::read(canon)
            .map_err(|e| format!("Cannot read `{}`: {}", canon.display(), e))?;
        let src = std::str::from_utf8(&bytes)
            .map_err(|e| format!("Non-UTF-8 source `{}`: {}", canon.display(), e))?;
        let content_sha = sha256_hex(&bytes);

        let parsed = load_or_parse_module(
            ctx.cache,
            &mod_key,
            &content_sha,
            src,
            ctx.store_on_miss,
            ctx.emit_parsed_trace,
        );
        if parsed.1 {
            ctx.parsed_hits += 1;
        } else {
            ctx.parsed_misses += 1;
        }
        let parsed_mod = parsed.0;

        ctx.active_stack.push(canon.to_path_buf());
        let base_dir = canon.parent().unwrap_or(ctx.root);

        let mut edges = Vec::new();
        let mut shadowed_probes = Vec::new();
        for imp in &parsed_mod.local_imports {
            let (target_canon, mut probes) = resolve_local_import_for_graph(
                &imp.path,
                base_dir,
                ctx.search_paths,
                ctx.dep_roots,
                ctx.dep_entries,
            )?;
            shadowed_probes.append(&mut probes);
            let target_key = visit(&target_canon, ctx)?;
            let qualifier = imp.alias.clone().unwrap_or_else(|| {
                imp.path
                    .last()
                    .map(|s| syla_diagnostics::trim_source_extension(s).to_string())
                    .unwrap_or_else(|| target_key.clone())
            });
            edges.push(ModuleGraphEdge {
                qualifier,
                import_path: imp.path.clone(),
                target_key,
            });
        }
        ctx.active_stack.pop();

        // Compute deterministic transitive hash combining self content + all transitive edge hashes.
        let mut h = StableHasher::new();
        h.write(mod_key.as_bytes());
        h.write(content_sha.as_bytes());
        if let Some(ref ed) = parsed_mod.edition {
            h.write(b"ed:");
            h.write(ed.as_bytes());
        }
        for edge in &edges {
            h.write(b"edge:");
            h.write(edge.qualifier.as_bytes());
            h.write(b"->");
            h.write(edge.target_key.as_bytes());
            if let Some(target_node) = ctx.nodes.get(&edge.target_key) {
                h.write(target_node.transitive_hash.as_bytes());
            }
        }
        for p in &shadowed_probes {
            h.write(b"probe:");
            h.write(p.as_bytes());
        }
        let transitive_hash = sha256_hex(h.finish().as_bytes());

        ctx.visited.insert(canon.to_path_buf(), mod_key.clone());
        ctx.ordered_keys.push(mod_key.clone());
        ctx.nodes.insert(
            mod_key.clone(),
            ModuleGraphNode {
                key: mod_key.clone(),
                path: canon.to_path_buf(),
                content_sha256: content_sha,
                edition: parsed_mod.edition,
                edges,
                shadowed_probes,
                transitive_hash,
                parsed_cache_hit: parsed.1,
            },
        );
        Ok(mod_key)
    }

    let mut ctx = WalkCtx {
        root: &root,
        search_paths: &search_paths,
        dep_roots: &dep_roots,
        dep_entries: &dep_entries,
        cache,
        store_on_miss,
        emit_parsed_trace,
        nodes: BTreeMap::new(),
        ordered_keys: Vec::new(),
        active_stack: Vec::new(),
        visited: HashMap::new(),
        parsed_hits: 0,
        parsed_misses: 0,
    };
    let entry_key = visit(&entry_canon, &mut ctx)?;
    let transitive_hash = ctx
        .nodes
        .get(&entry_key)
        .map(|n| n.transitive_hash.clone())
        .unwrap_or_default();
    let nodes = ctx.nodes;
    let ordered_keys = ctx.ordered_keys;
    let parsed_hits = ctx.parsed_hits;
    let parsed_misses = ctx.parsed_misses;
    Ok(ModuleDepGraph {
        root,
        entry_key,
        nodes,
        ordered_keys,
        transitive_hash,
        parsed_hits,
        parsed_misses,
    })
}

fn resolve_local_import_for_graph(
    path: &[String],
    base_dir: &Path,
    search_paths: &[PathBuf],
    dep_roots: &BTreeMap<String, PathBuf>,
    dep_entries: &BTreeMap<String, PathBuf>,
) -> Result<(PathBuf, Vec<String>), String> {
    let rel_path = syla_diagnostics::build_module_rel_path(path);
    if syla_diagnostics::rel_path_has_escape(&rel_path) {
        return Err(format!(
            "Module `{}` attempts disallowed path escape",
            path.join("::")
        ));
    }

    let mut probes = Vec::new();
    let mut resolved: Option<PathBuf> = None;

    if let Some((cand, _)) = syla_diagnostics::resolve_module_in_dir(base_dir, path)? {
        resolved = Some(cand);
    } else {
        probes.push(base_dir.join(&rel_path).to_string_lossy().replace('\\', "/"));
    }

    if resolved.is_none()
        && path.len() == 1
        && let Some(entry) = dep_entries.get(&path[0])
        && entry.exists()
    {
        resolved = Some(entry.clone());
    }

    if resolved.is_none()
        && path.len() > 1
        && let Some(dep_root) = dep_roots.get(&path[0])
    {
        let src_root = dep_root.join("src");
        if let Some((cand, _)) = syla_diagnostics::resolve_module_in_dir(&src_root, &path[1..])? {
            resolved = Some(cand);
        } else if let Some((cand, _)) = syla_diagnostics::resolve_module_in_dir(dep_root, &path[1..])? {
            resolved = Some(cand);
        }
    }

    if resolved.is_none() {
        for sp in search_paths {
            if let Some((cand, _)) = syla_diagnostics::resolve_module_in_dir(sp, path)? {
                resolved = Some(cand);
                break;
            }
            probes.push(sp.join(&rel_path).to_string_lossy().replace('\\', "/"));
        }
    }

    let candidate = resolved.ok_or_else(|| format!("Module `{}` not found", path.join("::")))?;
    let mut roots: Vec<&Path> = vec![base_dir];
    roots.extend(search_paths.iter().map(PathBuf::as_path));
    roots.extend(dep_roots.values().map(PathBuf::as_path));
    if !syla_diagnostics::module_path_is_confined(&candidate, &roots) {
        return Err(format!(
            "Module `{}` escapes permitted roots",
            path.join("::")
        ));
    }
    let canon = fs::canonicalize(&candidate)
        .map_err(|e| format!("Cannot canonicalize `{}`: {}", candidate.display(), e))?;
    Ok((canon, probes))
}

/// Loads a module's parsed artifact from `BuildCache` or lexes/parses it fresh and stores it.
/// Returns `(CachedParsedModule, cache_hit)`.
pub fn load_or_parse_module(
    cache: Option<&BuildCache>,
    module_key: &str,
    content_sha256: &str,
    src: &str,
    store_on_miss: bool,
    emit_parsed_trace: bool,
) -> (CachedParsedModule, bool) {
    let slot = BuildCache::parsed_slot_key(module_key);
    if let Some(c) = cache
        && let Some(hit) = c.load_parsed_module(&slot, module_key, content_sha256)
    {
        if emit_parsed_trace {
            emit_trace(&format!("parsed hit={} sha={}", module_key, &content_sha256[..12]));
        }
        return (hit, true);
    }

    let (tokens, lex_diags, comments) = tokenize_with_comments(FileId(0), src);
    let parsed = parse_with_comments(&tokens, comments.clone());
    let local_imports = extract_local_imports(&parsed.program);
    let edition = parsed.program.edition.clone();
    let item = CachedParsedModule {
        module_key: module_key.to_string(),
        content_sha256: content_sha256.to_string(),
        edition,
        local_imports,
        tokens,
        comments,
        lex_diagnostics: lex_diags,
        parse_diagnostics: parsed.diagnostics,
    };
    if store_on_miss && let Some(c) = cache {
        let _ = c.store_parsed_module(&slot, &item);
    }
    if emit_parsed_trace {
        emit_trace(&format!("parsed miss={} sha={}", module_key, &content_sha256[..12]));
    }
    (item, false)
}

/// Extracts all non-builtin local `Use module` imports from a parsed `Program`.
pub fn extract_local_imports(program: &Program) -> Vec<CachedImportSpec> {
    let mut out = Vec::new();
    for stmt in &program.statements {
        if let StmtKind::UseModule { path, alias } = &stmt.kind
            && !path.is_empty()
            && path[0] != "std"
            && !crate::pipeline::is_builtin_std_module(&path[0])
        {
            out.push(CachedImportSpec {
                path: path.clone(),
                alias: alias.clone(),
                span_start: stmt.span.start,
                span_end: stmt.span.end,
            });
        }
    }
    out
}

/// Computes a deterministic hash covering manifest edition, module paths, capability
/// allow/deny lists, raw `syla.toml`, and `syla.lock`.
pub fn compute_policy_hash(root: &Path, manifest: Option<&SylaManifest>) -> String {
    let mut h = StableHasher::new();
    h.write(b"policy-v1");
    if let Some(m) = manifest {
        h.write(m.package.edition.as_bytes());
        for p in &m.raw_module_paths {
            h.write(b"mp:");
            h.write(p.as_bytes());
        }
        if let Some(allow) = &m.capabilities.allow {
            let mut names: BTreeSet<&'static str> =
                allow.iter().map(|c| c.canonical_name()).collect();
            for n in std::mem::take(&mut names) {
                h.write(b"allow:");
                h.write(n.as_bytes());
            }
        }
        let mut deny_names: BTreeSet<&'static str> =
            m.capabilities.deny.iter().map(|c| c.canonical_name()).collect();
        for n in std::mem::take(&mut deny_names) {
            h.write(b"deny:");
            h.write(n.as_bytes());
        }
    }
    for manifest_name in ["syla.toml", "syla.lock"] {
        let path = root.join(manifest_name);
        if let Ok(bytes) = fs::read(&path) {
            h.write(manifest_name.as_bytes());
            h.write(&bytes);
        }
    }
    sha256_hex(h.finish().as_bytes())
}

pub fn emit_ir_trace(hit: bool, entry_key: &str, detail: &str) {
    if hit {
        emit_trace(&format!("ir hit={} {}", entry_key, detail));
    } else {
        emit_trace(&format!("ir miss={} {}", entry_key, detail));
    }
}

pub fn emit_summary_trace(report: &CacheCompileReport) {
    emit_trace(&format!(
        "summary parsed_hits={} parsed_misses={} ir_hits={} ir_misses={}",
        report.parsed_hits, report.parsed_misses, report.ir_hits, report.ir_misses
    ));
}

/// Summary of a project cache directory.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CacheStats {
    pub entries: usize,
    pub bytes: u64,
}

/// Extended breakdown across build target blobs and per-module parsed/IR caches.
#[cfg(test)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DetailedCacheStats {
    pub build_entries: usize,
    pub build_bytes: u64,
    pub parsed_entries: usize,
    pub ir_entries: usize,
    pub module_bytes: u64,
}

/// Reads the cache statistics for a project root without creating anything.
pub fn stats(root: &Path) -> CacheStats {
    let dir = root.join(CACHE_DIR);
    let mut entries = 0;
    let mut bytes = 0;
    if let Ok(read) = fs::read_dir(dir) {
        for entry in read.filter_map(Result::ok) {
            let path = entry.path();
            if path.extension().is_some_and(|e| e == "bin") {
                entries += 1;
                bytes += entry.metadata().map(|m| m.len()).unwrap_or(0);
            }
        }
    }
    CacheStats { entries, bytes }
}

/// Reads detailed statistics across both build artifacts and `.syla-cache/modules/`.
#[cfg(test)]
pub fn detailed_stats(root: &Path) -> DetailedCacheStats {
    let base = stats(root);
    let mdir = root.join(CACHE_DIR).join(MODULES_SUBDIR);
    let mut parsed_entries = 0usize;
    let mut ir_entries = 0usize;
    let mut module_bytes = 0u64;
    if let Ok(read) = fs::read_dir(mdir) {
        for entry in read.filter_map(Result::ok) {
            let path = entry.path();
            let sz = entry.metadata().map(|m| m.len()).unwrap_or(0);
            if path.extension().is_some_and(|e| e == "parsed") {
                parsed_entries += 1;
                module_bytes += sz;
            } else if path.extension().is_some_and(|e| e == "ir") {
                ir_entries += 1;
                module_bytes += sz;
            }
        }
    }
    DetailedCacheStats {
        build_entries: base.entries,
        build_bytes: base.bytes,
        parsed_entries,
        ir_entries,
        module_bytes,
    }
}

/// Removes every cache entry (build + per-module) for a project root, returning
/// the count of build entries removed.
pub fn clear(root: &Path) -> Result<usize, String> {
    let dir = root.join(CACHE_DIR);
    let read = match fs::read_dir(&dir) {
        Ok(r) => r,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(0),
        Err(e) => return Err(format!("Cannot read `{}`: {}", dir.display(), e)),
    };
    let mut removed = 0;
    for entry in read.filter_map(Result::ok) {
        let path = entry.path();
        if path.extension().is_some_and(|e| e == "bin" || e == "meta" || e == "tmp") {
            fs::remove_file(&path)
                .map_err(|e| format!("Cannot remove `{}`: {}", path.display(), e))?;
            if path.extension().is_some_and(|e| e == "bin") {
                removed += 1;
            }
        }
    }
    let mdir = dir.join(MODULES_SUBDIR);
    if let Ok(mread) = fs::read_dir(&mdir) {
        for entry in mread.filter_map(Result::ok) {
            let p = entry.path();
            if p.extension()
                .is_some_and(|e| e == "parsed" || e == "ir" || e == "tmp")
            {
                let _ = fs::remove_file(p);
            }
        }
    }
    Ok(removed)
}

fn compiler_identity_string() -> String {
    let mut out = format!(
        "{}:{}:{}",
        env!("CARGO_PKG_VERSION"),
        std::env::consts::OS,
        std::env::consts::ARCH
    );
    if let Some(meta) = std::env::current_exe()
        .ok()
        .and_then(|exe| fs::metadata(exe).ok())
    {
        out.push(':');
        out.push_str(&meta.len().to_string());
        if let Ok(modified) = meta.modified()
            && let Ok(d) = modified.duration_since(UNIX_EPOCH)
        {
            out.push(':');
            out.push_str(&d.as_nanos().to_string());
        }
    }
    out
}

fn tool_output(program: &str, args: &[&str]) -> String {
    Command::new(program)
        .args(args)
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .unwrap_or_default()
}

fn replace_file(from: &Path, to: &Path) -> Result<(), String> {
    if fs::rename(from, to).is_ok() {
        return Ok(());
    }
    let _ = fs::remove_file(to);
    fs::rename(from, to).map_err(|e| format!("Cannot install cache entry: {}", e))
}

// ---- Binary Codec with Trailing SHA-256 Integrity ----

struct BinWriter {
    buf: Vec<u8>,
}

impl BinWriter {
    fn new(magic: &[u8; 8]) -> Self {
        let mut buf = Vec::with_capacity(512);
        buf.extend_from_slice(magic);
        Self { buf }
    }

    fn u8(&mut self, v: u8) {
        self.buf.push(v);
    }

    fn bool(&mut self, v: bool) {
        self.buf.push(if v { 1 } else { 0 });
    }

    fn u32(&mut self, v: u32) {
        self.buf.extend_from_slice(&v.to_le_bytes());
    }

    fn u64(&mut self, v: u64) {
        self.buf.extend_from_slice(&v.to_le_bytes());
    }

    fn i64(&mut self, v: i64) {
        self.buf.extend_from_slice(&v.to_le_bytes());
    }

    fn usize(&mut self, v: usize) {
        self.u64(v as u64);
    }

    fn f64(&mut self, v: f64) {
        self.u64(v.to_bits());
    }

    fn char(&mut self, c: char) {
        self.u32(u32::from(c));
    }

    fn str(&mut self, s: &str) {
        self.usize(s.len());
        self.buf.extend_from_slice(s.as_bytes());
    }

    fn opt_str(&mut self, s: Option<&str>) {
        match s {
            Some(val) => {
                self.u8(1);
                self.str(val);
            }
            None => self.u8(0),
        }
    }

    fn finish(mut self) -> Vec<u8> {
        let digest = sha256(&self.buf);
        self.buf.extend_from_slice(&digest);
        self.buf
    }
}

struct BinReader<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> BinReader<'a> {
    fn verify_and_new(raw: &'a [u8], magic: &[u8; 8]) -> Option<Self> {
        if raw.len() < magic.len() + 32 || raw.len() > MAX_BLOB_BYTES {
            return None;
        }
        let split = raw.len() - 32;
        let (payload, sig) = (&raw[..split], &raw[split..]);
        if !payload.starts_with(magic) {
            return None;
        }
        if sha256(payload) != sig {
            return None;
        }
        Some(Self {
            bytes: payload,
            pos: magic.len(),
        })
    }

    fn is_eof(&self) -> bool {
        self.pos == self.bytes.len()
    }

    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let end = self.pos.checked_add(n)?;
        if end > self.bytes.len() {
            return None;
        }
        let slice = &self.bytes[self.pos..end];
        self.pos = end;
        Some(slice)
    }

    fn u8(&mut self) -> Option<u8> {
        Some(self.take(1)?[0])
    }

    fn bool(&mut self) -> Option<bool> {
        match self.u8()? {
            0 => Some(false),
            1 => Some(true),
            _ => None,
        }
    }

    fn u32(&mut self) -> Option<u32> {
        let b: [u8; 4] = self.take(4)?.try_into().ok()?;
        Some(u32::from_le_bytes(b))
    }

    fn u64(&mut self) -> Option<u64> {
        let b: [u8; 8] = self.take(8)?.try_into().ok()?;
        Some(u64::from_le_bytes(b))
    }

    fn i64(&mut self) -> Option<i64> {
        let b: [u8; 8] = self.take(8)?.try_into().ok()?;
        Some(i64::from_le_bytes(b))
    }

    fn usize(&mut self) -> Option<usize> {
        let v = self.u64()?;
        usize::try_from(v).ok()
    }

    fn count(&mut self) -> Option<usize> {
        let n = self.usize()?;
        if n > MAX_COLLECTION_LEN {
            return None;
        }
        Some(n)
    }

    fn f64(&mut self) -> Option<f64> {
        Some(f64::from_bits(self.u64()?))
    }

    fn char(&mut self) -> Option<char> {
        char::from_u32(self.u32()?)
    }

    fn str(&mut self) -> Option<String> {
        let len = self.usize()?;
        if len > MAX_BLOB_BYTES {
            return None;
        }
        let raw = self.take(len)?;
        std::str::from_utf8(raw).ok().map(str::to_string)
    }

    fn opt_str(&mut self) -> Option<Option<String>> {
        match self.u8()? {
            0 => Some(None),
            1 => Some(Some(self.str()?)),
            _ => None,
        }
    }
}

fn write_span(w: &mut BinWriter, s: Span) {
    w.u32(s.file_id.0);
    w.usize(s.start);
    w.usize(s.end);
}

fn read_span(r: &mut BinReader<'_>) -> Option<Span> {
    Some(Span::new(FileId(r.u32()?), r.usize()?, r.usize()?))
}

fn write_diagnostic(w: &mut BinWriter, d: &Diagnostic) {
    w.str(&d.code);
    w.u8(match d.severity {
        Severity::Error => 0,
        Severity::Warning => 1,
        Severity::Note => 2,
    });
    w.str(&d.title);
    w.str(&d.message);
    write_span(w, d.span);
    w.usize(d.labels.len());
    for lbl in &d.labels {
        write_span(w, lbl.span);
        w.str(&lbl.message);
    }
    w.opt_str(d.help.as_deref());
    w.usize(d.notes.len());
    for n in &d.notes {
        w.str(n);
    }
}

fn read_diagnostic(r: &mut BinReader<'_>) -> Option<Diagnostic> {
    let code = r.str()?;
    let severity = match r.u8()? {
        0 => Severity::Error,
        1 => Severity::Warning,
        2 => Severity::Note,
        _ => return None,
    };
    let title = r.str()?;
    let message = r.str()?;
    let span = read_span(r)?;
    let n_labels = r.count()?;
    let mut labels = Vec::with_capacity(n_labels.min(256));
    for _ in 0..n_labels {
        labels.push(Label {
            span: read_span(r)?,
            message: r.str()?,
        });
    }
    let help = r.opt_str()?;
    let n_notes = r.count()?;
    let mut notes = Vec::with_capacity(n_notes.min(256));
    for _ in 0..n_notes {
        notes.push(r.str()?);
    }
    Some(Diagnostic {
        code,
        severity,
        title,
        message,
        span,
        labels,
        help,
        notes,
    })
}

fn write_token_kind(w: &mut BinWriter, k: &TokenKind) -> Result<(), String> {
    let tag: u8 = match k {
        TokenKind::IntLit(v) => {
            w.u8(0);
            w.i64(*v);
            return Ok(());
        }
        TokenKind::FloatLit(v) => {
            w.u8(1);
            w.f64(*v);
            return Ok(());
        }
        TokenKind::StringLit(s) => {
            w.u8(2);
            w.str(s);
            return Ok(());
        }
        TokenKind::CharLit(c) => {
            w.u8(3);
            w.char(*c);
            return Ok(());
        }
        TokenKind::BoolLit(b) => {
            w.u8(4);
            w.bool(*b);
            return Ok(());
        }
        TokenKind::NothingLit => 5,
        TokenKind::Ident(s) => {
            w.u8(6);
            w.str(s);
            return Ok(());
        }
        TokenKind::KwLet => 7,
        TokenKind::KwSet => 8,
        TokenKind::KwCalculate => 9,
        TokenKind::KwYield => 10,
        TokenKind::KwPrint => 11,
        TokenKind::KwIf => 12,
        TokenKind::KwThen => 13,
        TokenKind::KwElse => 14,
        TokenKind::KwWhile => 15,
        TokenKind::KwFor => 16,
        TokenKind::KwRepeat => 17,
        TokenKind::KwDo => 18,
        TokenKind::KwEnd => 19,
        TokenKind::KwReturn => 20,
        TokenKind::KwBreak => 21,
        TokenKind::KwContinue => 22,
        TokenKind::KwDefine => 23,
        TokenKind::KwFn => 24,
        TokenKind::KwStruct => 25,
        TokenKind::KwEnum => 26,
        TokenKind::KwImpl => 27,
        TokenKind::KwMatch => 28,
        TokenKind::KwCase => 29,
        TokenKind::KwUse => 30,
        TokenKind::KwImport => 31,
        TokenKind::KwModule => 32,
        TokenKind::KwRequire => 33,
        TokenKind::KwExtend => 34,
        TokenKind::KwExtern => 35,
        TokenKind::KwEdition => 36,
        TokenKind::KwTest => 37,
        TokenKind::KwAssert => 38,
        TokenKind::KwMut => 39,
        TokenKind::KwConst => 40,
        TokenKind::KwSpawn => 41,
        TokenKind::KwAwait => 42,
        TokenKind::KwAnd => 43,
        TokenKind::KwOr => 44,
        TokenKind::KwNot => 45,
        TokenKind::Plus => 46,
        TokenKind::Minus => 47,
        TokenKind::Star => 48,
        TokenKind::Slash => 49,
        TokenKind::Percent => 50,
        TokenKind::Power => 51,
        TokenKind::Eq => 52,
        TokenKind::PlusEq => 53,
        TokenKind::MinusEq => 54,
        TokenKind::StarEq => 55,
        TokenKind::SlashEq => 56,
        TokenKind::PercentEq => 57,
        TokenKind::EqEq => 58,
        TokenKind::NotEq => 59,
        TokenKind::Lt => 60,
        TokenKind::LtEq => 61,
        TokenKind::Gt => 62,
        TokenKind::GtEq => 63,
        TokenKind::AndAnd => 64,
        TokenKind::OrOr => 65,
        TokenKind::Bang => 66,
        TokenKind::Amp => 67,
        TokenKind::Pipe => 68,
        TokenKind::PipeGt => 69,
        TokenKind::Question => 70,
        TokenKind::Arrow => 71,
        TokenKind::FatArrow => 72,
        TokenKind::ColonColon => 73,
        TokenKind::DotDotEq => 74,
        TokenKind::DotDot => 75,
        TokenKind::Dot => 76,
        TokenKind::Comma => 77,
        TokenKind::Colon => 78,
        TokenKind::Semicolon => 79,
        TokenKind::LParen => 80,
        TokenKind::RParen => 81,
        TokenKind::LBracket => 82,
        TokenKind::RBracket => 83,
        TokenKind::LBrace => 84,
        TokenKind::RBrace => 85,
        TokenKind::Newline => 86,
        TokenKind::Eof => 87,
        #[allow(unreachable_patterns)]
        _ => return Err("unsupported TokenKind variant for module cache".into()),
    };
    w.u8(tag);
    Ok(())
}

fn read_token_kind(r: &mut BinReader<'_>) -> Option<TokenKind> {
    Some(match r.u8()? {
        0 => TokenKind::IntLit(r.i64()?),
        1 => TokenKind::FloatLit(r.f64()?),
        2 => TokenKind::StringLit(r.str()?),
        3 => TokenKind::CharLit(r.char()?),
        4 => TokenKind::BoolLit(r.bool()?),
        5 => TokenKind::NothingLit,
        6 => TokenKind::Ident(r.str()?),
        7 => TokenKind::KwLet,
        8 => TokenKind::KwSet,
        9 => TokenKind::KwCalculate,
        10 => TokenKind::KwYield,
        11 => TokenKind::KwPrint,
        12 => TokenKind::KwIf,
        13 => TokenKind::KwThen,
        14 => TokenKind::KwElse,
        15 => TokenKind::KwWhile,
        16 => TokenKind::KwFor,
        17 => TokenKind::KwRepeat,
        18 => TokenKind::KwDo,
        19 => TokenKind::KwEnd,
        20 => TokenKind::KwReturn,
        21 => TokenKind::KwBreak,
        22 => TokenKind::KwContinue,
        23 => TokenKind::KwDefine,
        24 => TokenKind::KwFn,
        25 => TokenKind::KwStruct,
        26 => TokenKind::KwEnum,
        27 => TokenKind::KwImpl,
        28 => TokenKind::KwMatch,
        29 => TokenKind::KwCase,
        30 => TokenKind::KwUse,
        31 => TokenKind::KwImport,
        32 => TokenKind::KwModule,
        33 => TokenKind::KwRequire,
        34 => TokenKind::KwExtend,
        35 => TokenKind::KwExtern,
        36 => TokenKind::KwEdition,
        37 => TokenKind::KwTest,
        38 => TokenKind::KwAssert,
        39 => TokenKind::KwMut,
        40 => TokenKind::KwConst,
        41 => TokenKind::KwSpawn,
        42 => TokenKind::KwAwait,
        43 => TokenKind::KwAnd,
        44 => TokenKind::KwOr,
        45 => TokenKind::KwNot,
        46 => TokenKind::Plus,
        47 => TokenKind::Minus,
        48 => TokenKind::Star,
        49 => TokenKind::Slash,
        50 => TokenKind::Percent,
        51 => TokenKind::Power,
        52 => TokenKind::Eq,
        53 => TokenKind::PlusEq,
        54 => TokenKind::MinusEq,
        55 => TokenKind::StarEq,
        56 => TokenKind::SlashEq,
        57 => TokenKind::PercentEq,
        58 => TokenKind::EqEq,
        59 => TokenKind::NotEq,
        60 => TokenKind::Lt,
        61 => TokenKind::LtEq,
        62 => TokenKind::Gt,
        63 => TokenKind::GtEq,
        64 => TokenKind::AndAnd,
        65 => TokenKind::OrOr,
        66 => TokenKind::Bang,
        67 => TokenKind::Amp,
        68 => TokenKind::Pipe,
        69 => TokenKind::PipeGt,
        70 => TokenKind::Question,
        71 => TokenKind::Arrow,
        72 => TokenKind::FatArrow,
        73 => TokenKind::ColonColon,
        74 => TokenKind::DotDotEq,
        75 => TokenKind::DotDot,
        76 => TokenKind::Dot,
        77 => TokenKind::Comma,
        78 => TokenKind::Colon,
        79 => TokenKind::Semicolon,
        80 => TokenKind::LParen,
        81 => TokenKind::RParen,
        82 => TokenKind::LBracket,
        83 => TokenKind::RBracket,
        84 => TokenKind::LBrace,
        85 => TokenKind::RBrace,
        86 => TokenKind::Newline,
        87 => TokenKind::Eof,
        _ => return None,
    })
}

fn encode_parsed_module(m: &CachedParsedModule) -> Result<Vec<u8>, String> {
    let mut w = BinWriter::new(PARSED_MAGIC);
    w.u32(MODULE_SCHEMA_VERSION);
    w.str(&compiler_identity_string());
    w.str(&m.module_key);
    w.str(&m.content_sha256);
    w.opt_str(m.edition.as_deref());

    w.usize(m.local_imports.len());
    for imp in &m.local_imports {
        w.usize(imp.path.len());
        for seg in &imp.path {
            w.str(seg);
        }
        w.opt_str(imp.alias.as_deref());
        w.usize(imp.span_start);
        w.usize(imp.span_end);
    }

    w.usize(m.tokens.len());
    for t in &m.tokens {
        write_token_kind(&mut w, &t.kind)?;
        w.str(&t.lexeme);
        write_span(&mut w, t.span);
    }

    w.usize(m.comments.len());
    for c in &m.comments {
        w.str(&c.text);
        write_span(&mut w, c.span);
        w.bool(c.own_line);
        match c.prev_code_end {
            Some(v) => {
                w.u8(1);
                w.usize(v);
            }
            None => w.u8(0),
        }
    }

    w.usize(m.lex_diagnostics.len());
    for d in &m.lex_diagnostics {
        write_diagnostic(&mut w, d);
    }

    w.usize(m.parse_diagnostics.len());
    for d in &m.parse_diagnostics {
        write_diagnostic(&mut w, d);
    }

    Ok(w.finish())
}

fn decode_parsed_module(
    raw: &[u8],
    expected_module_key: &str,
    expected_content_sha256: &str,
) -> Option<CachedParsedModule> {
    let mut r = BinReader::verify_and_new(raw, PARSED_MAGIC)?;
    if r.u32()? != MODULE_SCHEMA_VERSION {
        return None;
    }
    if r.str()? != compiler_identity_string() {
        return None;
    }
    let module_key = r.str()?;
    let content_sha256 = r.str()?;
    if module_key != expected_module_key || content_sha256 != expected_content_sha256 {
        return None;
    }
    let edition = r.opt_str()?;

    let n_imp = r.count()?;
    let mut local_imports = Vec::with_capacity(n_imp.min(256));
    for _ in 0..n_imp {
        let n_seg = r.count()?;
        let mut path = Vec::with_capacity(n_seg.min(64));
        for _ in 0..n_seg {
            path.push(r.str()?);
        }
        let alias = r.opt_str()?;
        let span_start = r.usize()?;
        let span_end = r.usize()?;
        local_imports.push(CachedImportSpec {
            path,
            alias,
            span_start,
            span_end,
        });
    }

    let n_toks = r.count()?;
    let mut tokens = Vec::with_capacity(n_toks.min(4096));
    for _ in 0..n_toks {
        tokens.push(Token {
            kind: read_token_kind(&mut r)?,
            lexeme: r.str()?,
            span: read_span(&mut r)?,
        });
    }

    let n_comments = r.count()?;
    let mut comments = Vec::with_capacity(n_comments.min(512));
    for _ in 0..n_comments {
        let text = r.str()?;
        let span = read_span(&mut r)?;
        let own_line = r.bool()?;
        let prev_code_end = match r.u8()? {
            0 => None,
            1 => Some(r.usize()?),
            _ => return None,
        };
        comments.push(Comment {
            text,
            span,
            own_line,
            prev_code_end,
        });
    }

    let n_lex = r.count()?;
    let mut lex_diagnostics = Vec::with_capacity(n_lex.min(128));
    for _ in 0..n_lex {
        lex_diagnostics.push(read_diagnostic(&mut r)?);
    }

    let n_parse = r.count()?;
    let mut parse_diagnostics = Vec::with_capacity(n_parse.min(128));
    for _ in 0..n_parse {
        parse_diagnostics.push(read_diagnostic(&mut r)?);
    }

    if !r.is_eof() {
        return None;
    }
    Some(CachedParsedModule {
        module_key,
        content_sha256,
        edition,
        local_imports,
        tokens,
        comments,
        lex_diagnostics,
        parse_diagnostics,
    })
}

fn write_binop(w: &mut BinWriter, op: BinaryOp) {
    w.u8(match op {
        BinaryOp::Add => 0,
        BinaryOp::Sub => 1,
        BinaryOp::Mul => 2,
        BinaryOp::Div => 3,
        BinaryOp::Mod => 4,
        BinaryOp::Pow => 5,
        BinaryOp::Eq => 6,
        BinaryOp::NotEq => 7,
        BinaryOp::Lt => 8,
        BinaryOp::LtEq => 9,
        BinaryOp::Gt => 10,
        BinaryOp::GtEq => 11,
        BinaryOp::And => 12,
        BinaryOp::Or => 13,
    });
}

fn read_binop(r: &mut BinReader<'_>) -> Option<BinaryOp> {
    Some(match r.u8()? {
        0 => BinaryOp::Add,
        1 => BinaryOp::Sub,
        2 => BinaryOp::Mul,
        3 => BinaryOp::Div,
        4 => BinaryOp::Mod,
        5 => BinaryOp::Pow,
        6 => BinaryOp::Eq,
        7 => BinaryOp::NotEq,
        8 => BinaryOp::Lt,
        9 => BinaryOp::LtEq,
        10 => BinaryOp::Gt,
        11 => BinaryOp::GtEq,
        12 => BinaryOp::And,
        13 => BinaryOp::Or,
        _ => return None,
    })
}

fn write_ir_instr(w: &mut BinWriter, instr: &IrInstr) -> Result<(), String> {
    match instr {
        IrInstr::LoadConst { dst, value } => {
            w.u8(0);
            w.usize(*dst);
            match value {
                IrConst::Int(v) => {
                    w.u8(0);
                    w.i64(*v);
                }
                IrConst::Float(v) => {
                    w.u8(1);
                    w.f64(*v);
                }
                IrConst::Bool(b) => {
                    w.u8(2);
                    w.bool(*b);
                }
                IrConst::Char(c) => {
                    w.u8(3);
                    w.char(*c);
                }
                IrConst::String(s) => {
                    w.u8(4);
                    w.str(s);
                }
                IrConst::Nothing => w.u8(5),
            }
        }
        IrInstr::Copy { dst, src } => {
            w.u8(1);
            w.usize(*dst);
            w.usize(*src);
        }
        IrInstr::Move { dst, src } => {
            w.u8(2);
            w.usize(*dst);
            w.usize(*src);
        }
        IrInstr::Borrow { dst, src, mutable } => {
            w.u8(3);
            w.usize(*dst);
            w.usize(*src);
            w.bool(*mutable);
        }
        IrInstr::Clone { dst, src } => {
            w.u8(4);
            w.usize(*dst);
            w.usize(*src);
        }
        IrInstr::BinOp {
            dst,
            op,
            left,
            right,
        } => {
            w.u8(5);
            w.usize(*dst);
            write_binop(w, *op);
            w.usize(*left);
            w.usize(*right);
        }
        IrInstr::UnaryOp { dst, op, src } => {
            w.u8(6);
            w.usize(*dst);
            w.u8(match op {
                UnaryOp::Neg => 0,
                UnaryOp::Not => 1,
            });
            w.usize(*src);
        }
        IrInstr::Cast { dst, src, target } => {
            w.u8(7);
            w.usize(*dst);
            w.usize(*src);
            w.u8(match target {
                CastKind::Int => 0,
                CastKind::Float => 1,
                CastKind::Bool => 2,
                CastKind::String => 3,
                CastKind::Char => 4,
            });
        }
        IrInstr::MakeList { dst, items } => {
            w.u8(8);
            w.usize(*dst);
            w.usize(items.len());
            for r in items {
                w.usize(*r);
            }
        }
        IrInstr::MakeMap { dst, pairs } => {
            w.u8(9);
            w.usize(*dst);
            w.usize(pairs.len());
            for (k, v) in pairs {
                w.usize(*k);
                w.usize(*v);
            }
        }
        IrInstr::MakeTuple { dst, items } => {
            w.u8(10);
            w.usize(*dst);
            w.usize(items.len());
            for r in items {
                w.usize(*r);
            }
        }
        IrInstr::MakeRecord { dst, name, fields } => {
            w.u8(11);
            w.usize(*dst);
            w.str(name);
            w.usize(fields.len());
            for (fnm, r) in fields {
                w.str(fnm);
                w.usize(*r);
            }
        }
        IrInstr::MakeVariant {
            dst,
            choice,
            variant,
            payload,
        } => {
            w.u8(12);
            w.usize(*dst);
            w.str(choice);
            w.str(variant);
            w.usize(payload.len());
            for r in payload {
                w.usize(*r);
            }
        }
        IrInstr::MakeClosure {
            dst,
            fn_name,
            captures,
        } => {
            w.u8(13);
            w.usize(*dst);
            w.str(fn_name);
            w.usize(captures.len());
            for r in captures {
                w.usize(*r);
            }
        }
        IrInstr::GetField { dst, obj, field } => {
            w.u8(14);
            w.usize(*dst);
            w.usize(*obj);
            w.str(field);
        }
        IrInstr::SetField { obj, field, value } => {
            w.u8(15);
            w.usize(*obj);
            w.str(field);
            w.usize(*value);
        }
        IrInstr::GetIndex { dst, obj, index } => {
            w.u8(16);
            w.usize(*dst);
            w.usize(*obj);
            w.usize(*index);
        }
        IrInstr::SetIndex { obj, index, value } => {
            w.u8(17);
            w.usize(*obj);
            w.usize(*index);
            w.usize(*value);
        }
        IrInstr::IsVariant { dst, src, variant } => {
            w.u8(18);
            w.usize(*dst);
            w.usize(*src);
            w.str(variant);
        }
        IrInstr::UnwrapVariantField { dst, src, index } => {
            w.u8(19);
            w.usize(*dst);
            w.usize(*src);
            w.usize(*index);
        }
        IrInstr::UnwrapOrReturn { dst, src } => {
            w.u8(20);
            w.usize(*dst);
            w.usize(*src);
        }
        IrInstr::Call { dst, callee, args } => {
            w.u8(21);
            w.usize(*dst);
            match callee {
                CallTarget::Named(name) => {
                    w.u8(0);
                    w.str(name);
                }
                CallTarget::Dynamic(reg) => {
                    w.u8(1);
                    w.usize(*reg);
                }
            }
            w.usize(args.len());
            for r in args {
                w.usize(*r);
            }
        }
        IrInstr::CallMethod {
            dst,
            receiver,
            method,
            args,
        } => {
            w.u8(22);
            w.usize(*dst);
            w.usize(*receiver);
            w.str(method);
            w.usize(args.len());
            for r in args {
                w.usize(*r);
            }
        }
        IrInstr::Spawn {
            dst,
            fn_name,
            captures,
        } => {
            w.u8(23);
            w.usize(*dst);
            w.str(fn_name);
            w.usize(captures.len());
            for r in captures {
                w.usize(*r);
            }
        }
        IrInstr::Await { dst, task } => {
            w.u8(24);
            w.usize(*dst);
            w.usize(*task);
        }
        IrInstr::Yield { src } => {
            w.u8(25);
            w.usize(*src);
        }
        IrInstr::Assert { cond, message } => {
            w.u8(26);
            w.usize(*cond);
            w.opt_str(message.as_deref());
        }
        IrInstr::Drop { reg } => {
            w.u8(27);
            w.usize(*reg);
        }
        IrInstr::Nop => w.u8(28),
        #[allow(unreachable_patterns)]
        _ => return Err("unsupported IrInstr variant for module cache".into()),
    }
    Ok(())
}

fn read_reg_vec(r: &mut BinReader<'_>) -> Option<Vec<usize>> {
    let n = r.count()?;
    let mut out = Vec::with_capacity(n.min(256));
    for _ in 0..n {
        out.push(r.usize()?);
    }
    Some(out)
}

fn read_ir_instr(r: &mut BinReader<'_>) -> Option<IrInstr> {
    Some(match r.u8()? {
        0 => {
            let dst = r.usize()?;
            let value = match r.u8()? {
                0 => IrConst::Int(r.i64()?),
                1 => IrConst::Float(r.f64()?),
                2 => IrConst::Bool(r.bool()?),
                3 => IrConst::Char(r.char()?),
                4 => IrConst::String(r.str()?),
                5 => IrConst::Nothing,
                _ => return None,
            };
            IrInstr::LoadConst { dst, value }
        }
        1 => IrInstr::Copy {
            dst: r.usize()?,
            src: r.usize()?,
        },
        2 => IrInstr::Move {
            dst: r.usize()?,
            src: r.usize()?,
        },
        3 => IrInstr::Borrow {
            dst: r.usize()?,
            src: r.usize()?,
            mutable: r.bool()?,
        },
        4 => IrInstr::Clone {
            dst: r.usize()?,
            src: r.usize()?,
        },
        5 => IrInstr::BinOp {
            dst: r.usize()?,
            op: read_binop(r)?,
            left: r.usize()?,
            right: r.usize()?,
        },
        6 => IrInstr::UnaryOp {
            dst: r.usize()?,
            op: match r.u8()? {
                0 => UnaryOp::Neg,
                1 => UnaryOp::Not,
                _ => return None,
            },
            src: r.usize()?,
        },
        7 => IrInstr::Cast {
            dst: r.usize()?,
            src: r.usize()?,
            target: match r.u8()? {
                0 => CastKind::Int,
                1 => CastKind::Float,
                2 => CastKind::Bool,
                3 => CastKind::String,
                4 => CastKind::Char,
                _ => return None,
            },
        },
        8 => IrInstr::MakeList {
            dst: r.usize()?,
            items: read_reg_vec(r)?,
        },
        9 => {
            let dst = r.usize()?;
            let n = r.count()?;
            let mut pairs = Vec::with_capacity(n.min(256));
            for _ in 0..n {
                pairs.push((r.usize()?, r.usize()?));
            }
            IrInstr::MakeMap { dst, pairs }
        }
        10 => IrInstr::MakeTuple {
            dst: r.usize()?,
            items: read_reg_vec(r)?,
        },
        11 => {
            let dst = r.usize()?;
            let name = r.str()?;
            let n = r.count()?;
            let mut fields = Vec::with_capacity(n.min(128));
            for _ in 0..n {
                fields.push((r.str()?, r.usize()?));
            }
            IrInstr::MakeRecord { dst, name, fields }
        }
        12 => IrInstr::MakeVariant {
            dst: r.usize()?,
            choice: r.str()?,
            variant: r.str()?,
            payload: read_reg_vec(r)?,
        },
        13 => IrInstr::MakeClosure {
            dst: r.usize()?,
            fn_name: r.str()?,
            captures: read_reg_vec(r)?,
        },
        14 => IrInstr::GetField {
            dst: r.usize()?,
            obj: r.usize()?,
            field: r.str()?,
        },
        15 => IrInstr::SetField {
            obj: r.usize()?,
            field: r.str()?,
            value: r.usize()?,
        },
        16 => IrInstr::GetIndex {
            dst: r.usize()?,
            obj: r.usize()?,
            index: r.usize()?,
        },
        17 => IrInstr::SetIndex {
            obj: r.usize()?,
            index: r.usize()?,
            value: r.usize()?,
        },
        18 => IrInstr::IsVariant {
            dst: r.usize()?,
            src: r.usize()?,
            variant: r.str()?,
        },
        19 => IrInstr::UnwrapVariantField {
            dst: r.usize()?,
            src: r.usize()?,
            index: r.usize()?,
        },
        20 => IrInstr::UnwrapOrReturn {
            dst: r.usize()?,
            src: r.usize()?,
        },
        21 => {
            let dst = r.usize()?;
            let callee = match r.u8()? {
                0 => CallTarget::Named(r.str()?),
                1 => CallTarget::Dynamic(r.usize()?),
                _ => return None,
            };
            let args = read_reg_vec(r)?;
            IrInstr::Call { dst, callee, args }
        }
        22 => IrInstr::CallMethod {
            dst: r.usize()?,
            receiver: r.usize()?,
            method: r.str()?,
            args: read_reg_vec(r)?,
        },
        23 => IrInstr::Spawn {
            dst: r.usize()?,
            fn_name: r.str()?,
            captures: read_reg_vec(r)?,
        },
        24 => IrInstr::Await {
            dst: r.usize()?,
            task: r.usize()?,
        },
        25 => IrInstr::Yield { src: r.usize()? },
        26 => IrInstr::Assert {
            cond: r.usize()?,
            message: r.opt_str()?,
        },
        27 => IrInstr::Drop { reg: r.usize()? },
        28 => IrInstr::Nop,
        _ => return None,
    })
}

fn write_terminator(w: &mut BinWriter, term: &Terminator) -> Result<(), String> {
    match term {
        Terminator::Jump(bb) => {
            w.u8(0);
            w.usize(*bb);
        }
        Terminator::Branch {
            cond,
            then_bb,
            else_bb,
        } => {
            w.u8(1);
            w.usize(*cond);
            w.usize(*then_bb);
            w.usize(*else_bb);
        }
        Terminator::Return(Some(reg)) => {
            w.u8(2);
            w.u8(1);
            w.usize(*reg);
        }
        Terminator::Return(None) => {
            w.u8(2);
            w.u8(0);
        }
        #[allow(unreachable_patterns)]
        _ => return Err("unsupported Terminator variant for module cache".into()),
    }
    Ok(())
}

fn read_terminator(r: &mut BinReader<'_>) -> Option<Terminator> {
    Some(match r.u8()? {
        0 => Terminator::Jump(r.usize()?),
        1 => Terminator::Branch {
            cond: r.usize()?,
            then_bb: r.usize()?,
            else_bb: r.usize()?,
        },
        2 => match r.u8()? {
            0 => Terminator::Return(None),
            1 => Terminator::Return(Some(r.usize()?)),
            _ => return None,
        },
        _ => return None,
    })
}

fn encode_ir_artifact(art: &CachedIrArtifact) -> Result<Vec<u8>, String> {
    let mut w = BinWriter::new(IR_MAGIC);
    w.u32(MODULE_SCHEMA_VERSION);
    w.str(&compiler_identity_string());
    w.str(&art.entry_key);
    w.str(&art.transitive_hash);
    w.str(&art.edition);
    w.str(&art.policy_hash);
    w.u8(if art.opt_level == OptLevel::None { 0 } else { 1 });

    w.usize(art.warnings.len());
    for d in &art.warnings {
        write_diagnostic(&mut w, d);
    }

    let ir = &art.ir;
    w.usize(ir.main_fn);
    w.usize(ir.functions.len());
    for f in &ir.functions {
        w.str(&f.name);
        w.usize(f.params.len());
        for p in &f.params {
            w.str(p);
        }
        w.usize(f.num_captures);
        w.usize(f.num_regs);
        w.usize(f.blocks.len());
        for bb in &f.blocks {
            w.usize(bb.id);
            w.usize(bb.instrs.len());
            for instr in &bb.instrs {
                write_ir_instr(&mut w, instr)?;
            }
            write_terminator(&mut w, &bb.terminator)?;
        }
    }

    let mut caps: Vec<&'static str> = ir
        .capabilities
        .iter()
        .map(|c| c.canonical_name())
        .collect();
    caps.sort_unstable();
    w.usize(caps.len());
    for c in caps {
        w.str(c);
    }

    w.usize(ir.extern_fns.len());
    for e in &ir.extern_fns {
        w.str(e);
    }

    w.usize(ir.extern_sigs.len());
    for es in &ir.extern_sigs {
        w.str(&es.name);
        w.str(&es.abi);
        w.opt_str(es.library.as_deref());
        w.usize(es.params.len());
        for p in &es.params {
            w.str(p);
        }
        w.usize(es.mut_params.len());
        for mp in &es.mut_params {
            w.bool(*mp);
        }
        w.str(&es.ret);
    }

    w.usize(ir.tests.len());
    for t in &ir.tests {
        w.str(&t.name);
        w.str(&t.fn_name);
    }

    w.usize(ir.exports.len());
    for ex in &ir.exports {
        w.str(&ex.name);
        w.usize(ex.params.len());
        for p in &ex.params {
            w.str(p);
        }
        w.str(&ex.ret);
    }

    Ok(w.finish())
}

fn decode_ir_artifact(
    raw: &[u8],
    expected_entry_key: &str,
    expected_transitive_hash: &str,
    expected_edition: &str,
    expected_policy_hash: &str,
    expected_opt: OptLevel,
) -> Option<CachedIrArtifact> {
    let mut r = BinReader::verify_and_new(raw, IR_MAGIC)?;
    if r.u32()? != MODULE_SCHEMA_VERSION {
        return None;
    }
    if r.str()? != compiler_identity_string() {
        return None;
    }
    let entry_key = r.str()?;
    let transitive_hash = r.str()?;
    let edition = r.str()?;
    let policy_hash = r.str()?;
    let opt_level = match r.u8()? {
        0 => OptLevel::None,
        1 => OptLevel::Standard,
        _ => return None,
    };
    if entry_key != expected_entry_key
        || transitive_hash != expected_transitive_hash
        || edition != expected_edition
        || policy_hash != expected_policy_hash
        || opt_level != expected_opt
    {
        return None;
    }

    let n_warn = r.count()?;
    let mut warnings = Vec::with_capacity(n_warn.min(64));
    for _ in 0..n_warn {
        warnings.push(read_diagnostic(&mut r)?);
    }

    let main_fn = r.usize()?;
    let n_fns = r.count()?;
    let mut functions = Vec::with_capacity(n_fns.min(512));
    for _ in 0..n_fns {
        let name = r.str()?;
        let n_params = r.count()?;
        let mut params = Vec::with_capacity(n_params.min(64));
        for _ in 0..n_params {
            params.push(r.str()?);
        }
        let num_captures = r.usize()?;
        let num_regs = r.usize()?;
        let n_blocks = r.count()?;
        let mut blocks = Vec::with_capacity(n_blocks.min(256));
        for _ in 0..n_blocks {
            let id = r.usize()?;
            let n_instrs = r.count()?;
            let mut instrs = Vec::with_capacity(n_instrs.min(1024));
            for _ in 0..n_instrs {
                instrs.push(read_ir_instr(&mut r)?);
            }
            let terminator = read_terminator(&mut r)?;
            blocks.push(BasicBlock {
                id,
                instrs,
                terminator,
            });
        }
        functions.push(IrFunction {
            name,
            params,
            num_captures,
            num_regs,
            blocks,
        });
    }
    if !functions.is_empty() && main_fn >= functions.len() {
        return None;
    }

    let n_caps = r.count()?;
    let mut capabilities = HashSet::with_capacity(n_caps.min(32));
    for _ in 0..n_caps {
        let cname = r.str()?;
        capabilities.insert(Capability::from_name(&cname)?);
    }

    let n_ex = r.count()?;
    let mut extern_fns = Vec::with_capacity(n_ex.min(128));
    for _ in 0..n_ex {
        extern_fns.push(r.str()?);
    }

    let n_esigs = r.count()?;
    let mut extern_sigs = Vec::with_capacity(n_esigs.min(128));
    for _ in 0..n_esigs {
        let name = r.str()?;
        let abi = r.str()?;
        let library = r.opt_str()?;
        let n_p = r.count()?;
        let mut params = Vec::with_capacity(n_p.min(64));
        for _ in 0..n_p {
            params.push(r.str()?);
        }
        let n_mp = r.count()?;
        let mut mut_params = Vec::with_capacity(n_mp.min(64));
        for _ in 0..n_mp {
            mut_params.push(r.bool()?);
        }
        if params.len() != mut_params.len() {
            return None;
        }
        let ret = r.str()?;
        extern_sigs.push(IrExternFn {
            name,
            abi,
            library,
            params,
            mut_params,
            ret,
        });
    }

    let n_tests = r.count()?;
    let mut tests = Vec::with_capacity(n_tests.min(256));
    for _ in 0..n_tests {
        tests.push(IrTest {
            name: r.str()?,
            fn_name: r.str()?,
        });
    }

    let n_exports = r.count()?;
    let mut exports = Vec::with_capacity(n_exports.min(256));
    for _ in 0..n_exports {
        let name = r.str()?;
        let n_p = r.count()?;
        let mut params = Vec::with_capacity(n_p.min(64));
        for _ in 0..n_p {
            params.push(r.str()?);
        }
        let ret = r.str()?;
        exports.push(IrExportFn { name, params, ret });
    }

    if !r.is_eof() {
        return None;
    }

    let ir = IrModule {
        functions,
        main_fn,
        capabilities,
        extern_fns,
        extern_sigs,
        tests,
        exports,
    };
    if syla_ir::verify::verify(&ir).is_err() {
        return None;
    }

    Some(CachedIrArtifact {
        entry_key,
        transitive_hash,
        edition,
        policy_hash,
        opt_level,
        warnings,
        ir,
    })
}

/// Deterministic 128-bit FNV-1a hash rendered as 32 lowercase hex digits.
struct StableHasher {
    a: u64,
    b: u64,
}

impl StableHasher {
    fn new() -> Self {
        Self {
            a: 0xcbf2_9ce4_8422_2325,
            b: 0x8422_2325_cbf2_9ce4,
        }
    }

    fn write(&mut self, bytes: &[u8]) {
        for &byte in bytes {
            self.a ^= byte as u64;
            self.a = self.a.wrapping_mul(0x0000_0100_0000_01b3);
            self.b ^= (byte as u64).rotate_left(1) ^ 0xa5;
            self.b = self.b.wrapping_mul(0x0000_0100_0000_01b3).rotate_left(7);
        }
    }

    fn finish(&self) -> String {
        format!("{:016x}{:016x}", self.a, self.b)
    }
}

/// SHA-256 of the input bytes, lowercase hex. Self-contained (no dependencies).
pub fn sha256_hex(bytes: &[u8]) -> String {
    let digest = sha256(bytes);
    let mut out = String::with_capacity(64);
    for byte in digest {
        use std::fmt::Write as _;
        let _ = write!(out, "{:02x}", byte);
    }
    out
}

fn sha256(data: &[u8]) -> [u8; 32] {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
        0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
        0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
        0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
        0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
        0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
        0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
        0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
        0xc67178f2,
    ];
    let mut h: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
        0x5be0cd19,
    ];
    let mut message = data.to_vec();
    let bit_len = (data.len() as u64).wrapping_mul(8);
    message.push(0x80);
    while message.len() % 64 != 56 {
        message.push(0);
    }
    message.extend_from_slice(&bit_len.to_be_bytes());

    let (blocks, _) = message.as_chunks::<64>();
    for chunk in blocks {
        let mut w = [0u32; 64];
        let (words, _) = chunk.as_chunks::<4>();
        for (i, word) in words.iter().enumerate() {
            w[i] = u32::from_be_bytes(*word);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }
        let (mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh) =
            (h[0], h[1], h[2], h[3], h[4], h[5], h[6], h[7]);
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let temp1 = hh
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let temp2 = s0.wrapping_add(maj);
            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(temp1);
            d = c;
            c = b;
            b = a;
            a = temp1.wrapping_add(temp2);
        }
        h[0] = h[0].wrapping_add(a);
        h[1] = h[1].wrapping_add(b);
        h[2] = h[2].wrapping_add(c);
        h[3] = h[3].wrapping_add(d);
        h[4] = h[4].wrapping_add(e);
        h[5] = h[5].wrapping_add(f);
        h[6] = h[6].wrapping_add(g);
        h[7] = h[7].wrapping_add(hh);
    }
    let mut out = [0u8; 32];
    for (i, value) in h.iter().enumerate() {
        out[i * 4..i * 4 + 4].copy_from_slice(&value.to_be_bytes());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_proj(prefix: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!("{}_{}_{}", prefix, std::process::id(), nanos));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn sha256_known_vectors() {
        assert_eq!(
            sha256_hex(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(
            sha256_hex(b"The quick brown fox jumps over the lazy dog"),
            "d7a8fbb307d7809469ca9abcb0082e4f8d5651e46d3cdb762d02d0bf37c9e592"
        );
    }

    #[test]
    fn rejects_path_traversal_and_corrupt_cache_blobs() {
        let dir = temp_proj("syla_cache_sec_unit");
        let entry = dir.join("main.syla");
        fs::write(&entry, "Edition 2026.\nYield 42.\n").unwrap();
        let cache = BuildCache::for_entry(&entry, None).unwrap();

        for bad_key in [
            "",
            ".",
            "..",
            "../evil",
            "a/b",
            "a\\b",
            "k:1",
            "bad\0key",
            &"a".repeat(200),
        ] {
            assert!(cache.store(bad_key, "wasm", b"abc").is_err(), "accepted bad key {:?}", bad_key);
            assert!(cache.load(bad_key, "wasm").is_none());
            assert!(cache.load_parsed_module(bad_key, "main.syla", "00").is_none());
            assert!(
                cache
                    .load_ir_artifact(bad_key, "main.syla", "00", "2026", "00", OptLevel::Standard)
                    .is_none()
            );
        }

        // Valid store followed by deterministic corruption fuzz across .bin, .meta, .parsed, .ir
        let good_key = "0123456789abcdef0123456789abcdef";
        cache.store(good_key, "wasm", b"\x00asm\x01\x00\x00\x00").unwrap();
        assert_eq!(
            cache.load(good_key, "wasm").as_deref(),
            Some(b"\x00asm\x01\x00\x00\x00".as_slice())
        );

        let meta_path = cache.dir().join(format!("{}-wasm.meta", good_key));
        let orig_meta = fs::read_to_string(&meta_path).unwrap();
        // Mismatched schema
        fs::write(&meta_path, orig_meta.replacen(BUILD_SCHEMA, "syla-build-cache-v999", 1)).unwrap();
        assert!(cache.load(good_key, "wasm").is_none());
        // Extra trailing line
        fs::write(&meta_path, format!("{}extra\n", orig_meta)).unwrap();
        assert!(cache.load(good_key, "wasm").is_none());
        // Non-hex digest
        fs::write(&meta_path, format!("{}\n{}\nwasm\n8\n{}\n", BUILD_SCHEMA, good_key, "z".repeat(64))).unwrap();
        assert!(cache.load(good_key, "wasm").is_none());

        // Parsed & IR blob corruption & version/policy mismatch
        let src = "Edition 2026.\nYield 42.\n";
        let sha = sha256_hex(src.as_bytes());
        let (parsed, hit) = load_or_parse_module(Some(&cache), "main.syla", &sha, src, true, false);
        assert!(!hit);
        let (_, hit2) = load_or_parse_module(Some(&cache), "main.syla", &sha, src, true, false);
        assert!(hit2);
        let slot = BuildCache::parsed_slot_key("main.syla");
        let pfile = cache.modules_dir().join(format!("{}.parsed", slot));
        let orig_pbytes = fs::read(&pfile).unwrap();
        for mut_idx in 0..orig_pbytes.len().min(64) {
            let mut tampered = orig_pbytes.clone();
            tampered[mut_idx] ^= 0x5a;
            assert!(decode_parsed_module(&tampered, "main.syla", &sha).is_none());
        }
        // Truncated parsed blobs
        for trunc in [0usize, 4, 8, 16, orig_pbytes.len() - 1] {
            assert!(decode_parsed_module(&orig_pbytes[..trunc], "main.syla", &sha).is_none());
        }
        // Overwrite on disk and confirm load_parsed_module safely falls back to None
        fs::write(&pfile, &orig_pbytes[..orig_pbytes.len() / 2]).unwrap();
        assert!(cache.load_parsed_module(&slot, "main.syla", &sha).is_none());
        let _ = parsed;

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn transitive_graph_isolates_sibling_edits() {
        let dir = temp_proj("syla_cache_depgraph");
        fs::write(
            dir.join("d.syla"),
            "Edition 2026.\npublic fn base_d() -> Integer { return 10. }\n",
        )
        .unwrap();
        fs::write(
            dir.join("b.syla"),
            "Edition 2026.\nUse module d.\npublic fn fn_b() -> Integer { return base_d() + 5. }\n",
        )
        .unwrap();
        fs::write(
            dir.join("a.syla"),
            "Edition 2026.\nUse module b.\nYield fn_b().\n",
        )
        .unwrap();
        fs::write(
            dir.join("c.syla"),
            "Edition 2026.\nYield 777.\n",
        )
        .unwrap();

        let cache = BuildCache::for_entry(&dir.join("a.syla"), None).unwrap();
        let fp_a_1 = cache
            .fingerprint(&dir.join("a.syla"), "wasm", OptLevel::Standard, None)
            .unwrap();
        let fp_c_1 = cache
            .fingerprint(&dir.join("c.syla"), "wasm", OptLevel::Standard, None)
            .unwrap();

        // Editing sibling C does NOT change A's fingerprint!
        fs::write(dir.join("c.syla"), "Edition 2026.\nYield 888.\n").unwrap();
        let fp_a_2 = cache
            .fingerprint(&dir.join("a.syla"), "wasm", OptLevel::Standard, None)
            .unwrap();
        let fp_c_2 = cache
            .fingerprint(&dir.join("c.syla"), "wasm", OptLevel::Standard, None)
            .unwrap();
        assert_eq!(fp_a_1, fp_a_2, "Sibling edit must not invalidate A -> B -> D");
        assert_ne!(fp_c_1, fp_c_2, "Edited sibling C must invalidate itself");

        // Editing transitive dep D MUST invalidate A, without invalidating C!
        fs::write(
            dir.join("d.syla"),
            "Edition 2026.\npublic fn base_d() -> Integer { return 20. }\n",
        )
        .unwrap();
        let fp_a_3 = cache
            .fingerprint(&dir.join("a.syla"), "wasm", OptLevel::Standard, None)
            .unwrap();
        let fp_c_3 = cache
            .fingerprint(&dir.join("c.syla"), "wasm", OptLevel::Standard, None)
            .unwrap();
        assert_ne!(fp_a_2, fp_a_3, "Transitive dep D edit must invalidate A");
        assert_eq!(fp_c_2, fp_c_3, "Transitive dep D edit must not invalidate sibling C");

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn fuzz_cache_blob_decoders_zero_panic_bounded_latency() {
        use std::time::Instant;
        let start = Instant::now();
        let mut seed = 0xCA7E_F002_2026_0001u64;
        let mut next_u64 = || -> u64 {
            seed = seed.wrapping_add(0x9e37_79b9_7f4a_7c15);
            let mut z = seed;
            z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
            z ^ (z >> 31)
        };

        let sample_src =
            "Edition 2026.\nDefine function f(x: Integer) returning Integer:\nReturn x + 1.\nEnd.\n";
        let dir = temp_proj("syla_cache_fuzz_seed");
        let main_path = dir.join("main.syla");
        fs::write(&main_path, sample_src).unwrap();
        let cache = BuildCache::for_entry(&main_path, None).unwrap();
        let seed_hash = sha256_hex(sample_src.as_bytes());
        let (_parsed, _) = load_or_parse_module(Some(&cache), "main.syla", &seed_hash, sample_src, true, false);
        let slot = BuildCache::parsed_slot_key("main.syla");
        let real_parsed = fs::read(cache.modules_dir().join(format!("{}.parsed", slot))).unwrap();

        for i in 0..800usize {
            let len = (next_u64() as usize) % 256;
            let mut blob = vec![0u8; len];
            for b in &mut blob {
                *b = (next_u64() & 0xff) as u8;
            }
            if i % 4 == 0 && real_parsed.len() > 40 {
                // Keep valid magic prefix and recompute trailing SHA-256 over corrupted body
                let cut = (next_u64() as usize) % (real_parsed.len() - 32).max(16);
                let mut mutated = real_parsed[..cut.max(16)].to_vec();
                mutated.extend_from_slice(&blob);
                let digest = sha256(&mutated);
                mutated.extend_from_slice(&digest);
                blob = mutated;
            } else if i % 4 == 1 {
                // Synthesize matching magic + bad varint / u32::MAX collection count + valid SHA-256
                let mut synthesized = IR_MAGIC.to_vec();
                synthesized.extend_from_slice(&MODULE_SCHEMA_VERSION.to_le_bytes());
                let ident = compiler_identity_string();
                synthesized.extend_from_slice(&(ident.len() as u32).to_le_bytes());
                synthesized.extend_from_slice(ident.as_bytes());
                synthesized.extend_from_slice(&blob);
                let digest = sha256(&synthesized);
                synthesized.extend_from_slice(&digest);
                blob = synthesized;
            }

            let _ = decode_parsed_module(&blob, "main.syla", &seed_hash);
            let _ = decode_ir_artifact(&blob, "main.syla", &seed_hash, "2026", "pol", OptLevel::Standard);
            let s = String::from_utf8_lossy(&blob);
            let _ = validate_cache_key(&s);
        }

        let _ = fs::remove_dir_all(&dir);
        assert!(start.elapsed().as_secs_f64() < 10.0);
    }
}
