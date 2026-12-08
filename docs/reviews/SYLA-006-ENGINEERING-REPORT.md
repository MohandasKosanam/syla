# SYLA-006 — Engineering report (final consolidation)

> **Identity note (SYLA-IDENTITY-001):** early sections of the historical
> mission record use the pre-migration `syle` spelling that was actually
> executed at the time. Current commands, crates and files use `syla` / `SYLA_`.

Branch: `syle-autonomous-correction` (local checkpoints; nothing pushed).
Latest verified checkpoint: see the commit for this report.

## Summary

SYLA-006 is reconciled objective by objective against the actual repository.
Features were not classified as complete because a related file or API exists:
each row below names the implementation and the executed evidence. The final
consolidation added opaque-handle safety restrictions, a SHA-256-authenticated
incremental build cache, a genuine VM reactive-signal vertical slice, and a
shared foreign-ABI metadata predicate, while preserving all previously verified
behaviour.

## Verification levels

| Level | Evidence |
| --- | --- |
| Source written | crates `syla_types`, `syla_sema`, `syla_safety`, `syla_ir`, `syla_vm`, `syla_cli`, `syla_codegen` |
| Compiler check | `cargo check --workspace --locked` exit 0 |
| Artifacts generated | native executable, C99 source/executable, `.wasm`, `.wat`, Rust, C header |
| Artifacts validated | host C compiler accepted C99; Node instantiated WASM; native executables executed |
| Programs executed | VM, native, C99 (`native-c`), WASM (Node) |
| Semantics verified | independent expectations in the suites listed below |
| Cross-backend conformance | `backend_parity`, `conformance`, `wasm_bytes_semantics`, `c99_backend`, `text_semantics` |
| Regression qualification | `SYLA_REQUIRE_CC=1 cargo test --workspace --locked --no-fail-fast` = **330 passed, 0 failed** |

## Gates (exact)

- `cargo check --workspace --locked`: exit 0.
- `cargo clippy --workspace --all-targets --locked -- -D warnings`: exit 0.
- `SYLA_REQUIRE_CC=1 cargo test --workspace --locked --no-fail-fast`: **330 passed, 0 failed**.
- `cargo build --release --locked --bin syla`: exit 0.

Test suites added or extended in the final increments:

| Suite | Tests | What it proves |
| --- | ---: | --- |
| `ffi_mut_buffer` | 7 | caller-visible writes, zero capacity, negative/overflowing lengths, repeated calls, capability denial, VM refusal |
| `ffi_handle` | 10 | create/release counters, use-after-release, double-release, clone rejection, container clone rejection, spawn rejection, Integer→Handle cast rejection, null handle, independent ownership, VM parity |
| `incremental_cache` | 9 | clean/warm equivalence, source invalidation, target/opt keying, corruption recovery, same-length corruption, deleted module, disable switch, CLI, entry-identity isolation |
| `reactive` | 6 | automatic recomputation without refresh, chain propagation, fan-out, repeated set, spawn rejection, explicit native failure |

## Acceptance matrix

