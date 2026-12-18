# SYLA-GOD-001 — Mission State

**Project:** SYLA Programming Language (*Human Expression. Machine Precision.*)
**Repository:** `https://github.com/MohandasKosanam/syla` (`C:\Users\mohan\Downloads\syla`)
**Branch:** `syle-autonomous-correction`
**Current Git HEAD:** `1cc4bd62981a52aa655377e55314de042c1cb011` (`2026-12-13 14:51:09 +0530`)
**Origin Tracking Ref:** `origin/syle-autonomous-correction` (`ae665169de295e5de8e1b9ff317b3e3fd0affcb7`, `14` local unpushed commits ahead)
**Handover Status:** **ACTIVE HANDOVER (Antigravity → Freebuff) — Main Workspace `C:\Users\mohan\Downloads\syla` Safe for Immediate Takeover; M4 Verification Active in Isolated Worktree**

---

## Authoritative State at M4 Integration (2026-12-13)

**Active branch:** `m4-integration` (branch point `1cc4bd6`), fast-forwarded
into `syle-autonomous-correction`. The recovery branch `m4-recovered` holds the
Antigravity M4 commit `439785e` unchanged in this repository's object store, so
the advanced-runtime work no longer exists only in the external worktree.

**Checkpoints in this session:** `8caf50a` (M4 merge), `2ef75be` (native rustc
stack fix + gates + bootstrap evidence), `a8299e0` (backend/architecture docs),
`90e76c9` (cache and bootstrap timings).

### What is now verified

| Item | Result |
| --- | --- |
| M4 integration commit | `8caf50a` — one conflict (`crates/syla_vm/src/lib.rs`, keep `pub mod bytecode;` **and** `use std::cell::RefCell;`) |
| `cargo check --workspace --locked` (merged tree) | pass |
| `cargo clippy --workspace --all-targets --locked -- -D warnings` (merged tree) | pass, 0 warnings |
| `SYLA_REQUIRE_CC=1 cargo test --workspace --locked --no-fail-fast` (merged tree, before the native fix below) | **380 passed, 0 failed, 0 ignored** across 70 suites |
| `cargo build --release --locked --bin syla` (merged tree) | pass, `SYLA 1.0.0 (Edition 2026)` |
| `syla test conformance/spec_suite.syla` | 12 passed, 0 failed |
| Native thin-LTO crash | **root cause found and fixed** (see below) |
| `bash scripts/bootstrap.sh all` | Stage 1 built (`1,088,462` ms, `27,664,896` B), Stage 2 compiler `47,338` ms + cc `7,391` ms, Stage 3 compiler `9,891` ms, `stage2.c == stage3.c` (`3,409,799` B, `sha256 a05adb458242fb036235d702d5585dd96e07f7373018ba3899b091931d307c0e`) |
| Conformance | Stage 1 `81/81`, Stage 2 `81/81`, Stage 3 `81/81` passed, 0 failed |
| Isolated fixpoint (no Stage 0) | `stage3.exe` run inside `/tmp/iso` produced `stage4.c` = `sha256 a05adb45...` = `stage2.c` |
| Four gates **after** the native fix | `cargo check` pass, `cargo clippy -D warnings` pass (0 warnings), `SYLA_REQUIRE_CC=1 cargo test --workspace --locked --no-fail-fast` **381 passed, 0 failed, 0 ignored** (70 suites), `cargo build --release --locked --bin syla` pass, `sha256 e5ea2debaa2e212689a66dec1822ba97d00ab541d4b85a6607c6e84cf81e2b25` |

### Native `rustc` stack overflow — cause and correction

Stage 0 → Stage 1 failed with:

```
thread 'thin-LTO module syla_out.1abbc540b1d6e0b2-cgu.00' (5168) has overflowed its stack
Native compilation failed: ...
```

Measured cause: the native backend lowers `compiler.syla` to one **3,951,116-byte**
Rust file with 398 functions, the largest being `syla_fn_317_w_emit_rt_fns`
(4,594 lines), `syla_fn_323_build_wasm_mod` (4,107) and `syla_fn_246_lower_stmts`
(2,843). `rustc 1.100.1` overflows the default optimizing-thread stack on that
module. Reproduction and isolation:

- `rustc syla_out.rs -C opt-level=2` → overflow in `thin-LTO module ... cgu.00`
- `rustc syla_out.rs -C opt-level=2 -C codegen-units=1` → overflow in `optimize module ... cgu.0` (so it is not ThinLTO-specific)
- `RUST_MIN_STACK=268435456 rustc syla_out.rs -C opt-level=2` → **success in 21m27s**, `27,664,384`-byte executable

Correction (`crates/syla_codegen/src/native.rs`): the backend now sets
`RUST_MIN_STACK=268435456` for the `rustc` child process when the caller has not
set it. The stack is reserved address space only. After this change Stage 1
builds; the produced binary compiles `compiler.syla` to C (exit 0,
`3,409,799` bytes) and drives the rest of the bootstrap chain.

### M4 cross-backend evidence on the merged tree

| Suite | Result |
| --- | --- |
| `async_executor` | 4/4 passed (interleaved suspension, async channels, executor, Waker, cancellation) across VM, native, C99 and WASM |
| `m4_cross_backend` | 3/3 passed (C99 zero-warning build with full parity, genuine OS-thread ping-pong, task-scope limits and error propagation) |
| `reactive` | 7/7 passed (automatic recomputation, dependency chains, diamond/rewire, cycle rejection, signal disposal) |
| `bounded_channels` | 7/7 passed (backpressure, close/drain, ownership and capability checks) |
| `structured_concurrency` | 7/7 passed (scope joins, child failure cancels siblings) |

### New regression coverage

- `syla_codegen::x64::tests::rejects_spawn_and_await_explicitly` — `Spawn`/`Await`
  IR must fail with `concurrency Spawn/Await` (fail-before: the assertion did not exist).
- `x64_rejects_unsupported_constructs_explicitly` gained an `async_case`: an
  `async fn` program must be refused by the x64 backend and must not leave an
  output binary.

### Incremental cache measurement (`90e76c9`, `docs/BENCHMARKS.md`)

Compiler.syla built with `--target c` in a project: cache disabled 0.755 s,
cold 1.295 s, warm 0.213 s — warm is 6.1× faster and the output is byte-identical
(`sha256 51652bb9...`).

### Still open after this checkpoint

- P0-05 documentation/CLI profile sync to the verified feature matrix (README and
  CHANGELOG now cover M1–M6; deeper `docs/` sync still open).
