//! Pure-std package dependency resolver, SHA-256 `syla.lock` generator/verifier,
//! and transitive capability auditor (`syla pkg lock`, `syla pkg audit`).

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};

use syla_lexer::tokenize;
use syla_parser::parse;
use syla_types::Capability;

use crate::manifest::{DependencySpec, MANIFEST_FILE_NAME, SylaManifest};
use crate::tools::infer_program_capabilities;

pub const LOCKFILE_NAME: &str = "syla.lock";
/// Pre-migration lockfile name, read-only compatibility (SYLA-IDENTITY-001 §13).
/// `syla pkg lock` writes only [`LOCKFILE_NAME`].
pub const LEGACY_LOCKFILE_NAME: &str = "syle.lock";

#[derive(Debug, Clone)]
pub struct ResolvedPackage {
    pub name: String,
    pub version: String,
    pub declared_path: String,
    pub capabilities: BTreeSet<Capability>,
    pub dependencies: Vec<String>,
    pub sha256: String,
}

#[derive(Debug, Clone)]
pub struct AuditViolation {
    pub package_name: String,
    pub capability: Capability,
    pub reason: String,
}

#[derive(Debug, Clone, Default)]
pub struct DependencyResolution {
    pub packages: BTreeMap<String, ResolvedPackage>,
    pub search_paths: Vec<PathBuf>,
    pub package_roots: BTreeMap<String, PathBuf>,
    pub package_entries: BTreeMap<String, PathBuf>,
}

/// CLI entrypoint for `syla pkg <lock|audit> [<path>]`.
pub fn cmd_pkg(args: &[String]) -> i32 {
    let Some(sub) = args.first().map(|s| s.as_str()) else {
        print_pkg_help();
        return 1;
    };
    if matches!(sub, "--help" | "-h" | "help") {
        print_pkg_help();
        return 0;
    }
    let rest = &args[1..];
    if rest.iter().any(|a| a == "--help" || a == "-h") {
        print_pkg_help();
        return 0;
    }

    let target = rest.first().map(PathBuf::from).unwrap_or_else(|| PathBuf::from("."));
    let manifest = match discover_manifest_at(&target) {
        Ok(m) => m,
        Err(e) => {
            eprintln!("{}", e);
            return 1;
        }
    };

    match sub {
        "lock" => match generate_lockfile(&manifest) {
            Ok((lock_path, graph)) => {
                println!(
                    "Wrote `{}` ({} locked dependenc{}).",
                    lock_path.display(),
                    graph.packages.len(),
                    if graph.packages.len() == 1 { "y" } else { "ies" }
                );
                for pkg in graph.packages.values() {
                    let caps: Vec<&str> =
                        pkg.capabilities.iter().map(|c| c.canonical_name()).collect();
                    println!(
                        "  - {} v{} (sha256: {}..., caps: [{}])",
                        pkg.name,
                        pkg.version,
                        &pkg.sha256[..12],
                        caps.join(", ")
                    );
                }
                0
            }
            Err(e) => {
                eprintln!("{}", e);
                1
            }
        },
        "audit" => match run_audit(&manifest) {
            Ok(report) => {
                print!("{}", report);
                0
            }
            Err(e) => {
                eprintln!("{}", e);
                1
            }
        },
        other => {
            eprintln!("Unknown `syla pkg` subcommand `{}`.", other);
            print_pkg_help();
            1
        }
    }
}

fn print_pkg_help() {
    println!("Usage: syla pkg <subcommand> [<project_dir_or_manifest>]");
    println!();
    println!("SUBCOMMANDS:");
    println!("  lock    Resolve local `[dependencies]` and write deterministic `syla.lock` with SHA-256 hashes");
    println!("  audit   Verify `syla.lock` integrity and enforce transitive capability policy against root `syla.toml`");
}

fn discover_manifest_at(target: &Path) -> Result<SylaManifest, String> {
    if target.is_file() && target.file_name().and_then(|s| s.to_str()) == Some(MANIFEST_FILE_NAME) {
        return SylaManifest::from_file(target);
    }
    match SylaManifest::discover(target)? {
        Some(m) => Ok(m),
        None => Err(format!(
            "No `{}` found from `{}`.",
            MANIFEST_FILE_NAME,
            target.display()
        )),
    }
}

