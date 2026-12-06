# Syle Architecture Audit — Phase One (Read-Only)

> **Identity note (SYLA-IDENTITY-001):** this record predates the SYLA identity migration. Commands, crate names, environment variables and project file names quoted below are the historical `syle` spellings that were actually executed at the time. Current equivalents use `syla` — see `docs/IDENTITY_MIGRATION.md`.

**Audit date:** 2026-12-03
**Workspace audited:** `C:\Users\mohan\Downloads\syla`
**Git root:** same path. **Branch:** `main` (tracking `origin/main`), single commit `e7c8b19 "Release Syle v1.0.0 (Edition 2026)"`.
**Working tree at audit start:** 11 modified, uncommitted files (`+363 / -24`).

This report is based on source inspection and executed commands, not on README or CHANGELOG claims.
Every finding below cites the file and location observed. Where a property was **not** verified, it is
labelled as unverified rather than reported as broken.

**No source file was modified to produce this report.** No file outside the workspace was read or
written. No commit, tag, push, or release action was taken.

---

## 0. Method and Baseline

### Commands actually run

| Command | Result |
| --- | --- |
| `git rev-parse --show-toplevel`, `git status --short --branch`, `git log --oneline` | Confirmed root, branch, 11 dirty files, 1 commit |
| `cargo test --workspace --no-fail-fast` | **exit 0** — 109 tests passed, 0 failed, 0 ignored |
| `cargo fmt --check` | **exit 1** — diff reported in nearly every crate (see F-12) |
| `cargo clippy --workspace --all-targets -- -D warnings` | **exit 101** — fails on uncommitted code (see F-01) |
| `syle --version` | `Syle 1.0.0 (Edition 2026)` |
| `syle run examples/01_four_styles.syla` | prints `2000 / 2000 / 60 / 110` |
| `syle check` on `Make the application better.` | rejected, `E0105`, span + caret rendering correct |
| `syle check` on undeclared `fs::read_file` | rejected, `E0401`, correct span |
| `which gcc cc clang cl` | **none found** — no C compiler on PATH |
| `which node` | found (`/c/Program Files/nodejs/node`) |

### Scale

15 workspace crates, ~43.7k lines of Rust, ~42 `.rs` files. Zero third-party crates in
`Cargo.lock` (only the 15 workspace packages). The "zero external Rust dependencies" claim is
**true as stated**; it does not imply zero external *tools* (see F-02).

---

## 1. Current Architecture

The conceptual pipeline in the vision is largely honoured:

```
source → syle_lexer → syle_parser → syle_ast → syle_sema → syle_safety
       → syle_ir → syle_opt → { syle_vm | syle_codegen::{native, wasm, c99} }
```

| Crate | Lines | Actual responsibility (verified) |
| --- | ---: | --- |
| `syle_diagnostics` | 451 | `Span`, `SourceMap`, `Diagnostic`/`DiagnosticBag`, human + JSON rendering |
| `syle_lexer` | 843 | Single-file scanner, `E0001`–`E0011` |
| `syle_ast` | 370 | `Program`/`Stmt`/`Expr`/`TypeExpr`; `SyntaxStyle` has **3** variants |
| `syle_parser` | 3788 | Multi-dialect recursive descent + precedence climbing; `E0105`/`E0107` guards |
| `syle_types` | 383 | `Type` enum, `TypeCtx` unification, `Capability` enum |
| `syle_sema` | 2285 | Inference, symbol resolution, builtin signatures, capability checks |
| `syle_safety` | 2043 | Move/borrow state machine, `E0301`–`E0306`, NLL-style last-use expiry |
| `syle_ir` | 1683 | Register/CFG IR with explicit `Drop` |
| `syle_opt` | 444 | Folding, algebraic identities, DCE, unreachable-block pruning |
| `syle_vm` | 1032 | Register-machine interpreter, `Task` via `std::thread`, `Test` runner |
| `syle_codegen` | 12086 | Rust-source emitter (+`rustc`), WASM emitter, C99 emitter (+`cc`), FFI runtime |
| `syle_stdlib` | 1717 | `Value`, `RuntimePolicy`, builtin dispatch incl. `py`/`fs`/`net`/`sys` |
| `syle_ai_bridge` | 86 | Offline rule translator; outside the pipeline |
| `syle_lsp` | 7655 | JSON-RPC, analysis, formatter, features |
| `syle_cli` | 8821 | `init/run/check/build/emit/fmt/test/lsp/repl/assist/doc/graph/pkg/bench/playground` |