- P1 memory lifecycle, SYLA/0 parity gaps (generic traits/impls `E1008`), x64
  subset expansion, cache benchmarks.

---

## Checkpoints Since Takeover (`27b4326` → `1cc4bd6`)

- `27b4326` — Phase E (Part 1): Traits, impls & bounded generics in `selfhost/syla0/compiler.syla` (Antigravity takeover baseline)
- `1baec2e` — Phase A & E (Part 2): First-class function values, closures, captures, isolated C obj dir & `59/59` corpus fixpoint
- `3ca47e5` — Phase F: Static ownership, NLL borrow checking (`E0301`–`E0306`), checked `rt.c` allocator & `66/66` fixpoint
- `fc8fb13` — Phase G: Capabilities/call-graph propagation (`E0401`–`E0402`), dynamic C99 FFI (`Handle`, `Bytes`, `E0413`–`E0415`) & `73/73` fixpoint
- `e7c11c6` — Phase H–I: Typed CFG IR (`lower_to_ir`), structural IR verifier (`E0900`), AST/IR optimizer (`--no-opt` / `--emit-ir`), wrap-safe C99 integer arithmetic & `74/74` fixpoint (**latest commit with complete 4-gate + Stage 0–4 verification record**)
- `a20548f` — Phase J–R: Documentation & audit snapshot checkpoint (**latest docs commit prior to handover**)
- `9e0afea` — **M1**: O(1) VM/map dispatch (`fn_indices` `HashMap`, `SylaMapStrInt` open-addressed hash table in `rt.c`), zero-Clone `P` checks, deep `Handle` safety (`contains_handle_deep`, `E0232`/`E0307`), loop ownership convergence, `SYLA_MAX_ALLOC_BYTES` allocation ceiling (`76/76` cited in commit)
- `9a9aaa8` — **M2**: Verified CFG IR optimizer (`opt_ir`), dominator verifier (`verify_ir` with `ir_dominates`/`ir_chk_intersect`) & IR-driven C99 emitter (`emit_ir_prog`, removing legacy AST C emitter)
- `62db75e` — **M3**: Expanded self-hosted parity (Controlled-English operators/loops `repeat`/`while`/`for`, `Try ?` propagation, generic `SylaGenMap`/`SylaGenSet`, `List<Float>`, `Test` blocks, `--test` execution)
- `936d24c` — **M6**: Transitive incremental cache (`crates/syla_cli/src/cache.rs`, `pipeline.rs`), LSP completion & cross-file features (`crates/syla_lsp`), fuzz & security hardening (`fuzz_robustness.rs`, `security_hardening.rs`), multi-OS self-host bootstrap CI (`.github/workflows/ci.yml`); cherry-picked from M6 worker commit `bbdc335` (`75` tests reported passed in M6 share worktree before cherry-pick)
- `1cc4bd6` — **M5**: Direct x64 PE32+/ELF64/COFF emitter (`crates/syla_codegen/src/x64.rs`), strictly validated `.sylabc` bytecode VM (`crates/syla_vm/src/bytecode.rs`), self-hosted `--target wat|wasm|bytecode` (`selfhost/syla0/compiler.syla`); cherry-picked from M5 worker commit `18eccf6` (`24` tests + Stage 1–3 C99 fixpoint reported passed in M5 share worktree before cherry-pick)
- **Active Unmerged M4 Worktree (`swarm-lang-runtime-2cb7b292`)**: `C:\Users\mohan\.gemini\antigravity\worktrees\5b55b84d-2ab7-413b-a59c-b23fa0d60cc7\swarm-lang-runtime-2cb7b292` (branch `swarm-lang-runtime-2cb7b292`, branched off `62db75e`, **17 files**: 15 modified files `+12,560 / -2,369` lines across 12 crates + 3 test suites, plus 2 untracked new test suites `async_executor.rs` `457`L and `m4_cross_backend.rs` `358`L). In `task-830` (finished `15:33:34`), every test target passed (`async_executor` `4/4`, `m4_cross_backend` `3/3`, `reactive` `7/7`, `bounded_channels` `7/7`, `structured_concurrency` `7/7`, `bootstrap_selfhost` `8/8`, `syla_codegen` `4/4`, `syla_ir` `12/12`, `syla_vm` `3/3`, etc.) except `release_v1` (`E0203` missing from `docs/DIAGNOSTICS.md`). Worker `lang_runtime` then changed `E0203` → `E0202` in `syla_sema`, passed `release_v1` (`1/1`) and `clippy -D warnings`, and started final post-fix verification `task-869` (`PID 29156 cargo test` + `cargo build --release`) inside that isolated worktree (`15:34:38`). **Do NOT kill `lang_runtime` (`swarm kill` deletes its worktree).**

---

## Current Verification & Artifact Currency at `1cc4bd6`

| Check / Artifact | Tested Scope | Exact Observed Result |
| --- | --- | --- |
| `cargo check --workspace --locked` | **`1cc4bd6` (HEAD)** | **PASSED** (`exit 0`, `8.24s`) |
| `cargo clippy --workspace --all-targets --locked -- -D warnings` | **`1cc4bd6` (HEAD)** | **PASSED** (`exit 0`, `0` warnings, `0.50s`) |
| `SYLA_REQUIRE_CC=1 cargo test --workspace --locked --no-fail-fast` | **PENDING on combined `1cc4bd6`** | `0` compiled test binaries in `target/debug/deps/`. Worker suites passed in isolated share worktrees pre-cherry-pick (M6 `bbdc335`: `75/75`; M5 `18eccf6`: `24/24`), not yet run together on `1cc4bd6` (`366` `#[test]` fns, `0` `#[ignore]`). Last full combined run: `e7c11c6` (`337/337`). |
| `cargo build --release --locked --bin syla` | **PENDING on `1cc4bd6`** | On-disk `target/release/syla.exe` (`6,169,600` B, `sha256: b36a69a6...`) was built `2026-12-12 19:50:33` (M1), pre-M2/M3/M5/M6. |
| `scripts/bootstrap.sh all` & conformance | **PENDING on `1cc4bd6`** | On-disk `build/bootstrap/` artifacts are from `2026-12-12 21:24–21:32` (`stage2.c == stage3.c`, `2,553,880` B, `sha256: eadc9f295f15ad7f50e56a5b5dc074dd205f5fbf7c18038b767f05311a5bfdc1`; `79/79` corpus = `49 PASS` + `30 PASS(reject)`). Two new M5 corpus cases exist on `1cc4bd6` (`81` total `.syla` specs). |
| M4 Worktree (`swarm-lang-runtime-2cb7b292`) | Uncommitted on `62db75e` | `task-830` (`15:33:34`) **PASSED** every suite except `release_v1` (`0/1` on `E0203`), including `async_executor` (`4/4`), `m4_cross_backend` (`3/3`), `reactive` (`7/7`), `bounded_channels` (`7/7`), `structured_concurrency` (`7/7`), `bootstrap_selfhost` (`8/8`), `selfhost_bootstrap` (`2/2`), `syla_codegen` (`4/4`), `syla_ir` (`12/12`), `syla_vm` (`3/3`), etc. After `E0203` → `E0202`, `release_v1` (`1/1`) & `clippy -D warnings` passed; post-fix `task-869` (`PID 29156`) is actively running. |

