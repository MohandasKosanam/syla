//! Incremental build cache for `syla build`.
//!
//! The cache stores the emitted artifact keyed by a deterministic fingerprint of
//! everything that can change the artifact: the compiler version, the target,
//! the optimization level, the execution profile, the project manifest and every
//! `.syla` source file under the project root. Hashing the whole project source
//! tree is a deliberately conservative dependency set: it over-invalidates when
//! an unrelated source file changes, but it can never reuse a stale artifact
//! after a transitive module dependency changes.
//!
//! Soundness rules:
//!
//! - The cache is disabled for projects with external package dependencies
//!   (whose sources live outside the project root), and when timing output or
//!   `SYLA_NO_INCREMENTAL` is requested.
//! - Only clean compilations (no errors, no warnings) are stored, so a cache hit
//!   never suppresses a diagnostic that a clean build would have printed.
//! - Stored entries carry a schema version and an explicit byte length. A
//!   missing, truncated, mismatched or unreadable entry is treated as a miss.
//! - Writes go to a temporary file and are renamed into place, so a concurrent
//!   reader never observes a partially written artifact.
//! - The directory is pruned to a bounded number of entries.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::manifest::SylaManifest;
use syla_opt::OptLevel;

const SCHEMA: &str = "syla-build-cache-v1";
const CACHE_DIR: &str = ".syla-cache";
const MAX_ENTRIES: usize = 64;
const MAX_SOURCE_FILES: usize = 4096;

/// A project-local incremental build cache.
pub struct BuildCache {
    dir: PathBuf,
    root: PathBuf,
}

impl BuildCache {
    /// Creates a cache rooted at the project directory.
    ///
    /// Returns `None` when the project uses external package dependencies, whose
    /// sources are not covered by the project-root fingerprint.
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
        let dir = root.join(CACHE_DIR);
        Some(Self { dir, root })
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

    /// Deterministic fingerprint of the inputs that determine the artifact.
    pub fn fingerprint(
        &self,
        entry: &Path,
        target: &str,
        opt: OptLevel,
        execution_profile: Option<&str>,
    ) -> Result<String, String> {
        let mut hasher = StableHasher::new();
        hasher.write(SCHEMA.as_bytes());
        hasher.write(env!("CARGO_PKG_VERSION").as_bytes());
        hasher.write(target.as_bytes());
        hasher.write(if opt == OptLevel::None { b"o0" } else { b"o2" });
        hasher.write(execution_profile.unwrap_or("default").as_bytes());
        for manifest_name in ["syla.toml", "syla.lock"] {
            let path = self.root.join(manifest_name);
            if let Ok(bytes) = fs::read(&path) {
                hasher.write(manifest_name.as_bytes());
                hasher.write(&bytes);
            }
        }

        let mut files = Vec::new();
        collect_sources(&self.root, &self.root, &mut files, &mut 0)?;
        files.sort_by(|a, b| a.0.cmp(&b.0));
        for (rel, bytes) in &files {
            hasher.write(rel.as_bytes());
            hasher.write(&(bytes.len() as u64).to_le_bytes());
            hasher.write(bytes);
        }
        // The entry path itself is part of the key even when two projects share a
        // root, so two different entry files cannot collide.
        if let Ok(rel) = entry.strip_prefix(&self.root) {
            hasher.write(rel.to_string_lossy().as_bytes());
        }
        Ok(hasher.finish())
    }

    /// Loads a cached artifact, or `None` on any miss or corruption.
    pub fn load(&self, key: &str, target: &str) -> Option<Vec<u8>> {
        let base = self.entry_base(key, target);
        let meta = fs::read_to_string(base.with_extension("meta")).ok()?;
        let mut lines = meta.lines();
        if lines.next()? != SCHEMA {
            return None;
        }
        if lines.next()? != key || lines.next()? != target {
            return None;
        }
        let len: usize = lines.next()?.parse().ok()?;
        let bytes = fs::read(base.with_extension("bin")).ok()?;
        if bytes.len() != len {
            return None;
        }
        Some(bytes)
    }