**Duplicated logic of concern:** `syle_lsp/src/analysis.rs` re-implements a large portion of
`syle_sema`'s builtin signature table (e.g. `"parse_int"`, `"Set::new"` at
`crates/syle_lsp/src/analysis.rs:3340-3346`, mirroring `crates/syle_sema/src/lib.rs:226-281`).
Two signature tables that must be kept in sync by hand is a structural drift hazard (F-11).

---

## 2. Current Language Feature Inventory

Present and exercised by the test suite: `Edition`/`Module` declarations, four surface dialects
(English / conventional / mathematical / mixed-by-statement), `Require capability`,
`Use extension`, `Extend grammar rule`, `Extern "C"`, `Let`/`Constant`/`Set`, typed and untyped
bindings, `If`/`While`/`Repeat`/`For each`/`For .. from .. to`, `Define function`/`To ... given`/`fn`,
`Match` with variant patterns, `Record`, `Choice`, `impl`, generics, closures, `?` propagation,
`Option`/`Result` combinators, `List`/`Map`/`Set`/`Tuple`, `Task`/`Await`/`spawn`/`Channel`,
`Borrow`/`Mutably borrow`/`Move`/`Clone`, `as` casts, `Test`/`Assert`, FFI, `py::eval_json`/`py::call`,
`[dependencies]` + `syle.lock`, LSP, playground, VM/WASM/native/C99 backends.

Not present as first-class despite documentation: `Set` is **not** a `Type` variant (F-05);
"hybrid" is not a `SyntaxStyle` variant (F-13).

---

## 3. Compiler Pipeline

Ordering matches the intended design. Two deviations matter:

- **Module resolution happens inside the parser driver in the CLI**, after parsing, by mutating the
  AST's statement list (`crates/syle_cli/src/pipeline.rs:449-500`). Imports are therefore a
  CLI-level pre-pass, not a language-level name-resolution phase. The LSP has its own separate
  resolver (`syle_lsp/src/analysis.rs`). This is the main architectural split.
- **The parser mutates program semantics**, not just syntax: the uncommitted WIP injects a
  `RequireCapability` statement into the AST (`crates/syle_parser/src/lib.rs:304-330`). See F-04.

Backends consume `IrModule` only. I found no backend that re-parses Syle or re-implements grammar,
which is the right property.

---

## 4. Actual Backend Implementation Details

| Target | Real mechanism | Evidence |
| --- | --- | --- |
| VM | `syle_vm::execute` over register IR | `crates/syle_vm/src/lib.rs` |
| `--target native` | **Emits Rust source, invokes `rustc`** | `crates/syle_codegen/src/native.rs:138-183`, `find_rustc()` at `:185-214` reads `RUSTC` env, else `PATH`, else `~/.cargo/bin/rustc` |
| `--target wasm` | Hand-written WASM 1.0 binary + `_start`, 4 `env` imports | `crates/syle_codegen/src/wasm.rs`, verified executing in Node |
| `--target c` | Emits ISO C99 text only | `crates/syle_codegen/src/c99.rs` |
| `--target native-c` | Emits C then invokes `cc`/`clang`/`gcc`/`cl` | `crates/syle_codegen/src/c99.rs:98-145` |

**This is not direct machine-code generation.** The native path is a source-to-source lowering to
Rust followed by a full `rustc` invocation. That is a legitimate strategy, but it is a *toolchain
dependency*, and the resulting binary's behaviour inherits rustc's semantics and optimization.

The WASM path is genuine direct binary emission and is the strongest verified artifact.

---

## 5. Safety and Security Assessment

### 5.1 Implemented safety guarantees (verified by source + tests)

`syle_safety` tracks per-binding `OwnState` (`Owned`/`Moved`/`MaybeMoved`), partial field moves,
shared/mutable borrow sets with last-use expiry (NLL-like), loop-move detection, and reference-escape
rejection, emitting `E0301`–`E0306`. Tests cover use-after-move, borrow conflicts, conditional
moves, partial moves, closures capturing, `spawn` capture rejection, and NLL across match arms
(`crates/syle_safety/src/lib.rs:1890-2043`).

### 5.2 Guarantees explicitly NOT provided (do not claim Rust-equivalence)

- No lifetime *parameters*; borrows are tracked per-variable, not per-region.
- No reborrowing, no two-phase borrows, no borrow-of-borrow refinement.
- `Type::Any` unifies with anything (`crates/syle_types/src/lib.rs:283`), so any builtin typed
  `Any` (`join`, `Channel::new`, `Some`, `channel`) silently defeats static checking at that point.