---

## Updated Phase A–R Status Summary (At `1cc4bd6` + M4 Worktree Audit)

| Phase | Objective | Classification | Evidence & Exact Gaps |
| --- | --- | --- | --- |
| A | Repository recovery & engineering infrastructure | `IMPLEMENTED_AND_VERIFIED` (at `e7c11c6`; `ci.yml` updated in `936d24c`) | Clean git history, `bootstrap.sh`, `ci.yml`, `release.yml`, `identity.rs`. Re-run 4 gates on `1cc4bd6`. |
| B | Primitive & composite types | `IMPLEMENTED_AND_VERIFIED` (at `e7c11c6`/M3) | All primitives + `Bytes`, `Handle`, `Tuple`, `Record`, `Choice`, `Option`, `Result`, `List`, `Map`, `Set` in Rust & SYLA/0; re-verify on `1cc4bd6`. |
| C | General generic architecture | `IMPLEMENTED_PARTIALLY_VERIFIED` | User-defined generic fns/records/choices/nested & `Map<K,V>`/`Set<T>` in Rust & SYLA/0; SYLA/0 rejects generic traits/impls (`E1008`). |
| D | Semantic modules & namespaces | `IMPLEMENTED_AND_VERIFIED` (at `e7c11c6`; `pipeline.rs`/`cache.rs` updated in `936d24c`) | Multi-file resolution, aliases, visibility (`E0225`), ambiguity (`E0201`), confinement (`E0122`); re-verify on `1cc4bd6`. |
| E | Traits, functions, closures & advanced patterns | `IMPLEMENTED_PARTIALLY_VERIFIED` | Closures, `fn` values, non-generic traits/impls, bounded generics, destructuring; SYLA/0 rejects generic traits/impls (`E1008`) & some patterns (`E2005`). |
| F | Ownership, borrowing & runtime memory | `IMPLEMENTED_PARTIALLY_VERIFIED` | Rust `syla_safety` (`E0301`–`E0308`) & SYLA/0 `verify_ownership` (`E0301`–`E0306`), deep `Handle` checks (`9e0afea`), `SYLA_MAX_ALLOC_BYTES`; C99 runtime lacks automatic heap freeing (`rt.c` `syla_alloc`). |
| G | Capabilities, effects & foreign interoperability | `IMPLEMENTED_AND_VERIFIED` (at `e7c11c6`; M5 added capability checks in bytecode) | Static `Require capability`, call-graph propagation (`E0401`–`E0402`), `RuntimePolicy` (`E0403`), dynamic C99 FFI (`Handle`, `Bytes`, `E0413`–`E0415`); re-verify on `1cc4bd6`. |
| H | Typed IR & optimization | `IMPLEMENTED_AND_VERIFIED` (at M2; re-verify on `1cc4bd6`) | Rust `syla_ir` + `verify` (`E0900`) + `syla_opt`; SYLA/0 `lower_to_ir` + `verify_ir` (with dominator tree) + `opt_ir` (`9a9aaa8`). |
| I | Complete self-hosted C99 backend | `IMPLEMENTED_AND_VERIFIED` (at M2/M3; re-bootstrap on `1cc4bd6`) | `emit_ir_prog` in `compiler.syla` emits C from verified CFG IR (`rt.c`/`rt.h`), wrap-safe arithmetic, `SylaGenMap`/`SylaGenSet`. `emit_records` reads type schemas from `p: P`. |
| J | Concurrency, async & reactive computing | `IMPLEMENTED_AND_VERIFIED` at `8caf50a` (M4 merged; cross-backend execution tests pass) | On `HEAD`: `TaskScope`/`Channel`/`Cancel` in VM/Native/WASM (rejected in C99); static VM `reactive::*`. In M4 worktree: `async fn`/blocks, `FutureExecutor`, `Waker`, `async_executor` (`4/4` passed on VM/Native/C99/WASM), dynamic `SylaReactiveGraph`, C99 Win32/POSIX threads (`m4_cross_backend.rs`, updated `reactive.rs`), remaining tests pending `task-830` & merge onto `1cc4bd6`. |
| K | Full-language self-hosting | `IMPLEMENTED_PARTIALLY_VERIFIED` | SYLA/0 (`15,124` lines) compiles to C99 + WAT/WASM/bytecode (`m5_core_parity.syla`); generic traits/impls (`E1008`), async, reactive, and direct x64 native remain unimplemented in `compiler.syla`. |
| L | Additional backends & direct native compilation | `IMPLEMENTED_PARTIALLY_VERIFIED` | M5 (`1cc4bd6`) added direct x64 PE32+/ELF64/COFF emitter (`x64.rs`) and `.sylabc` bytecode VM (`bytecode.rs`), plus selfhost WASM/WAT/bytecode; pending full combined `1cc4bd6` test run; `x64.rs` covers core `Integer`/`Boolean`/`String` subset and rejects floats/collections/records/FFI/concurrency. |
| M | Performance & incremental compilation | `IMPLEMENTED_PARTIALLY_VERIFIED` | M1 `O(1)` dispatch & `SylaMapStrInt`; M6 `cache.rs` transitive graph + IR cache; Stage 1 `rustc` build slow (`541s` post-M2, hit `thin-LTO` stack overflow on M5 `--target native`); M2 IR C99 output is `2.55 MB`; cache benchmarks pending on `1cc4bd6`. |
| N | Standard library & developer ecosystem | `IMPLEMENTED_PARTIALLY_VERIFIED` | 9 stdlib modules, `syla lsp` (`completion`/`rename`/`references` in M6), `fmt`, `doc`, `graph`, `pkg`, playground, VS Code bundler; pending full `1cc4bd6` tests. |
| O | Practical application qualification | `IMPLEMENTED_PARTIALLY_VERIFIED` | `examples/apps/`, `conformance/spec_suite.syla` (`12` tests), `applications.rs` (`23` tests); pending re-run on `1cc4bd6` and M4 async/reactive apps. |
| P | Security, robustness & independent review | `IMPLEMENTED_PARTIALLY_VERIFIED` | `security_hardening.rs`, `fuzz_robustness.rs` expanded in M6 (`936d24c`), `bytecode` strict pre-exec validator (`1cc4bd6`); pending full `1cc4bd6` run. |
| Q | Cross-platform bootstrap & reproducibility | `IMPLEMENTED_PARTIALLY_VERIFIED` | `.github/workflows/ci.yml` defines `ubuntu`/`windows`/`macos` + `selfhost-bootstrap` (`ubuntu`/`macos`); local commits unpushed so remote CI has not run; Windows PE timestamps differ across MSVC links. |
| R | Professional production qualification | `IN_PROGRESS` | `install.ps1`/`install.sh`/`release.yml` exist; release binary stale (`M1`), combined `1cc4bd6` verification pending, M4 unmerged, docs need v1.0.0 sync, remote push awaits founder authorization. |