/// Resolves all transitive dependencies and checks them against `root`'s capability policy.
pub fn resolve_and_audit(root: &SylaManifest) -> Result<(DependencyResolution, Vec<AuditViolation>), String> {
    let graph = resolve_dependency_graph(root)?;
    let violations = audit_dependencies(root, &graph);
    Ok((graph, violations))
}

/// Generates and writes `syla.lock` alongside `root.manifest_path`.
pub fn generate_lockfile(root: &SylaManifest) -> Result<(PathBuf, DependencyResolution), String> {
    let graph = resolve_dependency_graph(root)?;
    let lock_path = root.root_dir.join(LOCKFILE_NAME);
    let content = render_lockfile(&graph);
    fs::write(&lock_path, content)
        .map_err(|e| format!("Failed to write `{}`: {}", lock_path.display(), e))?;
    Ok((lock_path, graph))
}

fn run_audit(root: &SylaManifest) -> Result<String, String> {
    let graph = resolve_dependency_graph(root)?;
    let mut out = String::new();
    let _ = writeln!(
        out,
        "Auditing `{}` ({} transitive dependenc{}):",
        root.package.name,
        graph.packages.len(),
        if graph.packages.len() == 1 { "y" } else { "ies" }
    );

    let mut lock_path = root.root_dir.join(LOCKFILE_NAME);
    if !lock_path.is_file() {
        let legacy = root.root_dir.join(LEGACY_LOCKFILE_NAME);
        if legacy.is_file() {
            eprintln!(
                "warning: `{}` uses the deprecated lockfile name; rename it to `{}` (or run `syla pkg lock`).",
                legacy.display(),
                LOCKFILE_NAME
            );
            lock_path = legacy;
        }
    }
    if lock_path.is_file() {
        let locked = parse_lockfile(&lock_path)?;
        for (name, pkg) in &graph.packages {
            match locked.get(name) {
                None => {
                    return Err(format!(
                        "Lockfile error: Dependency `{}` is missing from `{}`. Run `syla pkg lock` to update.",
                        name,
                        lock_path.display()
                    ));
                }
                Some(entry) => {
                    if entry.sha256 != pkg.sha256 {
                        return Err(format!(
                            "Lockfile integrity mismatch for package `{}`: expected sha256 `{}` in `{}`, found `{}` on disk.",
                            name,
                            entry.sha256,
                            lock_path.display(),
                            pkg.sha256
                        ));
                    }
                }
            }
        }
        let _ = writeln!(out, "  Lockfile `{}`: SHA-256 verified.", lock_path.display());
    }

    for pkg in graph.packages.values() {
        let caps: Vec<&str> = pkg.capabilities.iter().map(|c| c.canonical_name()).collect();
        let _ = writeln!(
            out,
            "  - {} v{}: capabilities = [{}]",
            pkg.name,
            pkg.version,
            caps.join(", ")
        );
    }

    let violations = audit_dependencies(root, &graph);
    if !violations.is_empty() {
        let mut msg = String::from("Transitive capability audit failed:\n");
        for v in &violations {
            let _ = writeln!(
                msg,
                "  - Package `{}` requires capability `{}`: {}",
                v.package_name,
                v.capability.canonical_name(),
                v.reason
            );
        }
        return Err(msg.trim_end().to_string());
    }

    let _ = writeln!(out, "Audit passed: all transitive capabilities comply with root `syla.toml`.");
    Ok(out)
}

pub fn resolve_dependency_graph(root: &SylaManifest) -> Result<DependencyResolution, String> {
    let mut res = DependencyResolution::default();
    let mut stack: Vec<String> = vec![root.package.name.clone()];
    let mut active_dirs: HashSet<PathBuf> = HashSet::new();
    if let Ok(canon) = fs::canonicalize(&root.root_dir) {
        active_dirs.insert(canon);
    }

    for dep in root.dependencies.values() {
        resolve_dep_recursive(
            dep,
            &root.root_dir,
            &mut stack,
            &mut active_dirs,
            &mut res,
        )?;
    }

    Ok(res)
}

