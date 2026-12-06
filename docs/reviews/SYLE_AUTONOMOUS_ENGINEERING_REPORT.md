# Syle Autonomous Engineering Audit Report (Phase A)

> **Identity note (SYLA-IDENTITY-001):** this record predates the SYLA identity migration. Commands, crate names, environment variables and project file names quoted below are the historical `syle` spellings that were actually executed at the time. Current equivalents use `syla` — see `docs/IDENTITY_MIGRATION.md`.

**Audit Date:** 2026-12-03  
**Workspace Audited:** `C:\Users\mohan\Downloads\syla`  
**Baseline Git Commit:** `e7c8b19` (`Release Syle v1.0.0 (Edition 2026)`)  
**Safety Branch Created:** `syle-autonomous-correction` (created without discarding pre-existing uncommitted work in `syle-correction`; full pre-mutation snapshot saved to the conversation scratch artifact directory outside the repository)  
**Host Toolchains Observed:**
- `rustc` & `cargo` (Rust 2024 edition): available (`C:\Users\mohan\.cargo\bin\`)
- `node`: available (`C:\Program Files\nodejs\node.exe`)
- `python` / `python3`: Windows Store alias path observed; no verified local C compiler (`gcc`, `clang`, `cc`, `cl`, `zig` all absent from `PATH`)

This independent Phase-A audit records the observed state of the repository at mission start before applying Phase B–I corrections. Claims are classified strictly by direct code inspection and executed command output.

---

## 1. Baseline Repository & Toolchain Observations

- **Working tree at mission start:** `syle-correction` branch had 12 tracked modified files (`pipeline.rs`, `tools.rs`, `c99.rs`, `native.rs`, `wasm.rs`, `wasm_rt.rs`, `syle_lexer`, `analysis.rs`, `features.rs`, `syle_parser`, `syle_sema`, `syle_stdlib`, `syle_types`) plus untracked `docs/SYLE_ARCHITECTURE_AUDIT.md`. Notice an earlier audit/hardening pass had partially introduced `E0122`, `Capability::PythonHost`, `E0110` (deferring `Ask`), and `sys::read_line`.
- **`cargo clippy --workspace --all-targets -- -D warnings`:** passed (`exit 0`) at mission handoff (`read_line_import` dead-field error noted in `SYLE_ARCHITECTURE_AUDIT.md` had already been partially removed, though WASM `sys::read_line` runtime emission remained incomplete).
- **`cargo fmt --check`:** exited `1` with widespread formatting drift across pre-existing crates.
- **`cargo test --workspace --no-fail-fast`:** exited `1` with two baseline failures caused by incomplete mid-transition WIP on `syle-correction`:
  1. `ffi_and_packages::python_bridge_enforces_process_capability_and_executes_when_available` failed because `syle_stdlib` / `syle_sema` switched `py::*` to `Capability::PythonHost`, while `syle_lsp` and the integration test still referenced `Capability::Process`.
  2. `release_v1::version_frozen_to_v1_and_docs_workflows_installers_complete` failed because `E0110` (and `E0122`) were emitted by compiler crates but absent from `docs/DIAGNOSTICS.md`.

---

## 2. Classification of Repository Claims & Components

### 2.1 Verified Implementation
1. **Zero external Cargo dependencies:** `Cargo.toml` / `Cargo.lock` contain only the 15 internal workspace crates (`syle_diagnostics`, `syle_lexer`, `syle_ast`, `syle_parser`, `syle_types`, `syle_sema`, `syle_safety`, `syle_ir`, `syle_opt`, `syle_stdlib`, `syle_vm`, `syle_codegen`, `syle_ai_bridge`, `syle_lsp`, `syle_cli`).
2. **Deterministic AI-independent compilation:** Lexing, parsing, semantic checking, ownership/borrow checking, IR lowering, optimization, VM execution, and code generation make zero AI calls and zero network calls. `syle_ai_bridge` is strictly isolated outside the core pipeline.
3. **Controlled English + mathematical + conventional dialects:** `syle_parser` lowers English, conventional, and mathematical statements into one shared AST and normalized CFG/register IR (`syle_ir`), rejecting ungrammatical English (`E0105`), chained comparisons/ranges, and excessive nesting > 64 (`E0107`).
4. **Ownership, NLL borrow checking, and static safety (`syle_safety`):** Enforces move tracking (`E0301`), shared/exclusive borrow conflicts (`E0302`), mutability requirements (`E0303`), move-while-borrowed (`E0304`), outer moves inside loops (`E0305`), dangling reference returns/spawn captures (`E0306`), partial record field moves, and NLL last-use borrow expiry.
5. **Deterministic register/CFG VM (`syle_vm`):** Executes lowered IR modules, `Test` blocks, channels, spawned threads, dynamic FFI calls, and runtime capability checks.
6. **Direct handwritten WASM 1.0 binary emitter (`syle_codegen::wasm`):** Emits standalone `.wasm` binaries and `.wat` text verified directly in Node.js across parity tests.
7. **Deterministic local package integrity (`syle_cli::pkg`):** Computes SHA-256 `syle.lock` hashes over local path dependencies and audits transitive capabilities (`syle pkg audit`).
8. **JSON-RPC 2.0 LSP server (`syle_lsp`):** Pure-std stdio LSP supporting diagnostics, hover, definition, formatting, completion, codeAction, and rename.

### 2.2 Partially Implemented Behavior
1. **`sys::read_line` across backends:** Works in `syle_stdlib` (VM), `native.rs`, and `c99.rs`; `wasm.rs` conditionally adds 5th import `env.syle_read_line`, **but `wasm_rt.rs` does not handle `sys::read_line` or `text::parse_int`**, and `playground/app.js` does not wire `env.syle_read_line`.
2. **Split `PythonHost` vs `Process` capability:** `syle_types`, `syle_stdlib`, `syle_sema`, and `syle_cli::tools` moved `py::*` to `Capability::PythonHost`, while `syle_lsp/src/analysis.rs`, `syle_lsp/src/features.rs`, `examples/10_ffi_and_interop.syl`, `docs/ARCHITECTURE.md`, `docs/LANGUAGE_SPEC.md`, and `tests/ffi_and_packages.rs` still used `Process`.
3. **Module root confinement (`E0122`):** Implemented in `crates/syle_cli/src/pipeline.rs` on existing paths, **but absent from `crates/syle_lsp/src/analysis.rs`** and does not catch syntactic `..`/absolute path escapes before `.exists()` lookup or share a single confinement helper.
4. **Playground hardening (`F-15`):** Binds `127.0.0.1` by default, **but lacks body size caps (`Content-Length`), read/write socket timeouts, bounded worker concurrency, CORS restriction, and non-loopback `--host` safety guard**.
5. **`Set<T>` type representation (`F-05`):** Documented as a first-class built-in composite, yet implemented as `Type::Record { name: "Set", type_args }` requiring stringly special cases across `syle_sema`, `syle_ir`, and `syle_lsp`, and colliding if a user defines `record Set`.
6. **Diagnostic documentation (`E0110`, `E0122`, `F-17`):** `E0107` has conflicting meanings between `GEMINI.md` and `docs/DIAGNOSTICS.md`; `E0110` and `E0122` are emitted in Rust code but missing from `docs/DIAGNOSTICS.md`.

### 2.3 Intended but Unimplemented / Deferred Behavior
1. **Controlled English `Ask` interactive input (`F-04`):** Intentionally deferred for Edition 2026 to avoid breaking `Let x be an integer.` semantics or silently injecting capabilities (`E0110`).
2. **Direct machine-code generation (`F-02`):** Not implemented. `--target native` emits Rust source and invokes `rustc`; `--target native-c` emits ISO C99 and invokes `cc`/`clang`/`gcc`/`cl`.
3. **Lifetime parameters / general alias analysis:** `syle_safety` enforces per-binding/field ownership and lexical/NLL borrows, not full generic lifetime polymorphism (`'a`).

### 2.4 Security Vulnerabilities & Architectural Boundaries
1. **Unconstrained Python host execution (`F-03`):** `py::eval_json` runs `eval()`/`exec()` in host Python and `py::call` imports/invokes arbitrary host Python modules. Gating it behind narrow `Capability::PythonHost` (distinct from `Process`) and documenting it as an unsandboxed host-execution boundary is required; additionally `crates/syle_cli/src/tools.rs`, `syle_lsp`, and tests must match cleanly.
2. **Playground server denial-of-service & remote exposure (`F-15`):** Thread-per-connection with unbounded `TcpStream` reads, no request size limit, no concurrency cap, wildcard `Access-Control-Allow-Origin: *`, and unguarded `--host 0.0.0.0`.
3. **LSP module resolution path escape (`F-16`):** `resolve_modules_recursive` in `crates/syle_lsp/src/analysis.rs` joins module segments without canonical root confinement (`E0122`), unlike CLI `pipeline.rs`.
4. **`fs::*` / `net::*` / `sys::exec` / `Extern "C"` boundaries:** `FileRead`/`FileWrite` allow arbitrary host filesystem paths accessible to the OS process (no virtual chroot/root confinement once capability is granted); `Ffi` invokes unsandboxed native shared libraries via `unsafe` `LoadLibraryA`/`dlopen` + `transmute`.

### 2.5 Architectural Debt
1. **Duplicated builtin signature & capability tables (`F-11`):** `crates/syle_lsp/src/analysis.rs` and `crates/syle_cli/src/tools.rs` duplicate signature/capability tables already defined in `syle_sema`.
2. **Ad-hoc parser extensions (`display` + bare newline `if`):** Partially left over in `crates/syle_lexer/src/lib.rs` and `crates/syle_parser/src/lib.rs` without EBNF documentation or ambiguity tests, conflicting with `.`/`;` terminator consistency (`E0101`/`E0104`).
3. **AST-mutating CLI/LSP module inlining:** Both CLI and LSP inline `Use module` AST statements after parsing rather than maintaining a shared module graph.

### 2.6 Claims Not Supported by Current Evidence / Tests
1. **"Full Stage-2 self-hosting fixpoint" (`F-07`):** `selfhost/` implements a modular `.syl` **frontend** (lexer/parser/IR emitter) compiled via Rust (`--target native`). `selfhost_stage2_fixpoint_parity` runs the Stage-1 native frontend twice on `selfhost/*.syl` and compares IR function headers against `syle emit ir`; Syle cannot compile the Rust backend (`syle_sema`/`syle_safety`/`syle_codegen`), so true self-hosting does not yet exist.
2. **Verified C99 runtime parity (`F-06`):** `c99_backend.rs` checks `emit_c99` structure locally, skipping native C99 execution because no C compiler is on `PATH` here. Runtime parity of the C99 emitter is unverified locally until executed under CI with `gcc`/`clang`.
3. **Four `SyntaxStyle` variants (`F-13`):** `README.md` describes "Four Equivalent Syntax Styles", whereas `syle_ast::SyntaxStyle` defines 3 (`English`, `Conventional`, `Mathematical`), with hybrid programs being mixed sequences of those 3 statement styles.
4. **Release maturity `1.0.0` (`F-14` vs reality):** `Cargo.toml`/`README.md`/`CHANGELOG.md` use `1.0.0 (Edition 2026)`, while `docs/LANGUAGE_SPEC.md` says `v0.1`, `docs/COMPATIBILITY.md` is missing, C99 execution is unverified locally, `Set` is non-uniform, and self-hosting is frontend-only.

---

## 3. Remediations Planned Across Phases B–I

- **Phase B:** Revert undocumented `display`/newline-`if` parser drift while keeping deterministic `E0110` rejection for deferred `Ask`; promote `Set<T>` to a first-class `Type::Set(Box<Type>)` variant across `syle_types`/`syle_sema`/`syle_ir`/`syle_lsp` (rejecting user `record Set` redeclarations); reconcile `E0107`/`E0110`/`E0122` across compiler and docs; add ambiguity-rejection corpus tests.
- **Phase C:** Complete `Capability::PythonHost` consistency across `syle_lsp`, `syle_cli`, `examples/`, `docs/`, and tests (plus add tests proving `Process` cannot authorize `py::*` and `PythonHost` cannot authorize `sys::exec`); harden playground HTTP server (size cap, timeouts, concurrency limit, loopback guard, safe CORS); enforce canonical root confinement (`E0122`) cleanly in BOTH CLI and LSP with shared helper/logic and escape/symlink tests; add runtime capability-denial tests (`F-10`).
- **Phase D & E:** Complete `sys::read_line` (`env.syle_read_line` conditional 5th import) and `text::parse_int`/whitespace trimming in `wasm_rt.rs` + `playground/` JS so WASM parity matches VM/Native/C99; add cross-backend numeric parity tests (`F-08`); update `.github/workflows/ci.yml` to verify C99 execution under real C compilers in CI; document native=`rustc` and C99=`cc` truthfully.
- **Phase F & G:** Document the truthful self-hosting boundary (`F-07`) without altering history/test integrity; align `syle_lsp` builtin/capability tables toward a single source of truth (`F-11`); write `docs/SECURITY.md`, `docs/COMPATIBILITY.md`, `docs/SEMANTICS.md`; align `README.md`, `docs/LANGUAGE_SPEC.md`, `docs/ARCHITECTURE.md`, `docs/DIAGNOSTICS.md`, `docs/GRAMMAR.ebnf`, and `GEMINI.md`.
- **Phase H & I:** Run full verification (`clippy -D warnings`, `test --workspace`, targeted `fmt --check`, `node --check`, release build, CLI smoke checks), verify every audit finding, and produce `docs/reviews/SYLE_AUTONOMOUS_COMPLETION_REPORT.md`.
