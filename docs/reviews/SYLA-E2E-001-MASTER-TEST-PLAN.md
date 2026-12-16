# SYLA-E2E-001 — Master Test Plan

Status: IN PROGRESS (qualification continues; current classification
`SYLA_E2E_001_PARTIALLY_VERIFIED`).

## Scope and rules

This plan qualifies the whole SYLA compiler, language, runtime, toolchain and
distribution independently of existing test counts. It follows `AGENTS.md`
evidence levels (1 source written, 2 `cargo check`, 3 artifact generated,
4 artifact validated, 5 executed, 6 expected semantics verified, 7
cross-backend conformance, 8 independent regression qualification). No status
is upgraded without observed execution evidence.

Constraints: do not access SYLE; no destructive Git; no push, merge, tag,
release or website redeploy without founder authorization; preserve existing
work and historical records; keep browser fixes confined to real defects.

## Environment

- Host used for this segment: Windows laptop (`C:\Users\mohan\Downloads\syla`),
  Git Bash, Rust toolchain, MSVC/MinGW C compiler available, Node v25.2.1,
  Python 3, Google Chrome 158 headless for browser qualification.
- Work branch: `syle-autonomous-correction`; starting remote HEAD `dcfc2ac`.
- Linux and macOS are covered by GitHub Actions workflow configuration only in
  this segment; no local Linux/macOS host was available.

## Test domains and status

| Domain | Plan | Current status |
| --- | --- | --- |
| Lexer/parser (all syntax styles, malformed inputs) | Existing conformance/parser/adversarial suites plus structured probes | PARTIALLY_VERIFIED (existing suite baseline; new FFI/concurrency browser diagnostics added) |
| Syntax equivalence | `01_four_styles`, `dual_form_pairs`, conformance spec suite | PARTIALLY_VERIFIED (historical suite result; not exhaustively re-derived here) |
| Type system and generics/traits | `generic_impl`, `semantic_edge_cases`, `semantic_reliability`, selfhost corpus generic cases | PARTIALLY_VERIFIED (existing 395-test baseline included generic impl suite; full re-run pending) |
| Control flow, numeric correctness | `conformance`, `semantic_reliability`, `differential_parity_*` | PARTIALLY_VERIFIED |
| Collections and stdlib | `text_semantics`, `console_io`, `wasm_bytes_semantics`, example apps | PARTIALLY_VERIFIED |
| Modules/packages | `module_system`, `package_resolution`, `incremental_cache`, browser virtual modules | IMPLEMENTED_AND_VERIFIED for browser bundled modules (new tests + headless Chrome); CLI package qualification partial |
| Ownership/memory | `ownership_intelligence`, `loop_ownership`, `c99_reclamation` | PARTIALLY_VERIFIED (existing 200k-iteration ceiling; not re-run in this turn) |
| Concurrency/async/reactive | `async_executor`, `reactive`, `structured_concurrency`, `bounded_channels`, `m4_cross_backend` | PARTIALLY_VERIFIED (browser single-threaded inline semantics documented; true concurrency CLI-only) |
| Capabilities/FFI/security | `security_hardening`, `ffi_*`, browser `E0416` refusal and confinement tests | PARTIALLY_VERIFIED |
| Backend parity | VM, Rust-mediated native, C99, WASM, bytecode, x64 subset | PARTIALLY_VERIFIED (full matrix not re-executed per feature) |
| IR verifier/optimizer | `syla_ir` tests, `x64_and_bytecode`, fuzz | PARTIALLY_VERIFIED |
| Self-hosting Stage 0–4 | `scripts/bootstrap.sh all`, corpus, isolated Stage 4 | REUSED from verified checkpoint `9d17cee`; not re-run after rc.2 changes (selfhost compiler source untouched) |
| Fuzzing/property tests | `fuzz_robustness` bounded deterministic seeds | PARTIALLY_VERIFIED |
| CLI commands | `--help`, version, new identity tests; other commands via workspace tests | PARTIALLY_VERIFIED |
| Formatter/LSP | `formatter_roundtrip`, `manifest_and_lsp`, `lsp_polish`; version moved to `CARGO_PKG_VERSION` | PARTIALLY_VERIFIED |
| Cache/incremental | `incremental_cache` | PARTIALLY_VERIFIED (not re-run in this turn) |
| Real applications | `examples/apps/*`, `applications.rs` | PARTIALLY_VERIFIED |
| Browser compiler | Headless Chrome sweep of all 14 published examples, edits to module examples, `E0121`, `E0416`, virtual path rejection, WASM bridge node test | IMPLEMENTED_AND_VERIFIED for repaired defects; other browser security limits reused from prior record |
| Website/docs | Playground pages updated for version, modules, CLI-only FFI, installer truthfulness; identity audit test reads all pages | PARTIALLY_VERIFIED (no redeploy; no full link crawl this turn) |
| Installation/distribution | New rc.2 Windows archive, clean install, checksum and legacy/tamper rejection; installers canonical | IMPLEMENTED_PARTIALLY_VERIFIED (Windows observed; Linux/macOS not executed) |
| Performance/stress | Existing benchmarks record only | NOT_TESTED this turn |
| CI | 5 jobs preserved; identity gate step added; release workflow canonical | PREPARED (not pushed; no new Actions run authorized) |

## Full gate result (final working tree, 2026-12-16)

- `cargo check --workspace --locked --offline`: exit 0.
- `cargo clippy --workspace --all-targets --locked --offline -- -D warnings`: exit 0.
- `SYLA_REQUIRE_CC=1 cargo test --workspace --locked --offline --no-fail-fast`:
  406 tests total; first run had 405 pass and 1 failure (`release_v1` required a
  lowercase `sha256` check in `release.yml`). Added `sha256sum -c *.sha256`
  sidecar verification to `.github/workflows/release.yml`; then `identity`
  (10), `identity_distribution` (6) and `release_v1` (1) passed. The changed
  file is workflow-only, so the full suite was not repeated after the fix.
- `cargo build --release --locked --offline --bin syla`: exit 0, reports
  `SYLA 1.0.0-rc.2 (Edition 2026)`.
- Full log: `dist/gate.log` (gitignored local artifact).

## Next test actions (priority order)

1. Push authorized candidate and confirm all five CI jobs + new identity gate.
2. Publish/verify main-branch installer correction and `v1.0.0-rc.2` prerelease
   on founder authorization; run exact public commands from clean environments
   (including Windows PowerShell 5.1) and Linux/macOS install.sh.
3. Re-run self-host Stage 0–4 and full workspace `SYLA_REQUIRE_CC=1` gate on the
   final candidate commit (recorded in mission state).
4. Continue P1-03–P1-05 and P2 / Phase A–R work from the GOD backlog.