fn resolve_dep_recursive(
    spec: &DependencySpec,
    parent_dir: &Path,
    stack: &mut Vec<String>,
    active_dirs: &mut HashSet<PathBuf>,
    res: &mut DependencyResolution,
) -> Result<(), String> {
    let raw_dir = Path::new(&spec.path);
    let dep_dir = if raw_dir.is_absolute() {
        raw_dir.to_path_buf()
    } else {
        parent_dir.join(raw_dir)
    };
    if !dep_dir.is_dir() {
        return Err(format!(
            "Dependency `{}` directory `{}` does not exist.",
            spec.name,
            dep_dir.display()
        ));
    }
    let canon_dir = fs::canonicalize(&dep_dir).unwrap_or_else(|_| dep_dir.clone());
    if active_dirs.contains(&canon_dir) {
        return Err(format!(
            "Circular dependency detected involving `{}` ({:?}).",
            spec.name, stack
        ));
    }

    if let Some(existing) = res.packages.get(&spec.name) {
        if let Some(req) = &spec.version
            && !version_matches(&existing.version, req) {
                return Err(format!(
                    "Dependency `{}` version mismatch: required `{}`, found `{}`.",
                    spec.name, req, existing.version
                ));
            }
        return Ok(());
    }

    let dep_manifest_path = canon_dir.join(MANIFEST_FILE_NAME);
    let dep_manifest = if dep_manifest_path.is_file() {
        Some(SylaManifest::from_file(&dep_manifest_path)?)
    } else {
        None
    };

    let version = dep_manifest
        .as_ref()
        .map(|m| m.package.version.clone())
        .unwrap_or_else(|| "0.1.0".to_string());

    if let Some(req) = &spec.version
        && !version_matches(&version, req) {
            return Err(format!(
                "Dependency `{}` version `{}` does not satisfy constraint `{}`.",
                spec.name, version, req
            ));
        }

    stack.push(spec.name.clone());
    active_dirs.insert(canon_dir.clone());

    let mut sub_dep_names = Vec::new();
    if let Some(ref m) = dep_manifest {
        for sub in m.dependencies.values() {
            sub_dep_names.push(sub.name.clone());
            resolve_dep_recursive(sub, &canon_dir, stack, active_dirs, res)?;
        }
        for sp in &m.module_paths {
            if !res.search_paths.contains(sp) {
                res.search_paths.push(sp.clone());
            }
        }
        let entry = m.entry_path();
        if entry.is_file() {
            res.package_entries.insert(spec.name.clone(), entry);
        }
    }

    let src_dir = canon_dir.join("src");
    if src_dir.is_dir() && !res.search_paths.contains(&src_dir) {
        res.search_paths.push(src_dir.clone());
    }
    if !res.search_paths.contains(&canon_dir) {
        res.search_paths.push(canon_dir.clone());
    }
    res.package_roots.insert(spec.name.clone(), canon_dir.clone());
    res.package_entries
        .entry(spec.name.clone())
        .or_insert_with(|| {
            for candidate in [
                src_dir.join("lib.syla"),
                src_dir.join("main.syla"),
                src_dir.join("lib.syl"),
                src_dir.join("main.syl"),
            ] {
                if candidate.is_file() {
                    return candidate;
                }
            }
            canon_dir.join(format!("{}.syla", spec.name))
        });

    let capabilities = scan_package_capabilities(&canon_dir, dep_manifest.as_ref())?;
    let sha256 = sha256_package_dir(&canon_dir)?;

    active_dirs.remove(&canon_dir);
    stack.pop();

    res.packages.insert(
        spec.name.clone(),
        ResolvedPackage {
            name: spec.name.clone(),
            version,
            declared_path: spec.path.clone(),
            capabilities,
            dependencies: sub_dep_names,
            sha256,
        },
    );

    Ok(())
}