- The **C99 backend is not memory-safe by construction**; its `SyleVal` runtime was not audited for
  lifetime or refcount correctness in this pass (unverified, not claimed broken).
- FFI results carry no ownership or lifetime guarantees across the ABI.

### 5.3 Findings

**F-03 (Critical) — `py::eval_json` is arbitrary Python code execution behind one capability.**
`crates/syle_stdlib/src/lib.rs:721-729` forwards user source to a Python subprocess whose script calls
`eval(code, ns, ns)` and falls back to `exec(code, ns, ns)` (script text at
`crates/syle_stdlib/src/lib.rs:~950-960`, invoked in `invoke_python_bridge`). The only gate is
`Capability::Process`. The same capability gates `sys::exec` (`crates/syle_stdlib/src/lib.rs:691-697`),
i.e. arbitrary command execution. Therefore "Process" is effectively total host code execution, and
`Require capability Process.` reads as far narrower than it is.
*Correction:* either remove `py::eval_json`, or replace it with a declared, audited function-call ABI
(`py::call` only) and split `Process` into `ProcessSpawn` and a separate, documented `PythonEval`;
`docs/LANGUAGE_SPEC.md` must state that this boundary voids Syle's safety guarantees.
*Tests:* attempt `py::eval_json` with `subprocess`/`open`/`os.system` payloads and assert the
capability model's documented behaviour matches what actually happens.

**F-15 (High) — Playground is an unauthenticated compile service with no resource bounds.**
`crates/syle_cli/src/playground.rs`: `POST /api/compile` accepts arbitrary source (`:437-470`),
spawns an **unbounded thread per connection** (`:117-124`), advertises `Access-Control-Allow-Origin: *`
(`:571-590`), reads `Content-Length` with no cap into memory (`:495-530`), and applies **no compile
timeout or memory limit**. Default bind is `127.0.0.1` (good) with `--host` override (documented).
*Correction:* cap body size, cap concurrent compiles, add a compile deadline, drop `*` CORS or make
it opt-in, and refuse `--host` outside loopback unless an explicit `--allow-remote` is passed.
*Tests:* oversized body, 50 concurrent requests, slow/recursive input, and non-loopback bind refusal.

**F-16 (High) — Module resolution is not confined to a base directory.**
`crates/syle_cli/src/pipeline.rs:468` does `base_dir.join(&rel_path)` with no canonicalisation or
containment check, so `Use module ../../x` escapes the base. In the playground the base is the
examples directory (`playground.rs:449-455`), making the compile endpoint a relative file-read
primitive for `.syla` files.
*Correction:* canonicalise and verify the resolved path stays under an allowed root.
*Tests:* `Use module ../../etc/passwd` and a symlink escape must both be rejected.

**F-04 (High) — Uncommitted WIP makes capability declaration implicit.**
`crates/syle_parser/src/lib.rs:304-330` inserts `RequireCapability{SystemEnv}` into the AST whenever
the new `ask` form is used. Consequences: (a) the declared-capability set depends on parser state,
not on source text; (b) `Let number be an integer.` now silently means "read a line from stdin",
which collides with the spec's `Let x be an integer with value N` reading; (c) no test covers `ask`
in `crates/*/tests` or in the inline suites I searched. This work is **uncommitted** and must be
reviewed and specified before it is allowed near `main`.

---

## 6. Test Coverage and Gaps

**Verified passing:** 109 tests, exit 0. The strongest suites are
`backend_parity.rs` (VM vs native vs WASM-via-Node, including a runtime-trap parity case),
`selfhost_bootstrap.rs`, `fuzz_robustness.rs`, `manifest_and_lsp.rs`, and the per-crate inline tests.

**Gaps (evidence-based):**

- **F-06 (High) — C99 runtime behaviour is unverified in this environment.** `tests/c99_backend.rs:143`
  guards the differential half behind `if let Some(_cc) = c99::find_c_compiler()`. No C compiler is
  installed here, so the suite passed while executing **zero** generated C. C99 is structurally
  verified and byte-identical to `syle emit c`, and that is all that is proven today.
- **F-07 (High) — No self-hosting fixpoint exists.** `selfhost_stage2_fixpoint_parity`
  (`crates/syle_cli/tests/selfhost_bootstrap.rs:243+`) builds stage 1 with rustc, runs it twice on the
  six `selfhost/*.syla` files, asserts byte-identical output between the two runs, and compares
  function names/params against the Rust compiler's IR. It never produces a stage-2 compiler, never
  compiles the compiler with the compiler, and never checks a fixpoint. The CHANGELOG claim of a
  "full Stage-2 self-hosting fixpoint" is **not supported by this test**.