    /// Stores an artifact atomically, then prunes the cache to its bound.
    pub fn store(&self, key: &str, target: &str, bytes: &[u8]) -> Result<(), String> {
        fs::create_dir_all(&self.dir)
            .map_err(|e| format!("Cannot create build cache `{}`: {}", self.dir.display(), e))?;
        let base = self.entry_base(key, target);
        let meta = base.with_extension("meta");
        let bin = base.with_extension("bin");

        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let tmp_bin = self.dir.join(format!(".{}.{}.tmp", key, nonce));
        let tmp_meta = self.dir.join(format!(".{}.{}.meta.tmp", key, nonce));

        let write = || -> Result<(), String> {
            let mut f = fs::File::create(&tmp_bin)
                .map_err(|e| format!("Cannot write cache entry: {}", e))?;
            f.write_all(bytes)
                .map_err(|e| format!("Cannot write cache entry: {}", e))?;
            f.sync_all()
                .map_err(|e| format!("Cannot flush cache entry: {}", e))?;
            let mut m = fs::File::create(&tmp_meta)
                .map_err(|e| format!("Cannot write cache metadata: {}", e))?;
            write!(m, "{}\n{}\n{}\n{}\n", SCHEMA, key, target, bytes.len())
                .map_err(|e| format!("Cannot write cache metadata: {}", e))?;
            m.sync_all()
                .map_err(|e| format!("Cannot flush cache metadata: {}", e))?;
            // Metadata last: a reader that sees metadata always sees the bytes.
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

    fn entry_base(&self, key: &str, target: &str) -> PathBuf {
        let safe_target: String = target
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
            .collect();
        self.dir.join(format!("{}-{}", key, safe_target))
    }

    fn prune(&self) {
        let Ok(read) = fs::read_dir(&self.dir) else {
            return;
        };
        let mut entries: Vec<(SystemTime, PathBuf)> = read
            .filter_map(Result::ok)
            .filter(|e| e.path().extension().is_some_and(|x| x == "bin"))
            .filter_map(|e| {
                let modified = e.metadata().ok()?.modified().ok()?;
                Some((modified, e.path()))
            })
            .collect();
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

/// Summary of a project cache directory.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CacheStats {
    pub entries: usize,
    pub bytes: u64,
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

/// Removes every cache entry for a project root, returning how many were removed.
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
        if path.extension().is_some_and(|e| e == "bin" || e == "meta") {
            fs::remove_file(&path)
                .map_err(|e| format!("Cannot remove `{}`: {}", path.display(), e))?;
            if path.extension().is_some_and(|e| e == "bin") {
                removed += 1;
            }
        }
    }
    Ok(removed)
}

fn replace_file(from: &Path, to: &Path) -> Result<(), String> {
    if fs::rename(from, to).is_ok() {
        return Ok(());
    }
    // Windows cannot rename over an existing file. Removing first keeps the
    // replacement atomic enough for a best-effort build cache: a reader that
    // races sees either the old complete file or a miss, never a partial one.
    let _ = fs::remove_file(to);
    fs::rename(from, to).map_err(|e| format!("Cannot install cache entry: {}", e))
}

fn collect_sources(
    root: &Path,
    dir: &Path,
    out: &mut Vec<(String, Vec<u8>)>,
    seen: &mut usize,
) -> Result<(), String> {
    let read = match fs::read_dir(dir) {
        Ok(r) => r,
        Err(_) => return Ok(()),
    };
    for entry in read.filter_map(Result::ok) {
        let path = entry.path();
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if name == CACHE_DIR || name == ".git" || name == "target" || name == ".claude" {
            continue;
        }
        if path.is_dir() {
            collect_sources(root, &path, out, seen)?;
        } else if path.extension().is_some_and(|e| e == "syla") {
            *seen += 1;
            if *seen > MAX_SOURCE_FILES {
                return Err("project has too many source files for the incremental cache".into());
            }
            let bytes = fs::read(&path)
                .map_err(|e| format!("Cannot read `{}` for fingerprint: {}", path.display(), e))?;
            let rel = path
                .strip_prefix(root)
                .unwrap_or(&path)
                .to_string_lossy()
                .replace('\\', "/");
            out.push((rel, bytes));
        }
    }
    Ok(())
}

/// A deterministic 128-bit FNV-1a hash rendered as 32 lowercase hex digits.
///
/// No external dependency and no process-randomized hasher: the same inputs
/// always produce the same cache key on every host and architecture.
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