fn scan_package_capabilities(
    root: &Path,
    manifest: Option<&SylaManifest>,
) -> Result<BTreeSet<Capability>, String> {
    let mut caps = BTreeSet::new();
    if let Some(m) = manifest
        && let Some(allow) = &m.capabilities.allow {
            for &cap in allow {
                if cap != Capability::Console {
                    caps.insert(cap);
                }
            }
        }

    let mut files = Vec::new();
    collect_syl_files(root, &mut files)?;
    for path in files {
        let src = fs::read_to_string(&path)
            .map_err(|e| format!("Failed reading `{}`: {}", path.display(), e))?;
        let (toks, _) = tokenize(syla_diagnostics::FileId(0), &src);
        let parsed = parse(&toks);
        for cap in infer_program_capabilities(&parsed.program) {
            caps.insert(cap);
        }
    }
    Ok(caps)
}

pub fn audit_dependencies(
    root: &SylaManifest,
    graph: &DependencyResolution,
) -> Vec<AuditViolation> {
    let mut violations = Vec::new();
    for pkg in graph.packages.values() {
        for &cap in &pkg.capabilities {
            if let Err((_, _, reason)) = root.check_capability(cap, false) {
                violations.push(AuditViolation {
                    package_name: pkg.name.clone(),
                    capability: cap,
                    reason,
                });
            }
        }
    }
    violations
}

fn version_matches(actual: &str, constraint: &str) -> bool {
    let req = constraint.trim();
    if req.is_empty() || req == "*" {
        return true;
    }
    if let Some(exact) = req.strip_prefix('=') {
        return actual.trim() == exact.trim();
    }
    if let Some(caret) = req.strip_prefix('^') {
        let a = parse_semver(actual);
        let b = parse_semver(caret.trim());
        return match (a, b) {
            (Some((amaj, amin, apat)), Some((bmaj, bmin, bpat))) => {
                if bmaj > 0 {
                    amaj == bmaj && (amin, apat) >= (bmin, bpat)
                } else if bmin > 0 {
                    amaj == 0 && amin == bmin && apat >= bpat
                } else {
                    amaj == 0 && amin == 0 && apat == bpat
                }
            }
            _ => actual.trim() == caret.trim(),
        };
    }
    if let Some(tilde) = req.strip_prefix('~') {
        let a = parse_semver(actual);
        let b = parse_semver(tilde.trim());
        return match (a, b) {
            (Some((amaj, amin, apat)), Some((bmaj, bmin, bpat))) => {
                amaj == bmaj && amin == bmin && apat >= bpat
            }
            _ => actual.trim() == tilde.trim(),
        };
    }
    actual.trim() == req
}

fn parse_semver(s: &str) -> Option<(u64, u64, u64)> {
    let clean = s.trim().split('-').next()?;
    let mut parts = clean.split('.');
    let maj = parts.next()?.parse().ok()?;
    let min = parts.next().unwrap_or("0").parse().ok()?;
    let pat = parts.next().unwrap_or("0").parse().ok()?;
    Some((maj, min, pat))
}

fn collect_syl_files(dir: &Path, out: &mut Vec<PathBuf>) -> Result<(), String> {
    let mut entries: Vec<PathBuf> = fs::read_dir(dir)
        .map_err(|e| format!("Failed to read `{}`: {}", dir.display(), e))?
        .filter_map(|e| e.ok().map(|de| de.path()))
        .collect();
    entries.sort();
    for path in entries {
        let name = path.file_name().and_then(|s| s.to_str()).unwrap_or("");
        if matches!(name, "target" | ".git" | "node_modules") {
            continue;
        }
        if path.is_dir() {
            collect_syl_files(&path, out)?;
        } else if syla_diagnostics::is_canonical_source_path(&path)
            || (syla_diagnostics::is_legacy_source_path(&path)
                && !path
                    .with_extension(syla_diagnostics::CANONICAL_SOURCE_EXT)
                    .is_file())
        {
            out.push(path);
        }
    }
    Ok(())
}