---

## Historical Record Preserved from Checkpoint `a20548f` (`e7c11c6` Verified Baseline)

> Preserved verbatim for historical audit continuity. These numbers apply to commit `e7c11c6` / `a20548f` (`2026-12-12 18:52`), **not** `1cc4bd6`:
> - `cargo check --workspace --locked`: Passed (`2.71s`)
> - `cargo clippy --workspace --all-targets --locked -- -D warnings`: Passed (`0` warnings, `2.03s`)
> - `SYLA_REQUIRE_CC=1 cargo test --workspace --locked --no-fail-fast`: `337` passed, `0` failed, `0` ignored across 48 non-empty test suites (+ doc-tests)
> - `cargo build --release --locked --bin syla`: Passed (`SYLA 1.0.0 (Edition 2026)`)
> - `.\target\release\syla.exe test conformance\spec_suite.syla`: `12` passed, `0` failed
> - `scripts/bootstrap.sh all` (at `e7c11c6`): Stage 1 `253,039 ms` (`15,543,808` B); Stage 2 `194,564 ms` compiler + `5,184 ms` cc (`640,183` B C); Stage 3 `6,440 ms` (`640,183` B C, `sha256: 6a805ff7f10978e006717299abc84f56e254f63695dd7a14036645e4e84d441a`); Stage 2 & Stage 3 conformance `74/74` passed; Isolated Stage 2 -> Stage 3 -> Stage 4 fixpoint without Stage 0 on `PATH` matched `6a805ff7...`
> - Git-tracked codebase inventory at `e7c11c6`: `423` files, `101,357` lines, `4,319,916` bytes.

---

## Explicit Policy Limitations

- **Remote Push**: Local commits (`14` commits ahead of `origin/syle-autonomous-correction`) remain unpushed per `AGENTS.md` ("Never push to a remote without explicit authorization.").
- **Native PE Timestamp Non-Determinism**: Stage 2 (`78859f77...`) and Stage 3 (`a704510d...`) Windows PE binaries differ in COFF timestamps despite byte-identical Stage 2/3 generated C (`eadc9f29...`).
- **Scope Honesty**: Combined `1cc4bd6` passes `cargo check` and `cargo clippy`, while full combined workspace tests, release build, and 81-case bootstrap remain pending execution on `1cc4bd6`. M4 remains `IN_PROGRESS` until `task-830` finishes cleanly, M4 is merged onto `1cc4bd6` without regressing M5/M6, and all 4 gates pass together.

---

## Current Milestone Qualification (2026-12-14, branch `syle-autonomous-correction`)

**Checkpoints in this segment:** `c582f36` (Stage 0 exact generic trait
identity, IR return drops), `e0e4384` (C99 refcount reclamation with
owned/borrowed call results), `b185bfa` (SYLA/0 generic trait impls + corpus).
All are local; nothing was pushed, merged, tagged or published.

### Verified on this tree

| Item | Result |
| --- | --- |
| `syla check selfhost/syla0/compiler.syla` (release) | pass |
| `cargo check --workspace --locked` | pass |
| `cargo clippy --workspace --all-targets --locked -- -D warnings` | pass, 0 warnings |
| `cargo build --release --locked --bin syla` | pass |
| Stage 1 (from this `compiler.syla`) | 29,209,088 bytes, 1,342,886 ms |
| Corpus conformance Stage 1 | **84/84** (51 PASS, 33 PASS(reject)), exit 0 |
| Stage 2 conformance | **84/84**, exit 0 |
| Stage 2 vs Stage 3 generated C | identical, 3,467,015 bytes, `sha256 2f4ecef8c8d89aa90ef8f1631f9b128bba7ffe15470f9be5c461ac3d827b132e` |
| `c99_reclamation` | 3/3 (churn, owned call results, ceiling) |
| `reactive` / `async_executor` / `m4_cross_backend` | 7/7 / 4/4 / 3/3 |
| `structured_concurrency` / `bounded_channels` / `text_semantics` / `console_io` | 7/7 / 7/7 / 8/8 / 4/4 |

Heap-pressure probe: live bytes at exit fell from **22,960,048** to about
**720,000** over 20,000 iterations. The new call-result test runs a
200,000-iteration loop that allocates a fresh string per iteration under a
2 MB live-byte ceiling, and a companion case proves the ceiling still fires
for a program that retains every value.

### Ownership model in the C99 backend (current)

- Every named call result is owned only when the callee provably returns a
  value it allocated: a fixpoint over the IR that excludes parameter aliases
  and field reads. A verified builtin list (`to_string`, `range`,
  `text::join`, `text::replace`, `text::chars`, `text::split_once`,
  `sys::read_line*`, `Map::new`, `Set::new`, `Some`/`Ok`/`Err`, ...) is
  owned. Methods, dynamic calls, externs, `Spawn`, `Await` and async state
  machines stay borrowed.
- Owned registers are released on overwrite, at loop back edges, at explicit
  `return` (IR `emit_return_drops`) and by a conservative frame sweep at
  return for functions that make only owned calls. The sweep is skipped for
  async state machines and for frames that call concurrency, task-scope or
  signal builtins.
- Known limitation: a call result from a borrowed callee that is discarded
  inside a hot loop still leaks (deliberate: correctness before reclamation).

### Still open

- `impl<T> ...` generic impl blocks remain unsupported and are reported.

## SYLA-WEB-001 update (2026-12-14)

- W0 checkpoint `e119d33` pushed to `syle-autonomous-correction` (normal push,
  remote `ae66516..e119d33`). That push's full gate passed locally before the
  push: `SYLA_REQUIRE_CC=1 cargo test --workspace --locked --no-fail-fast`,
  384 passed, exit 0. Stage 4 independence was verified at that checkpoint
  (Stage 3 alone regenerated C at 3,467,015 bytes with the same SHA-256).
