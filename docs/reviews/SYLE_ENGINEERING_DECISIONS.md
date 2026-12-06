# Syle Engineering Decision Log

> **Identity note (SYLA-IDENTITY-001):** this record predates the SYLA identity migration. Commands, crate names, environment variables and project file names quoted below are the historical `syle` spellings that were actually executed at the time. Current equivalents use `syla` — see `docs/IDENTITY_MIGRATION.md`.

This log records material technical, architectural, language-design, and security decisions made during the autonomous audit and hardening mission in `C:\Users\mohan\Downloads\syla`.

---

## Decision DEC-01: Preserve Deferred `Ask` Status (`E0110`) & Remove Ad-Hoc `display` / Bare-Newline `If` Drift
- **Problem:** Pre-existing uncommitted edits added a new `display` print keyword with optional statement termination and a bare-newline single-statement `if cond\nstmt\nelse\nstmt` parser branch alongside rejecting `Ask` (`E0110`). `Ask` originally overloaded `Let number be an integer.` to silently read stdin and inject `Require capability SystemEnv.` into the AST.
- **Evidence:** `crates/syle_lexer/src/lib.rs:589`, `crates/syle_parser/src/lib.rs:384-396, 1061-1097, 1144-1162`, `docs/GRAMMAR.ebnf`, and zero occurrences of `display` across `examples/`, `conformance/`, `selfhost/`, or tests.
- **Chosen Solution:** Keep explicit deterministic `E0110` rejection for `Ask` (Decision F-04), preserve `Let <ident> be <type> with value <expr>.` normal declaration semantics without implicit capabilities, and revert the undocumented `display` keyword / bare-newline `if` relaxation so Edition 2026 grammar stays strict (`E0101`/`E0104`). Retain explicit `sys::read_line(prompt)` gated by `Capability::Console` and `text::parse_int` across VM/Native/C99/WASM.
- **Alternatives Considered:** Keeping `display` and bare-newline `if` by updating `GRAMMAR.ebnf`; rejected because omitting terminators and `then`/`{` weakens parser determinism for no existing spec use case.
- **Compatibility Impact:** None on documented Edition 2026 programs; programs attempting undocumented `Ask`, `display`, or braceless newline `if` receive deterministic syntax diagnostics (`E0110`, `E0101`, `E0104`/`E0105`).
- **Tests Added:** Verified via parser/adversarial ambiguity corpus tests.
- **Remaining Limitations:** Dedicated interactive English console-input syntax (e.g., an explicit `ConsoleInput`-gated statement) remains deferred to a future edition design.

---

## Decision DEC-02: Promote `Set<T>` to First-Class `Type::Set(Box<Type>)`
- **Problem:** `Set<T>` was represented internally as `Type::Record { name: "Set", type_args }` while documented in `docs/LANGUAGE_SPEC.md` alongside `List<T>` and `Map<K, V>`, requiring fragile `name == "Set"` string checks in `syle_sema`, `syle_ir`, and `syle_lsp`, and permitting user `Define record Set` collisions.
- **Evidence:** `crates/syle_types/src/lib.rs:58`, `crates/syle_sema/src/lib.rs:274, 513, 1133, 1801`, `crates/syle_ir/src/lib.rs:1614`, `crates/syle_lsp/src/analysis.rs:3346, 3479`.
- **Chosen Solution:** Add `Type::Set(Box<Type>)` to `syle_types::Type`, update unification/substitution/display/is_copy/sema/IR/LSP uniformly (~15 sites), and reject user `record`/`choice` declarations that collide with reserved built-in type names (`Set`, `List`, `Map`, `Option`, `Result`, etc.).
- **Alternatives Considered:** Keeping `Type::Record { name: "Set" }` and only forbidding `record Set`; rejected because `Type::Record` asymmetry already forced string-comparison workarounds across 3 crates and mismatched `LANGUAGE_SPEC.md`.
- **Compatibility Impact:** Internal compiler IR/runtime semantics for valid `Set<T>` code are preserved cleanly; invalid user declarations attempting to shadow `Set` now fail deterministically with `E0210`/`E0203`.
- **Tests Added:** Verified existing `Set` tests + regression test rejecting `Define record Set` shadowing.
- **Remaining Limitations:** None known.

---

## Decision DEC-03: Split `Capability::PythonHost` Strictly from `Capability::Process`
- **Problem:** `py::eval_json` executes arbitrary Python `eval`/`exec` and `py::call` imports/invokes arbitrary Python modules in a child interpreter, yet `syle_lsp`, `examples/10_ffi_and_interop.syl`, `tests/ffi_and_packages.rs`, and docs treated it as gated by `Capability::Process`.
- **Evidence:** `crates/syle_stdlib/src/lib.rs:722-746, 943-967`, `crates/syle_types/src/lib.rs:18-20`, `crates/syle_lsp/src/analysis.rs:3309, 3392-3393`, `crates/syle_cli/tests/ffi_and_packages.rs:190-290`.
- **Chosen Solution:** Enforce `Capability::PythonHost` uniformly across `syle_types`, `syle_sema`, `syle_stdlib`, `syle_lsp`, `syle_cli::tools`, `examples/10_ffi_and_interop.syl`, `docs/`, and tests. Add a child-process execution timeout guard where safe/feasible, keep `sys::exec` on `Process`, and explicitly document `PythonHost` as an unsandboxed host-code execution boundary in `docs/SECURITY.md` and `docs/LANGUAGE_SPEC.md`.
- **Alternatives Considered:** Deleting `py::eval_json`; rejected as an unnecessary breaking removal of an intentional Stage-4A interoperability feature when explicit narrowing via `PythonHost` resolves the confusion cleanly.
- **Compatibility Impact:** Code calling `py::eval_json` or `py::call` must declare `Require capability PythonHost.` (and allow `PythonHost` in `syle.toml` if an allowlist is configured); `Process` alone is now rejected (`E0401`/`E0403`). Note that `examples/10_ffi_and_interop.syl` and `tests/ffi_and_packages.rs` are updated accordingly.
- **Tests Added:** Cross-denial tests proving `Process` does not grant `py::*`, `PythonHost` does not grant `sys::exec`, and `--deny-capability=PythonHost` blocks runtime invocation.
- **Remaining Limitations:** Once `PythonHost` is granted, the host Python interpreter itself is NOT sandboxed by Syle.