| # | Required capability | Actual implementation | Backends | Evidence | Classification |
| --- | --- | --- | --- | --- | --- |
| 1 | Mutable caller-owned foreign output buffers | `mutably borrow buf: Bytes` → `*mut u8` + capacity; count validated and buffer truncated | native; VM refuses explicitly | `ffi_mut_buffer` (7) | IMPLEMENTED_AND_VERIFIED |
| 2 | Opaque foreign-resource handles | `Handle`, non-Copy, consumed by foreign calls; release via foreign function | native + VM | `ffi_handle` (10) | IMPLEMENTED_AND_VERIFIED |
| 3 | Handle safety consolidation | Integer cast rejected; `Clone` of handle or container rejected (E0232); spawn capture rejected (E0307); null is foreign policy; no automatic destructor | sema/safety; native + VM | `ffi_handle` 10 tests | IMPLEMENTED_PARTIALLY_VERIFIED (single handle identity, no borrowed handles or auto-cleanup) |
| 4 | Compiler phase instrumentation | `PhaseTimings` lex/parse/modules/sema/safety/lower/optimize/overhead/total, emitted with `SYLA_TIMINGS` | all compiler paths | `timing.rs`, recorded baselines | IMPLEMENTED_AND_VERIFIED |
| 5 | Reproducible benchmarks | `syla bench` with warm-up, separate build/run times, C99 column, artifact sizes, phase timings | VM, native, C99, WASM | `SYLA-006-PERFORMANCE-BASELINE.md` | IMPLEMENTED_AND_VERIFIED |
| 6 | Typed IR verification | structural verifier (blocks, jumps, register bounds, names) before any backend | all | 9 `syla_ir` unit tests + whole corpus | IMPLEMENTED_AND_VERIFIED |
| 7 | Optimizer correctness / differential | IR passes exercised by parity across VM/native/C99/WASM on examples, apps, conformance fixtures | all | `backend_parity`, `conformance` | IMPLEMENTED_PARTIALLY_VERIFIED (no formal proof) |
| 8 | Shared semantic metadata | `Type::ffi_scalar_name`/`is_ffi_scalar` shared by sema + IR; builtin registry in sema consumed by VM/native/WASM/LSP | all | workspace compile + suites | IMPLEMENTED_AND_VERIFIED |
| 9 | Incremental compilation | project-local artifact cache: SHA-256 authenticated, toolchain/compiler-identity keyed, atomic, bounded, confined | `syla build` | `incremental_cache` (9); cold 10.3 s → warm 0.32–0.36 s | IMPLEMENTED_AND_VERIFIED (coarse whole-artifact, not fine-grained) |
| 10 | Reactive computing | `Signal<T>`, `reactive::cell/derive/get/set`, dependency graph, BFS invalidation, cycle guard, E0308 | VM only (Integer slice); native/C99/WASM explicit failure | `reactive` (6) | IMPLEMENTED_PARTIALLY_VERIFIED |
| 11 | Genuine asynchronous execution | `await` joins an OS thread; no suspension/resumption | VM + native | `EXECUTION_MODEL.md` §9 | DEFERRED (documented, not simulated) |
| 12 | Structured concurrency | `spawn`, `TaskScope`, `CancellationToken`, bounded channels, cancellation | VM + native; WASM single-threaded profile | `structured_concurrency`, `bounded_channels`, `channel_typing` | IMPLEMENTED_AND_VERIFIED |
| 13 | Foreign spans | `borrow data: Bytes` → `(const uint8_t*, size_t)` | native; VM explicit refusal | `ffi_span` | IMPLEMENTED_AND_VERIFIED |
| 14 | Architectural modularization | WASM runtime already one cohesive `build_*` helper per function over a shared `RtIndices`; ABI metadata consolidated; no cosmetic split | all | assessment below | IMPLEMENTED_PARTIALLY_VERIFIED (assessment, no risky split) |
| 15 | Standard library | text, bytes, math, collections, path, fs, json, time, sys, net, concurrency, ffi, reactive | backend-dependent | application suites | IMPLEMENTED_PARTIALLY_VERIFIED (not every builtin on every backend) |
| 16 | Human-readable language evolution | four syntax styles (English/conventional/math/hybrid) lowering to identical IR | all | `all_four_syntax_styles_produce_identical_ir_and_output` | IMPLEMENTED_AND_VERIFIED |
| 17 | Developer tooling | CLI, REPL, formatter, LSP, playground, benchmark, doc, graph, `cache info/clear` | host | `manifest_and_lsp`, `playground_and_bench`, `release_v1` | IMPLEMENTED_AND_VERIFIED |
| 18 | Practical applications | 24 application programs including concurrency, bytes, modular and dual-syntax forms | VM/native/C99/WASM as applicable | `applications` (23) | IMPLEMENTED_AND_VERIFIED |
| 19 | Security qualification | capability gates, module path confinement, playground isolation, adversarial/fuzz inputs, cache confinement + SHA-256 | all | `security_hardening`, `adversarial_compiler`, `fuzz_robustness` | IMPLEMENTED_PARTIALLY_VERIFIED (no formal guarantee) |
| 20 | Self-hosting preparation | `selfhost/*.syla` lexer/parser/AST/IR plus stage-parity bootstrap tests | SYLA on VM/native | `selfhost_bootstrap` | IMPLEMENTED_PARTIALLY_VERIFIED (not an independent full bootstrap) |