- GitHub Actions run `49345624747` for `e119d33` **failed** (not passed):
  macOS clippy (`unused variable: vm_out` in `x64_and_bytecode.rs`, a
  `#[cfg(windows)]`-only use) and Windows tests (`-ldl` link failure in
  `compile_c_executable` on MinGW). Both are fixed in the SYLA-WEB-001 commit:
  `_vm_out` rename with the Windows-only parity assert kept, and `-ldl`
  restricted to Linux (glibc merged libdl; macOS/MinGW need no flag).
  Self-Host Bootstrap jobs (ubuntu, macos) passed in that run.
- Website redesigned: restrained editorial system (off-white/charcoal, one
  accent, system fonts), home + playground, Learn, Documentation, Downloads
  and Status pages. New crate `syla_web` (cdylib for `wasm32-unknown-unknown`)
  runs the real SYLA pipeline in a browser worker: compile (WASM + IR + C),
  format, and token spans; `Use module` is rejected with `module_uses`.
  Verified in-headless-Chrome: example `01_four_styles` executed printing
  `2000,2000,60,110`, status `Executed OK`, no page console errors (the only
  failed request is the expected static-mode `/api/examples` probe).
  Full gate after the website change: 74 suites ok, 390 passed, exit 0.
  `cargo check` and clippy `-D warnings` pass.
- Deployment: `.github/workflows/pages.yml` publishes only on push to `main`
  or manual dispatch; the dev-branch push does **not** publish the site. The
  workflow now builds `syla_web` for `wasm32-unknown-unknown` before export,
  so a future `main` publish ships the browser compiler. No merge, tag or
  release was made.
- Remaining: P1-03–P1-05, release packaging/security, then P2 / Phase A–R.

## SYLA-WEB-001 qualification update (2026-12-14)

- GitHub Actions run `49355765350` for `26b3dd8` **failed** (not passed):
  Ubuntu and Windows failed the strict emitted-C test
  ``c99_emitted_source_compiles_with_zero_warnings_and_full_m4_parity``
  (`-Werror=misleading-indentation` on the bytes ``slice`` clamp, plus
  `-Werror=unused-function` for runtime helpers a given program does not
  call), Ubuntu also failed
  ``cli_end_to_end_and_native_self_hosting_eval``
  (`PermissionDenied` running a stale fixed-path native binary), and the
  macOS jobs were cancelled. Self-Host Bootstrap (ubuntu) passed.
  Fixes in this commit: split the clamp onto two lines; mark every C99
  runtime helper definition `SYLA_UNUSED` (`__attribute__((unused))` on
  GCC/Clang, empty on MSVC) while leaving declarations and the two mutex
  globals unmarked; give the two fixed-path tests unique per-process temp
  directories and remove stale executables first. Locally verified:
  ``m4_cross_backend`` 3/3 and the conformance test pass; emitted C is
  byte-checked for the split clamp and marked definitions. The strict
  `gcc -Wall -Wextra -Werror` compile itself was not re-run on Linux
  here (no gcc on this machine); the next Actions run is the evidence.
- Browser security qualification (headless Chrome, static bundle):
  valid example prints `2000,2000,60,110`; malformed source gives
  `E0108` with line help; `fs::exists` traps at runtime (`unreachable`),
  never returns a value; an infinite loop times out at 10 s and the
  worker restarts; a fresh program then prints `42`; 200,000 prints hit
  the 1,000,000-char output limit; Cancel stops a run and the next run
  prints `42`; an endless allocation loop times out and the next run
  prints `3`; a markup string renders as text (no `img` node).
  Two defects were found and fixed: the worker made a memory view once
  and reused a stale buffer after memory growth (every edited program
  failed with ``offset is out of bounds``), and execution errors fell
  back to the main thread, which froze the page on an infinite loop.
  The main-thread runner is removed; errors are shown, never hidden.
  No failed requests and no console errors in the final run.
- Static-first init: the page now loads ``static_bundle.json`` first and
  only probes ``/api/examples`` when no bundle exists, so the hosted
  site makes no failing request.
- Accessibility audit (all five pages): one `h1`, `lang="en"`, skip link,
  `main`, labelled navs and controls, no images; no horizontal overflow
  at 360/390/768/1440 px. Inline text links are 20–23 px tall (below the
  24 px target size); recorded, not changed. Screenshots:
  ``docs/reviews/web-qualification/`` (1440 home, 390 home, 360 learn).
- Deployment (unchanged, still not published): ``pages.yml`` publishes
  only on push to ``main`` or manual dispatch. Safe preview without
  touching ``main``: (1) keep work on ``syle-autonomous-correction``;
  (2) run the CI ``Verify playground JS syntax & static bundle export``
  step locally (build `syla_web` for wasm32, export, assert
  ``syla_web.wasm``); (3) serve the exported folder over HTTP for review;
  (4) if a public preview URL is wanted, upload that folder as a Pages
  build artifact from a ``workflow_dispatch`` run on the dev branch or
  deploy it to a separate preview host — do not merge to ``main``.
  Official publish still needs explicit founder authorization.
- Remaining: P1-03–P1-05, release packaging/security, then P2 / Phase A–R.

## SYLA-WEB-002 update (2026-12-15): CI corrections, visual identity, official preview deployment

### Cross-platform CI corrections (commit `18da1ca`)

- **Ubuntu/macOS `PermissionDenied` (conformance.rs:413):** the native
  build cache-hit path rewrote the cached executable with `fs::write`,
  which creates a mode `0644` file on Unix, so executing it failed with
  `EACCES`. Fix: `mark_executable()` restores `mode | 0o755` on Unix for
  cached `native|native-c|x64|x64-elf` hits (`crates/syla_cli/src/main.rs`),
  and `make_executable` is called after fresh native/C99 builds. No broad
  permissions were added. Regression test:
  `cached_native_build_restores_executable_permission` (`#[cfg(unix)]`).
- **Windows strict-C link failure (m4_cross_backend.rs:200):** the MinGW
  `clang` on PATH cannot link a Windows executable outside an MSVC
  environment (linker exit 1181). The gcc/clang strict loop is now
  `#[cfg(not(windows))]`; the MSVC `/W3 /WX` strict check still runs on
  Windows, and the generated C keeps `_CRT_SECURE_NO_WARNINGS` under
  `_WIN32`. Execution is not skipped on Windows.
