# SYLA-IDENTITY-001 — Master mission

**Workspace:** `C:\Users\mohan\Downloads\syla`
**Branch:** `syle-autonomous-correction` (branch name retained; see §Repository)
**Starting checkpoint:** `bdf4d12` (SYLA-006 native call-cost optimization and
benchmark warm-up, 278 tests green)
**Status:** local identity migration implemented and verified; GitHub repository
rename pending authorization.

## Objective

Remove the historical `Syle` identity from the active ecosystem and establish one
canonical identity:

| Kind | Canonical value |
| --- | --- |
| Project name | `SYLA` |
| Display name | `SYLA Programming Language` |
| Tagline | **Human Expression. Machine Precision.** |
| CLI command / executable | `syla` / `syla.exe` |
| Source extension | `.syla` (legacy `.syl` accepted with `W0001`) |
| Identifier prefix | `syla` |
| Environment prefix | `SYLA_` |
| Rust crate prefix | `syla_` |

Language semantics, grammar, ABI layouts and runtime representations are
unchanged. This mission renames identity; it does not change behaviour.

## Constraints binding this mission

- `AGENTS.md` acceptance policy: no placeholder functionality, explicit failure
  for unsupported capabilities, eight evidence levels, exact test counts.
- No Git history rewrite, no force push, no remote mutation without
  authorization, no repository visibility change, no package or release
  publication.
- Historical engineering records keep their original wording; they are annotated
  rather than rewritten.
- Existing verified SYLA-006 work is preserved: the identity migration starts
  from a verified checkpoint and every behaviour test must still pass afterwards.

## Dependency sequence actually followed

1. Repository recovery: verify HEAD, worktree cleanliness, finish and checkpoint
   the pending SYLA-006 optimization/work-in-progress.
2. Inventory: 184 tracked text files contained the historical token; 15 crates;
   1 editor grammar file; 3 environment variables; 2 project file names.
3. Mechanical rename of the token in three case forms, protecting the GitHub
   repository slug and historical review records.
4. Crate directory and package rename (`syle_*` → `syla_*`), workspace members,
   path dependencies, `Cargo.lock`.
5. Executable rename (`[[bin]] name = "syla"`), banner, help, REPL, LSP id.
6. Internal symbol rename: `SyleVal`/`SyleText`/`SyleBytes`/`syle_*` runtime,
   generated Rust, generated C99 and WASM import names.
7. Environment variables with legacy fallback and deprecation warnings.
8. Project file names (`syla.toml`, `syla.lock`) with legacy read compatibility.
9. Developer tooling: VS Code extension, grammar, playground, installers,
   workflows, benchmark harness.
10. Documentation transformation and migration records.
11. Identity acceptance tests and full execution qualification.
12. Residue audit.

## Acceptance criteria and their local status

| Criterion | Status |
| --- | --- |
| Canonical language name SYLA | MET |
| Canonical command `syla`, executable `syla.exe` | MET |
| Newly built `syla.exe` runs correctly | MET (executed; see engineering report) |
| Project-owned crates use `syla_` | MET |
| Canonical env vars use `SYLA_` | MET (with documented legacy fallback) |
| Active documentation uses SYLA | MET |
| Language semantics intact | MET (full suite + four backends) |
| Supported backends execute | MET (VM, native, C99 via MSVC, WASM via Node) |
| Editor and package tooling use new identity | MET (local extension + manifest/lockfile) |
| Existing tests pass | MET (recorded in engineering report) |
| Dedicated identity tests pass | MET (`crates/syla_cli/tests/identity.rs`) |
| Clippy zero warnings | MET |
| Release build succeeds | MET |
| Unintended active identity residue eliminated | MET (residue inventory) |
| Historical evidence preserved | MET (33 historical files untouched, annotated) |
| GitHub migration readiness documented | MET (authorization-gated checklist) |

**Overall local status: `SYLA_IDENTITY_MIGRATION_VERIFIED`** (evidence recorded in
`SYLA-IDENTITY-001-ENGINEERING-REPORT.md`).

**Remote status: `SYLA_GITHUB_IDENTITY_MIGRATION_VERIFIED`** (completed under
SYLA-IDENTITY-002 with explicit founder authorization).
The repository is now `MohandasKosanam/syla`; its description, homepage, local
`origin` and every active URL use the canonical identity, and the old web URL
redirects. The development branch was pushed without force and `main` was
untouched. Remote CI and push evidence are recorded in
`docs/reviews/SYLA-IDENTITY-002-ENGINEERING-REPORT.md`.

## Follow-on mission

The SYLA-006 engineering mission continues under the canonical identity:
opaque foreign-resource ownership, mutable foreign spans, IR verification,
further measured optimization, advanced execution capabilities, tooling,
security qualification and self-hosting preparation.