- **F-08 (Medium) — Numeric divergence is untested.** `Integer` is `i64` and `Float` is `f64` in all
  paths, but release-mode wrapping (Rust/WASM) versus signed-overflow UB (C99) and VM arithmetic on
  `/` and `%` by zero are not compared across backends. Untested, therefore unknown.
- **F-09 (Medium) — No grammar-ambiguity corpus.** Ambiguity rejection is tested by ~4 inline cases
  (`crates/syle_parser/src/lib.rs:3766-3776`). There is no differential "these N phrasings must all
  be rejected" table tied to the EBNF.
- **F-10 (Medium) — No capability/security test asserting that sandbox denial actually stops the
  operation at runtime** for `net`, `fs`, or `py` (the `E0401`/`E0403` static paths are tested).

---

## 7. Documentation Inconsistencies

- **F-13 (Medium)** `README.md` table claims four equivalent styles; `syle_ast::SyntaxStyle`
  (`crates/syle_ast/src/lib.rs:12-17`) has three. "Hybrid" is a mix of statements, not a style.
- **F-14 (Medium)** `docs/LANGUAGE_SPEC.md:1` is titled "Edition 2026, v0.1" while `Cargo.toml`,
  README and `CHANGELOG.md` say `1.0.0`. The spec is the document that should define the version.
- **F-17 (Medium)** `GEMINI.md` describes `E0107` as "malformed expression/punctuation" while
  `docs/DIAGNOSTICS.md` defines `E0107` as chained comparison/range or nesting > 64. Two documented
  meanings for one code.
- **F-02 (High)** "zero-external-dependency compiled programming language" is true of Cargo and false
  of the native and C99 build paths, which require `rustc` and a C compiler at run time. The
  documentation must separate *Rust crate dependencies* from *external toolchain requirements*.
- **F-05 (Medium)** `docs/LANGUAGE_SPEC.md §6` lists `Set<T>` among built-in composites; `Type` has no
  `Set` variant and `Set<T>` is represented as `Type::Record{name:"Set"}`
  (`crates/syle_sema/src/lib.rs:513-521`), which also makes any user `record Set` collide with the
  builtin.

---

## 8. Feature Scope Assessment

Full classifications are deferred to `docs/FEATURE_SCOPE.md` (Phase Five; not created in this pass).
Provisional read:

- **Core and required:** lexer/parser/AST, types, sema, safety, IR, VM, diagnostics, CLI, the four
  expression dialects, records/choices/match, `Option`/`Result`/`?`, `List`/`Map`.
- **Supported, needs correction:** `Set` (typing asymmetry, F-05), WASM (verified, but parity suite is
  example-shaped), native (toolchain contract undocumented, F-02), C99 (unexecuted, F-06).
- **Experimental / should be labelled:** `Extend grammar rule` (user-defined grammar rules in a
  production language are a large long-term commitment), `py::*` (F-03), playground (F-15/F-16),
  self-hosting (F-07).
- **Deferred candidates:** LSP `rename`/`codeAction`, `syle bench`, `AI bridge`.
- **Remove only with explicit approval:** nothing. No feature should be removed in Phase One.

---

## 9. Compatibility Risks

- The uncommitted `ask` work changes the meaning of an existing statement shape
  (`Let x be an integer.`), which is a **breaking semantic change** to Edition 2026 if merged
  (F-04). It must not enter a released edition without a spec change and an edition decision.
- `Type::Any` in builtin signatures means tightening types later will break existing programs.
- `Set`-as-`Record` is an internal representation that will need a migration path if a real `Set`
  type is introduced (F-05).
- `syle.lock` is a SHA-256 of local paths only; it provides no publisher authentication, so it cannot
  be relied on as a trust mechanism. It should be documented as integrity-only.

---

## 10. Release-Readiness Assessment

`1.0.0` is **not justified by the evidence in this repository**:

| Criterion | Status |
| --- | --- |
| Stable grammar | EBNF exists, but E0107/E0105 semantics differ across docs (F-17) |
| Stable semantic spec | Spec title says v0.1 (F-14); `Set` undocumented internally (F-05) |
| Reliable compiler behaviour | Tests pass (109) but the tree breaks the project's own clippy gate (F-01) |
| Documented compatibility rules | Absent (`docs/COMPATIBILITY.md` does not exist) |
| Adequate conformance | One `.syla` suite + example-shaped parity tests; no ambiguity corpus (F-09) |
| Verified backend behaviour | WASM yes; native yes via rustc; **C99 execution unverified** (F-06) |
| Reproducible builds | Not established (rustc/cc version unpinned, no `--remap-path-prefix`) |
| Clear security boundary | Undermined by F-03/F-15/F-16 |
| Install/packaging verified | Installers and CI exist; not executed in this audit |