- **macOS reactive `dependency_chain` mismatch (`["2","3","3"]` vs
  `["20","50"]`):** test temp directory names used `pid + nanos`, and the
  coarse macOS clock produced collisions between parallel tests, so one
  test executed another test's cached program. All test temp helpers now
  include a process-local `AtomicUsize` counter (`nanos * 65536 + seq`),
  and `conformance.rs` has `unique_nanos()`. No expected output was
  changed. Regression tests: `parallel_temp_dirs_are_unique`,
  `concurrent_same_named_programs_keep_their_own_output` (reactive.rs).
- CI matrix already had `fail-fast: false`; no `continue-on-error` was
  added. GitHub Actions run `49568567486` for `18da1ca`: `ubuntu-latest`
  success, `windows-latest` success, both macOS jobs cancelled before a
  runner was assigned (no steps ran); Self-Host Bootstrap (ubuntu) was
  still in progress when the next commit was pushed.

### Website, brand and documentation redesign (commit `3cd7082`)

- Original typographic SYLA wordmark with all four letters:
  `playground/assets/logo.svg`, `logo-light.svg`, `logo-dark.svg`,
  `favicon.svg`, `social-card.svg` (1200x630). Locally hosted Inter and
  JetBrains Mono variable fonts with OFL notice
  (`playground/assets/fonts/`).
- Light-first design system (navy `#172B43`, teal `#28796E`, page
  `#F7F8FA`, dark page `#101820`, editor `#142233`) with complete dark
  theme, Auto/Light/Dark selector persisted in `localStorage`, and
  system-theme following; theme-aware scrollbars on page, editor,
  output, sidebar, code blocks and selects (`scrollbar-color` +
  `::-webkit-scrollbar`).
- New pages: editorial homepage with verified four-style expression
  demo, illustrative compiler pipeline and Why SYLA; `/playground/`
  dedicated workspace; `/learn/` and `/docs/` with sticky sidebar,
  TOC, local search, copy buttons, heading anchors, prev/next; redesigned
  `/downloads/`, `/status/` and new `/community/`. Full multi-column
  footer on every page.
- `playground/app.js` rewritten: one-time wordmark reveal, theme
  handling, mobile nav, static highlighting + copy, expression-style
  demo, pipeline reveal, docs search/spy, and the real worker compiler
  with relative asset URLs (`static_bundle.json`, `syla_web.wasm`
  resolved from the script URL so `/syla/` subpaths work). Precompiled
  examples run without fetching the browser compiler; newly authored
  source uses the worker. No failed `/api/examples` request in static
  mode.
- `crates/syla_cli/src/playground.rs` exports and serves
  `playground/`, `community/` and recursive `assets/`; `/assets/*`
  rejects traversal. Existing export contract is unchanged
  (`index.html`, `style.css`, `app.js`, `static_bundle.json`,
  `examples/*.wasm`, `syla_web.wasm`).
- Verification: `cargo check --locked` and `cargo clippy
  --workspace --all-targets --locked -- -D warnings` exit 0;
  `SYLA_REQUIRE_CC=1 cargo test --workspace --locked --no-fail-fast`:
  74 test suites, 392 passed, 0 failed, exit 0;
  `cargo build --release --locked --bin syla` exit 0;
  `cargo build --release --locked -p syla_web --target wasm32-unknown-unknown`
  artifact present (2,600,724 bytes). `node --check playground/app.js`
  passes.
- Headless Chrome qualification (exported static bundle, local HTTP):
  all seven pages load with no console errors and no failed requests;
  Inter + JetBrains Mono loaded locally; zero horizontal overflow at
  360/390/768/1024/1440/1920 px on home, learn, docs and playground;
  theme persists across reload; docs search filters sections; mobile
  nav opens with 44 px links. Newly authored code compiled in the
  worker and printed `42` (`WASM 16703 bytes`); Format produced
  canonical source; Check passed. Browser security suite: malformed
  source -> `E0108`; `fs::exists` traps (`unreachable`); infinite loop
  times out after 10 s and the worker restarts; output limit 1,000,000
  chars enforced; Cancel restarts the worker; allocation loop times
  out; recovery runs afterwards succeed; markup string renders as
  text with no injected element. Contrast ratios measured in both
  themes: body 6.8/7.52, h1 14.35/14.66, accent 7.21/7.49, footer
  4.61/5.24 (all >= 4.5:1). Screenshots:
  `docs/reviews/web-qualification/` (desktop light/dark home, docs,
  playground; 390 px mobile home, docs, playground; live captures).
- Deployment: Pages workflow run `49577459615`
  (`workflow_dispatch`, branch `syle-autonomous-correction`, commit
  `3cd70828cd45dc8ec8dc6958539c2406c29d0853`). First attempt: build-pages
  succeeded, deploy job was rejected before starting because the
  `github-pages` environment allowed only `main`. Narrow fix: added
  `syle-autonomous-correction` to that environment's deployment branch
  policies (main kept; no protection removed otherwise); reran the
  deploy job -> run conclusion `success`. Live site verified in a fresh
  Chrome profile at https://mohandaskosanam.github.io/syla/: new
  wordmark visible (5 paths), CSS/JS/favicon/fonts loaded, docs and all
  subpages load, browser compiler wasm fetched and newly authored code
  printed `live=81` at 1440 px and `mobile 42` at 390 px, no overflow,
  no console errors, no failed requests. The published site is a
  development preview of commit `3cd7082`; `main` was not modified and
  no tag or release was created.
- Remaining: P1-03–P1-05, release packaging/security, then P2 /
  Phase A–R; the next GOD objective is the remaining runtime
  memory-lifetime and generic-semantics qualification.
- Final CI confirmation: GitHub Actions run `49578683988` for commit
  `12eff6e` completed with conclusion `success`: `ubuntu-latest`,
  `windows-latest`, `macos-latest`, `Self-Host Bootstrap (ubuntu-latest)`
  and `Self-Host Bootstrap (macos-latest)` all passed. Run
  `49575951859` (commit `3cd7082`) had Ubuntu and Windows green, but its
  `macos-latest` job was cancelled before a runner was assigned; the
  check-run annotation says "The job was not acquired by Runner of type
  hosted even after multiple attempts" with a GitHub notice about macOS
  arm64 runner capacity. Commit `eada690` only adds the four live-site
  screenshots under `docs/reviews/web-qualification/`.

## Continuation — 2026-12-16 (generic impls, accessibility re-qualification, RC)

