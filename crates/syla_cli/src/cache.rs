//! Incremental build cache for `syla build`.
//!
//! # Trust boundary
//!
//! The cache is **project-local** (`<root>/.syla-cache`). It is not a security
//! boundary against a local attacker: anyone who can write the project can also
//! replace the compiler or the source. What the cache does guarantee is that an
//! artifact is reused only when it was produced from the exact same compiler
//! build, toolchain, target configuration and source tree, and that the bytes
//! read back are byte-for-byte the bytes that were stored (SHA-256 recorded at
//! store time and verified at load time).
//!
//! `syla build` only *writes* a cached artifact to the requested output path; it
//! never executes it. Execution is a separate, user-initiated step, so the cache
//! path never runs untrusted bytes on its own.
//!
//! # Soundness rules
//!
//! - Fingerprint covers compiler binary identity, Rust/C toolchain version, OS
//!   and architecture, target, optimization level, execution profile, manifest
//!   and lockfile bytes, and every `.syla` source under the project root.
//! - Hashing the whole project source tree is a deliberately conservative
//!   dependency set: it over-invalidates on unrelated changes, but cannot reuse
//!   an artifact after a transitive module dependency changes.
//! - The cache is disabled for external package dependencies (sources outside
//!   the root), when timing output or `SYLA_NO_INCREMENTAL` is requested, and
//!   for filesystem-root project roots.
//! - Only clean compilations (no errors, no warnings) are stored, so a hit never
//!   suppresses a diagnostic.
//! - Entries carry a schema version, explicit length and SHA-256 digest. Missing,
//!   truncated, same-length-corrupted or mismatched entries are misses.
//! - Writes go to a temporary file and are renamed into place; stale temp files
//!   are pruned. The directory is bounded to a fixed number of entries.
//!
//! This is coarse-grained whole-artifact reuse, **not** fine-grained incremental
//! compilation of individual modules or frontend phases.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

use crate::manifest::SylaManifest;
use syla_opt::OptLevel;

const SCHEMA: &str = "syla-build-cache-v2";
const CACHE_DIR: &str = ".syla-cache";
const MAX_ENTRIES: usize = 64;
const MAX_SOURCE_FILES: usize = 4096;
const STALE_TMP_SECS: u64 = 60 * 60;

/// A project-local incremental build cache.
pub struct BuildCache {
    dir: PathBuf,
    root: PathBuf,
}

impl BuildCache {
    /// Creates a cache rooted at the project directory.
    ///
    /// Returns `None` when the project uses external package dependencies (whose
    /// sources are not covered by the project-root fingerprint), when the project
    /// root is a filesystem root, or when the root cannot be resolved.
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
        // A filesystem root has no parent; writing a cache directory there would
        // be an unbounded, shared location rather than a project-local one.
        root.parent()?;
        let root = fs::canonicalize(&root).ok()?;
        root.parent()?;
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
        hasher.write(std::env::consts::OS.as_bytes());
        hasher.write(std::env::consts::ARCH.as_bytes());
        hasher.write(target.as_bytes());
        hasher.write(if opt == OptLevel::None { b"o0" } else { b"o2" });
        hasher.write(execution_profile.unwrap_or("default").as_bytes());

        // Compiler build identity: the running executable's size and mtime change
        // whenever the compiler is rebuilt, so a new compiler never reuses an old
        // artifact even at the same version string.
        if let Some(meta) = std::env::current_exe()
            .ok()
            .and_then(|exe| fs::metadata(exe).ok())
        {
            hasher.write(&meta.len().to_le_bytes());
            if let Ok(modified) = meta.modified()
                && let Ok(d) = modified.duration_since(UNIX_EPOCH)
            {
                hasher.write(&d.as_nanos().to_le_bytes());
            }
        }
        // Toolchain identity for the backend that actually produces the artifact.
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

        for manifest_name in ["syla.toml", "syla.lock"] {
            let path = self.root.join(manifest_name);
            if let Ok(bytes) = fs::read(&path) {
                hasher.write(manifest_name.as_bytes());
                hasher.write(&bytes);
            }
        }

        let mut files = Vec::new();
        let mut seen = 0;
        collect_sources(&self.root, &self.root, &mut files, &mut seen)?;
        files.sort_by(|a, b| a.0.cmp(&b.0));
        for (rel, bytes) in &files {
            hasher.write(rel.as_bytes());
            hasher.write(&(bytes.len() as u64).to_le_bytes());
            hasher.write(bytes);
        }
        // The entry file identity is always part of the key. Two programs that
        // share a project root must never share a cache entry, even when the rest
        // of the source tree is identical; omitting this was a real collision
        // found by the application/parity suites.
        let entry_id = fs::canonicalize(entry)
            .ok()
            .and_then(|canon| {
                canon
                    .strip_prefix(&self.root)
                    .ok()
                    .map(|p| p.to_path_buf())
            })
            .map(|p| p.to_string_lossy().replace('\\', "/"))
            .unwrap_or_else(|| entry.to_string_lossy().replace('\\', "/"));
        hasher.write(b"entry:");
        hasher.write(entry_id.as_bytes());
        Ok(hasher.finish())
    }

    /// Loads a cached artifact after verifying its length and SHA-256 digest.
    ///
    /// Any mismatch, missing file or unreadable entry is a miss.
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
        let digest = lines.next()?;
        let bytes = fs::read(base.with_extension("bin")).ok()?;
        if bytes.len() != len {
            return None;
        }
        if sha256_hex(&bytes) != digest {
            return None;
        }
        Some(bytes)
    }

    /// Stores an artifact atomically, then prunes the cache to its bound.
    pub fn store(&self, key: &str, target: &str, bytes: &[u8]) -> Result<(), String> {
        fs::create_dir_all(&self.dir)
            .map_err(|e| format!("Cannot create build cache `{}`: {}", self.dir.display(), e))?;
        // Confinement: never write outside the resolved project root.
        let root = fs::canonicalize(&self.root)
            .map_err(|e| format!("Cannot resolve project root: {}", e))?;
        let dir = fs::canonicalize(&self.dir)
            .map_err(|e| format!("Cannot resolve build cache: {}", e))?;
        if !dir.starts_with(&root) {
            return Err(format!(
                "Build cache `{}` is outside the project root `{}`",
                dir.display(),
                root.display()
            ));
        }

        let base = dir.join(format!("{}-{}", key, safe_target(target)));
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
            write!(m, "{}\n{}\n{}\n{}\n{}\n", SCHEMA, key, target, bytes.len(), digest)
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
        self.dir.join(format!("{}-{}", key, safe_target(target)))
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
                // Interrupted-writer recovery: remove stale temp files only.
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
        if path.extension().is_some_and(|e| e == "bin" || e == "meta" || e == "tmp") {
            fs::remove_file(&path)
                .map_err(|e| format!("Cannot remove `{}`: {}", path.display(), e))?;
            if path.extension().is_some_and(|e| e == "bin") {
                removed += 1;
            }
        }
    }
    Ok(removed)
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

fn safe_target(target: &str) -> String {
    target
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .collect()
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
/// This is a *cache key* (noncryptographic by design); artifact integrity is
/// authenticated separately with SHA-256 stored in the entry metadata.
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

/// SHA-256 of the input bytes, lowercase hex. Self-contained (no dependencies)
/// so the compiler keeps its zero-dependency build.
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
    use super::sha256_hex;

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
}