---

## Decision DEC-04: Harden Playground Server Resource Limits, Loopback Guard & Root Confinement
- **Problem:** `syle playground` accepted unbounded `Content-Length` bodies, had no socket read/write timeouts, spawned unbounded threads, emitted `Access-Control-Allow-Origin: *`, and permitted remote `--host` binding by default; simultaneously `syle_lsp` lacked canonical root confinement on local `Use module` imports.
- **Evidence:** `crates/syle_cli/src/playground.rs:98-130, 491-571`; `crates/syle_lsp/src/analysis.rs:390-540`; `crates/syle_cli/src/pipeline.rs:499-591`.
- **Chosen Solution:**
  1. Playground: Enforce 64 KiB header cap + 256 KiB request body cap (`413 Payload Too Large`), 5-second socket I/O timeouts, `Arc<AtomicUsize>` bounded concurrent worker limit (`16`, returning `503 Service Unavailable` when exceeded), loopback-only `--host` unless `--allow-remote` is explicitly passed, and restrict CORS `Access-Control-Allow-Origin` to matching localhost/loopback origins (no wildcard `*` by default). Also execute compile payloads on a bounded worker thread with a wall-clock wait timeout (`5s`, returning `504` / timeout JSON error if stalled).
  2. Module resolution: Mirror `E0122` canonical root confinement + explicit `..` / rooted-path rejection across BOTH `crates/syle_cli/src/pipeline.rs` and `crates/syle_lsp/src/analysis.rs` (`resolve_modules_recursive` / `find_module_file`).
- **Alternatives Considered:** Disabling `Use module` inside playground altogether; rejected because examples or valid local example modules inside `examples_dir` still work safely when confined to `examples_dir`.
- **Compatibility Impact:** Programs compiled in playground >256 KiB or traversing outside `examples/` are rejected; remote exposure requires explicit `--allow-remote`.
- **Tests Added:** Oversized request body (`413`), concurrency cap test, non-loopback `--host` refusal without `--allow-remote`, playground `Use module` path traversal rejection (`E0122`), and LSP/CLI traversal + symlink tests.
- **Remaining Limitations:** Rust-side WASM/native compilation in playground runs in-process without OS cgroup memory limits, so per-request thread bounds and input caps provide practical protection rather than multi-tenant untrusted sandboxing.

---

## Decision DEC-05: Truthful Representation of Native (`rustc`), C99 (`cc`), and Self-Hosting Scope
- **Problem:** Several docs (`README.md`, `CHANGELOG.md`, `docs/ARCHITECTURE.md`) overstated native emission as direct machine code, C99 as fully verified despite no host `cc` on PATH, and `selfhost/` as a "Stage-2 self-hosting fixpoint".
- **Evidence:** `crates/syle_codegen/src/native.rs:138-183` (emits Rust + runs `rustc`), `crates/syle_codegen/src/c99.rs:117` (`find_c_compiler() == None` locally), `crates/syle_cli/tests/selfhost_bootstrap.rs:297-404` (runs Stage-1 frontend twice via Rust Stage-0 `native` target).
- **Chosen Solution:** Preserve existing tests and git history/tags untouched; update `docs/ARCHITECTURE.md`, `docs/LANGUAGE_SPEC.md`, `docs/COMPATIBILITY.md`, `docs/SECURITY.md`, `README.md`, `CLI help`, and CI (`.github/workflows/ci.yml` configuring C compiler execution check on Linux/macOS/Windows CI runners) to state exact verified mechanisms and document a realistic roadmap for true compiler self-hosting.
- **Alternatives Considered:** Renaming tests or downgrading/deleting Git tag `v1.0.0`; rejected per mission rules (preserve published tags/history and report honestly).
- **Compatibility Impact:** Documentation and help accuracy only; CLI flags and target names (`--target native`, `--target native-c`, `--target c`, `--target wasm`) remain unchanged.
- **Tests Added:** Extended cross-backend numeric parity tests (`F-08`) across VM, Native, and WASM (plus C99 runtime execution whenever a C compiler is detected).
- **Remaining Limitations:** Local C99 runtime execution remains skipped/unverified on this host due to missing host C compiler; true Stage-2 compiler self-compilation requires implementing semantics, safety, optimization, and codegen in Syle.