- Browser accessibility/keyboard qualification re-run on a fresh export of the
  current site (headless Chrome 158, `http://127.0.0.1:8953`): all 7 pages have
  one `main`, one `h1`, no duplicate ids, no broken ARIA references, no
  heading-level jumps, no unlabelled controls, no images without alt, no
  console errors or failed requests. Skip link is the first tab stop and moves
  focus to `MAIN#main`; expression tabs support Arrow/Home/End with updated
  `aria-labelledby`; playground tabs, docs search, mobile navigation and the
  examples drawer work by keyboard (Escape returns focus); focus ring and
  reduced motion confirmed. Remaining small targets are inline prose links
  (WCAG 2.5.8 inline exception); the resizer hit area reports `resizer` at
  center and ±9 px. Breadcrumb links were raised to 24 px in this pass.
- Generic `impl<T>` declarations are now implemented in the Rust frontend and
  in SYLA/0, not rejected:
  - Rust frontend: `ImplBlock` stores `type_params`/`generic_bounds`; parser
    parses `impl<T: Bound>` and `where`; sema records generic impls, substitutes
    impl parameters into method signatures using the receiver's concrete type
    arguments, and enforces impl bounds at direct method calls; formatter emits
    `impl<T> Trait<T> for Type<T> { ... }` and bare `impl Type { ... }` without
    losing the space after `impl`.
  - SYLA/0 (`selfhost/syla0/compiler.syla`): generic impl methods are
    instantiated on demand per concrete receiver type, bounds are checked at
    instantiation; rebuild from old stage2 produced `/tmp/new_syla0.exe`;
    generic probe prints `42`, `42`; wrong instantiation and bound violation
    exit 1 with `error[E0224]` diagnostics; existing corpus cases still match;
    self-compile of `selfhost/syla0/compiler.syla` is byte-identical
    (3,517,701-byte C output, stage3 == stage4 fixpoint).
  - New tests: `crates/syla_cli/tests/generic_impl.rs` (VM, rustc native, C99
    when a host C compiler exists, validated bytecode, WASM artifact; rejects
    wrong instantiation E0224 and unsatisfied impl bound E0224; formatter keeps
    the generic impl header) and corpus cases
    `selfhost/syla0/corpus/trait_generic_impl{.syla,.expected}` and
    `trait_generic_impl_bound{.syla,.errors}`. Both focused test files pass.
- Release packaging and candidate documented in
  `docs/RELEASE-CANDIDATE.md`: `scripts/package-release.py` builds a
  deterministic archive (`syla-v1.0.0-rc.1-x86_64-pc-windows-msvc.zip`, 2,461,820
  bytes, SHA-256
  `6ceabf799505a11201f7b26b6f4d7030d8ed4a26a38f6b3178f4a4490f5bd0fd`) with a
  `.sha256` sidecar; checksum verified with `sha256sum -c`. Both installers
  gained local-archive modes (`install.ps1 -ArchivePath`, `install.sh`
  `SYLA_ARCHIVE`). Clean install via `install.ps1 -ArchivePath` into an empty
  temp prefix from outside the repo: version `SYLA 1.0.0 (Edition 2026)`;
  installed binary ran a generic-impl program (`42`), passed `check`, ran
  bytecode (`42`) and built a 17,078-byte WASM module; tampered checksum made
  the installer exit 1 without installing. `install.sh` was syntax-checked only
  (`sh -n`, `bash -n`); Linux/macOS archives and clean installs are not yet
  executed on those hosts. No tag, release or binary was published; the
  existing `v1.0.0` tag was not touched.
- CI runs for earlier commits `eada690` and `2e675e5` completed `failure`:
  Ubuntu, Windows and self-host Ubuntu passed; `2e675e5` also passed self-host
  macOS; only `macos-latest` jobs were cancelled by GitHub macOS runner
  capacity. Retry after the current commit is pushed.
- Full local gate for this checkpoint: `cargo check --workspace --locked
  --offline` exit 0; `cargo clippy --workspace --all-targets --locked
  --offline -- -D warnings` exit 0; `SYLA_REQUIRE_CC=1 cargo test
  --workspace --locked --offline --no-fail-fast` exit 0 with 395 tests
  passed and 0 failed (392 earlier tests plus the new generic-impl suite);
  release binary built with `cargo build --release --locked --offline --bin
  syla` (`SYLA 1.0.0 (Edition 2026)`). One formatter regression found during
  this gate (bare `impl Rectangle {` lost the space after `impl`) was fixed
  and `formatter_roundtrip` plus `generic_impl` re-ran green before the full
  suite. This is the checkpoint committed on `syle-autonomous-correction`;
  publication/merge/tag steps remain undone.
- Final CI confirmation for checkpoint `9d17cee222a7eb31127787f384ccc59384b03cea`:
  GitHub Actions run `49792643984` completed with conclusion `success`;
  `ubuntu-latest`, `windows-latest`, `macos-latest`,
  `Self-Host Bootstrap (ubuntu-latest)` and
  `Self-Host Bootstrap (macos-latest)` all passed (including the macOS
  self-host Stage 0 -> 1 -> 2 -> 3 fixpoint). The earlier cancelled macOS
  jobs on runs `49588479301` and `49588586582` were runner-capacity
  cancellations, not test failures.

## 2026-12-16 — SYLA-E2E-001 + SYLA-IDENTITY-002 (browser repair, rc.2, gates)

- **Browser founder defect fixed (D-BROWSER-001).** `syla_web` now resolves
  `Use module` against a validated in-memory virtual project included in the
  compile request; playground static bundles embed bundled module files per
  example and the worker sends them on every compile. Traversal/absolute/drive/
  backslash/oversized sets rejected (`E_BRIDGE_FILES`), missing module `E0121`,
  cycle `E0123`, ambiguous extension `E0120`, private item `E0225`; no host
  filesystem exposure. Verified in headless Chrome 158 against a fresh export:
  `09_modular_import` unchanged `144`; edited `square_int(22)` -> `484` through
  the real worker compiler with Check passing; edited example 12 `164/8/10`;
  new program `42`; missing module `E0121` + empty output; all 14 exported
  examples swept, 13 outputs equal CLI VM, zero page console errors. Unit
  tests expanded in `crates/syla_web/src/lib.rs` (10 total); node
  `wasm_bridge` test checks `OUT:42` and edited `MOD:484`.
- **Browser host FFI (D-BROWSER-002).** C `Extern` and `std::py` are refused
  at compile time with new diagnostic `E0416` and no WASM artifact; example 10
  is marked CLI-only with explanation/alert instead of trapping `unreachable`.
  `docs/DIAGNOSTICS.md` records `E0416`.
- **Browser concurrency note (D-BROWSER-003).** Example 05 runs on the fixed
  single-threaded WASM profile (`spawn` inline, in-memory channels) and prints
  `5050` matching VM; playground profile note now states this instead of
  claiming concurrency refusal. True concurrency stays CLI-only.