pub fn sha256_package_dir(root: &Path) -> Result<String, String> {
    let mut files = Vec::new();
    let manifest_file = root.join(MANIFEST_FILE_NAME);
    if manifest_file.is_file() {
        files.push(manifest_file);
    }
    collect_syl_files(root, &mut files)?;
    files.sort();
    files.dedup();

    let mut payload = Vec::new();
    for file in files {
        let rel = file.strip_prefix(root).unwrap_or(&file);
        let norm_rel = rel.to_string_lossy().replace('\\', "/");
        payload.extend_from_slice(norm_rel.as_bytes());
        payload.push(0);
        let bytes = fs::read(&file)
            .map_err(|e| format!("Failed reading `{}` for hash: {}", file.display(), e))?;
        // Normalize CRLF -> LF so lockfiles match across Windows/Unix line endings.
        for b in bytes {
            if b != b'\r' {
                payload.push(b);
            }
        }
        payload.push(0xff);
    }
    Ok(sha256_hex(&payload))
}

fn render_lockfile(graph: &DependencyResolution) -> String {
    let mut out = String::new();
    out.push_str("# This file is automatically generated by `syla pkg lock`.\n");
    out.push_str("# Do not edit manually.\n");
    out.push_str("lock_version = 1\n");
    for pkg in graph.packages.values() {
        let norm_path = pkg.declared_path.replace('\\', "/");
        let caps: Vec<String> = pkg
            .capabilities
            .iter()
            .map(|c| format!("{:?}", c.canonical_name()))
            .collect();
        let deps: Vec<String> = pkg
            .dependencies
            .iter()
            .map(|d| format!("{:?}", d))
            .collect();
        let _ = writeln!(out, "\n[[package]]");
        let _ = writeln!(out, "name = {:?}", pkg.name);
        let _ = writeln!(out, "version = {:?}", pkg.version);
        let _ = writeln!(out, "source = {:?}", format!("path+{}", norm_path));
        let _ = writeln!(out, "sha256 = {:?}", pkg.sha256);
        let _ = writeln!(out, "capabilities = [{}]", caps.join(", "));
        let _ = writeln!(out, "dependencies = [{}]", deps.join(", "));
    }
    out
}

#[derive(Debug, Default)]
struct LockEntry {
    name: String,
    sha256: String,
}

fn parse_lockfile(path: &Path) -> Result<BTreeMap<String, LockEntry>, String> {
    let content = fs::read_to_string(path)
        .map_err(|e| format!("Failed reading `{}`: {}", path.display(), e))?;
    let mut entries = BTreeMap::new();
    let mut cur: Option<LockEntry> = None;

    for raw_line in content.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if line == "[[package]]" {
            if let Some(prev) = cur.take()
                && !prev.name.is_empty() {
                    entries.insert(prev.name.clone(), prev);
                }
            cur = Some(LockEntry::default());
            continue;
        }
        if let Some(ref mut entry) = cur
            && let Some((k, v)) = line.split_once('=') {
                let key = k.trim();
                let val = v.trim().trim_matches('"').to_string();
                match key {
                    "name" => entry.name = val,
                    "sha256" => entry.sha256 = val,
                    _ => {}
                }
            }
    }
    if let Some(last) = cur
        && !last.name.is_empty() {
            entries.insert(last.name.clone(), last);
        }
    Ok(entries)
}

/// Pure-Rust FIPS 180-4 SHA-256 implementation returning lowercase 64-char hex digest.
pub fn sha256_hex(data: &[u8]) -> String {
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

    let bit_len = (data.len() as u64) * 8;
    let mut msg = data.to_vec();
    msg.push(0x80);
    while msg.len() % 64 != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bit_len.to_be_bytes());

    for chunk in msg.as_chunks::<64>().0 {
        let mut w = [0u32; 64];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([
                chunk[i * 4],
                chunk[i * 4 + 1],
                chunk[i * 4 + 2],
                chunk[i * 4 + 3],
            ]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }

        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh] = h;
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

    let mut out = String::with_capacity(64);
    for word in h {
        let _ = write!(out, "{:08x}", word);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sha256_matches_nist_vectors() {
        assert_eq!(
            sha256_hex(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }
}