**Recommendation:** publish the language as `0.10.0`/`1.0.0-preview` (or keep `1.0.0` only as an
unreleased tag) until F-01/F-02/F-06/F-07 and the doc contradictions are closed. The edition name
"Edition 2026" can stay regardless of the version number.

**F-01 (High) — Working tree fails the project's own CI gate.**
`cargo clippy --workspace --all-targets -- -D warnings` → **exit 101**,
`error: field read_line_import is never read` at `crates/syle_codegen/src/wasm_rt.rs:209`.
That field is introduced by the uncommitted diff (it is absent from
`git show HEAD:crates/syle_codegen/src/wasm_rt.rs`), so the failure is caused by WIP, not by `main`.
`.github/workflows/ci.yml` runs exactly this command with `RUSTFLAGS: -D warnings`, so committing the
WIP as-is would turn CI red.

---

## 11. Prioritized Correction Plan

### Stage A — Project integrity (no behaviour change)
1. Preserve the 11 uncommitted files; create `syle-correction` branch from `main`.
2. Fix F-01 (either wire `read_line_import` into the runtime or mark the WIP field appropriately) so
   clippy is green again.
3. Decide on F-04's `ask` design **before** it is committed (see blocking decision below).

### Stage B — Specification alignment (documentation only)
4. F-14, F-17, F-02, F-13, F-05: correct spec/README/GEMINI/DIAGNOSTICS so one authority exists.
5. Create `docs/SEMANTICS.md`, `docs/COMPATIBILITY.md`; reconcile `GRAMMAR.ebnf` with the parser's
   actual keyword tables.

### Stage C — Security (highest functional risk)
6. F-03: constrain or remove `py::eval_json`; split the `Process` capability.
7. F-15/F-16: bound the playground and confine module resolution.
8. F-10: runtime sandbox denial tests.

### Stage D — Backend truth
9. F-06: run C99 differential execution on a machine with `cc`; otherwise publish C99 as
   "structural only".
10. F-08: numeric differential tests (`/`, `%`, overflow, conversions) across VM/native/WASM/C99.

### Stage E — Self-hosting honesty
11. F-07: either implement the real stage-2 → stage-3 fixpoint, or restate the CHANGELOG/ARCHITECTURE
    claim as "self-hosted frontend with structural IR parity (no fixpoint)".

### Stage F — Versioning
12. Re-derive the version from the criteria table above; do not tag or release without approval.

### Blocking decision required before Stage A completes

> **F-04:** Should `ask`/`Let x be an integer.` (a) be rejected as out of scope for Edition 2026,
> (b) become an explicit `Ask for ... into x.` statement with a *written* `Require capability
> SystemEnv.`, or (c) be deferred entirely? Option (b) is recommended: it keeps capability
> declarations explicit and does not overload `Let`.

---

## Findings Index

| ID | Severity | One-line |
| --- | --- | --- |
| F-01 | High | Working tree fails `clippy -D warnings` (WIP dead field) |
| F-02 | High | "Zero dependency" conflates Cargo deps with rustc/cc toolchain needs |
| F-03 | Critical | `py::eval_json` = arbitrary Python `eval`/`exec` behind `Process` |
| F-04 | High | Uncommitted `ask` silently injects `RequireCapability` into the AST |
| F-05 | Medium | `Set` is `Type::Record{name:"Set"}`, documented as a builtin composite |
| F-06 | High | C99 backend never executed here; no C compiler on PATH |
| F-07 | High | No self-hosting fixpoint; test checks determinism, not bootstrap |
| F-08 | Medium | Cross-backend numeric semantics untested |
| F-09 | Medium | No grammar-ambiguity corpus tied to the EBNF |
| F-10 | Medium | No runtime capability-denial tests |
| F-11 | Medium | LSP duplicates the sema builtin signature table |
| F-12 | Low | `cargo fmt --check` fails repo-wide; formatting is unenforced |
| F-13 | Medium | README claims 4 syntax styles; AST has 3 |
| F-14 | Medium | Spec says v0.1, project says v1.0.0 |
| F-15 | High | Playground: unauthenticated, unbounded threads/body, CORS `*` |
| F-16 | High | Module resolution escapes its base directory |
| F-17 | Informational/Medium | `E0107` documented with two different meanings |