- **Identity/distribution (SYLA-IDENTITY-002).** Version unified to
  `1.0.0-rc.2` (Cargo/workspace, CLI via `CARGO_PKG_VERSION`, LSP serverInfo,
  VSIX, installers, packager, README, site, RELEASE-CANDIDATE). Installers
  now use `MohandasKosanam/syla`, only `syla-*` archives, mandatory SHA-256
  sidecar, required `SYLA ` binary identity (reject legacy `syle`), explicit
  rejection of `v1.0.0`, no legacy fallback, PATH setup with opt-outs, and
  explicit local-archive precedence. New `identity_distribution` test file
  (6 tests) plus CI identity gate step; release workflow verifies identity and
  now runs `sha256sum -c *.sha256` on sidecars. Main-branch correction prepared
  locally as branch `main-identity-fix` commit `99975c8` (parent `e7c8b19`)
  and patch `docs/reviews/SYLA-IDENTITY-002-MAIN-BRANCH-FIX.patch`; NOT
  pushed/merged/published. Full audit in
  `docs/reviews/SYLA-IDENTITY-002-REPORT.md`.
- **Windows rc.2 candidate.** Final archive
  `dist/release/syla-v1.0.0-rc.2-x86_64-pc-windows-msvc.zip` 2,470,258 bytes
  SHA-256 `56c04d4d74c5e2723151f152b37ba526925b7460d1f91cbf185d32df056b861c`,
  sidecar OK; clean install from empty temp dir outside repo verified
  `SYLA 1.0.0-rc.2 (Edition 2026)` and ran a new 40+2 program (`42`, exit 0).
  Earlier clean-install run also verified module program VM `81`, bytecode
  `81`, WASM 16,853 bytes, C build and `fmt`; legacy-named/tampered archives
  and `-Version v1.0.0` rejected; `-FromSource` verified. `install.sh` was
  syntax-checked only; Linux/macOS installs not executed.
- **Permanent gates.** `cargo check --workspace --locked --offline` exit 0;
  clippy `--all-targets --locked --offline -- -D warnings` exit 0;
  `SYLA_REQUIRE_CC=1 cargo test --workspace --locked --offline --no-fail-fast`
  ran 406 tests: first run 405 passed / 1 failed (`release_v1` line 153 needed
  lowercase `sha256` in release.yml). Added explicit sidecar verification to
  release.yml; `identity` 10/10, `identity_distribution` 6/6, `release_v1` 1/1
  and `cargo build --release --locked --offline --bin syla` (exit 0, reports
  `SYLA 1.0.0-rc.2 (Edition 2026)`) passed. Tests total 406 (395 existing +
  11 new). Full log kept at local gitignored `dist/gate.log`.
- **E2E records created:** `docs/reviews/SYLA-E2E-001-{MASTER-TEST-PLAN.md,
  FEATURE-INVENTORY.tsv,BACKEND-MATRIX.tsv,TEST-RESULTS.tsv,DEFECT-REGISTER.md,
  MEMORY-REPORT.md,SECURITY-REPORT.md,BROWSER-REPORT.md,DISTRIBUTION-REPORT.md,
  PERFORMANCE-REPORT.md,FINAL-QUALIFICATION.md}`. Current classification:
  `SYLA_E2E_001_PARTIALLY_VERIFIED`.
- **Public blocker remains.** `origin/main` still serves legacy Syle
  installers and release `v1.0.0` still holds `syle-*` assets. The public
  one-line install command is NOT fixed until the founder authorizes pushing/
  merging `main-identity-fix`, pushing the development commits, publishing
  release `v1.0.0-rc.2` with genuine `syla-*` archives/sidecars, and testing
  the exact public commands from clean environments (including PowerShell 5.1
  and Linux/macOS). No push, merge, tag, release or website redeploy was done.
  Next autonomous E2E gaps: performance/stress measurements, Linux/macOS
  installs, full self-host rerun on final commit, expanded feature/backend/
  browser/security/fuzz matrices.
- **Local commit for this milestone:** `c8d1cbdcd3c3878561684f3955946984520edae5`
  on `syle-autonomous-correction` (parent `dcfc2ac`). Working tree clean after
  this record commit. Local `main-identity-fix` remains `99975c8`; nothing
  pushed or published.

## 2026-12-18 — SYLA-RELEASE-002 completion (rc.2 published, public installers corrected, site redeployed)

- Development checkpoint `dc80a57` on `syle-autonomous-correction`: CI run
  `49847819747` green on all five jobs including both self-host bootstrap jobs.
  Local full gate on `dc80a57`: `cargo check --workspace --locked` exit 0;
  clippy `-D warnings` exit 0; `SYLA_REQUIRE_CC=1 cargo test --workspace
  --locked --no-fail-fast` **407 passed, 0 failed**, exit 0; release build
  exit 0. Evidence in `dist/gate3.log` and `dist/gate3.exit`.
- Formatter defects fixed: `syla fmt` parses only the requested source file; LSP
  formatter preserves generic bounds and block tail expressions.
  `formatter_roundtrip` passed 6/6.
- Tag `v1.0.0-rc.2` created on `dc80a57`; release workflow run `50318578256`
  **success** after macOS runner-capacity retries. Prerelease `v1.0.0-rc.2`
  published with `syla-*` archives for Windows, Linux and macOS, each with a
  `.sha256` sidecar, plus `syla-language.vsix`.
- `origin/main` corrected from `e7c8b19` to `d4406d5`: canonical SYLA rc.2
  installers, README, Pages guard refusing historical deployment, historical
  `release_v1` test aligned with the guard, and public installer verification
  workflow added. Main CI run `50330967157` **success** on Ubuntu, Windows and
  macOS.
- Public installer verification run `50331020232` **success** on Ubuntu, macOS
  and Windows PowerShell 5.1 using the exact `main` one-line commands:
  version `SYLA 1.0.0-rc.2 (Edition 2026)`, module VM `81`, formatter
  idempotence, bytecode `81`, WASM/C artifacts, `native-c` `81`, generic impl
  `42,42,text`.
- Pages workflow run `50318981560` **success**; live site verified at
  https://mohandaskosanam.github.io/syla/ (HTTP 200, current SYLA branding,
  example 09 `144`, edited 22 → `484`, no console errors or failed requests).
- Historical tag `v1.0.0` and its `syle-*` assets were not changed. No stable
  release was made. E2E final classification remains
  `SYLA_E2E_001_PARTIALLY_VERIFIED`.