## Measured work

- Native call/frame cost (earlier increment): `fib_recursive` native `-O0`
  353.2 ms → 207.5 ms (1.70×), `-O2` 178.5 ms → 122.0 ms (1.46×), same binary
  and benchmark, interleaved runs.
- Incremental build (debug compiler, `examples/08_self_hosting_mini_eval.syla`):
  cold 10 286 ms → warm 317–355 ms on the consolidated SHA-256 cache (~29–32×).
  Warm cost is process start + toolchain query + source fingerprint + copy; the
  cold cost is dominated by the native backend's `rustc` invocation.
- Frontend cost alone (`syla check`) is ~126 ms, which is why a module-level IR
  cache was assessed and not added: whole-artifact reuse already skips the
  backend, and finer-grained reuse would add invalidation risk without a measured
  win.

## Defects found and fixed during consolidation

1. **Cache key collision across entry files.** Hashing the whole project source
   tree without the entry identity meant different programs in one directory
   shared a key; the full suite surfaced wrong native outputs. The entry's
   canonical relative (or absolute) identity is now always hashed, and
   `different_entries_in_one_root_do_not_collide` fails on the old design.
2. **Same-length artifact corruption was undetectable.** Length-only validation
   accepted corrupted bytes; entries now carry SHA-256 and
   `same_length_artifact_corruption_is_detected` exercises it.
3. **Reactive blocker was misclassified as architectural.** `call_builtin` lacks
   an evaluator, but the VM dispatcher has one; the slice moved to the VM
   dispatch path and now executes genuine automatic recomputation.
4. **New diagnostic codes were undocumented.** `E0232`, `E0307`, `E0308` were
   added to `docs/DIAGNOSTICS.md` (the release taxonomy test enforces this).

## Architecture assessment

- `wasm_rt.rs` (≈11.7k lines) emits one WebAssembly function per runtime helper
  over a shared `RtIndices`/`FnBuilder`. Helpers are already single-purpose and
  individually exercised through emitted modules. Splitting the file would only
  redistribute code and risk index drift; no measured duplication or rebuild
  coupling justifies it. The shared index table is deliberate and verified by
  the WASM suites.
- Foreign ABI knowledge was duplicated between sema and IR; it is now one
  predicate on `Type`, and sema/IR both consume it.
- Reactive evaluation and invalidation are serialized on the owning VM; signals
  cannot be captured by `spawn` (E0308). Dynamic dependency sets and non-Integer
  signals are explicitly unsupported rather than approximated.

## Recorded limitations

- One opaque `Handle` identity; nominal per-resource handle types are not
  implemented. Borrowed handle parameters and automatic cleanup are intentionally
  absent.
- Reactive signals are VM-only, Integer-only, with fixed dependencies.
- `await` joins a thread; it is not suspension/resumption.
- The incremental cache is project-local and not a defence against a local
  attacker who can rewrite both metadata and artifact; `build` never executes a
  cached artifact.
- Security is qualified by adversarial tests, not by a formal guarantee.
- Self-hosting has verified stage parity, not an independent full bootstrap.

## Classification

`SYLA_COMPREHENSIVE_COMPILER_MATURITY_PARTIALLY_VERIFIED`

All objectives are reconciled with executed evidence. The remaining
`PARTIALLY_VERIFIED`/`DEFERRED` items are stated above with their concrete
limitations; none is presented as complete because source files exist.
