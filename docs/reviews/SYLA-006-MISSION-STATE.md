# SYLA-006 — Mission state

> **Identity note (SYLA-IDENTITY-001):** this record predates the SYLA identity migration. Commands, crate names, environment variables and project file names quoted below are the historical `syle` spellings that were actually executed at the time. Current equivalents use `syla` — see `docs/IDENTITY_MIGRATION.md`.

Status: IN PROGRESS (local checkpoints; nothing pushed).
Branch: `syle-autonomous-correction`
Repository root: `C:/Users/mohan/Downloads/syla` (primary worktree; the two
`.claude/worktrees/*` directories are auxiliary and are not used for mission
verification).

## Mission classification correction (2026-12-05)

The previous Phase A1 report classified WASM Bytes as completed while explicitly
acknowledging stub runtime functions. That classification was wrong.

- Previous claim: "Phase A1 done; Bytes runtime functions remain stubs."
- Corrected classification **at that time**: `IMPLEMENTED_PARTIALLY_VERIFIED`.
- Why: WASM compilation, stack validation and module instantiation prove
  infrastructure correctness only. The `bytes::*` builtins fell through to
  `__rt_call_builtin`'s `new_unit` fallback, there was no `TAG_BYTES`, no Bytes
  constructor, and `__rt_call_method` had no `hex`/`to_text`/`concat` branches.

## Phase A1 — WASM Bytes (now `IMPLEMENTED_AND_VERIFIED`)

Representation: `TAG_BYTES = 18` (matches `Value::Bytes` tag 18 in
`syla_stdlib`), stored in the standard 24-byte boxed cell: tag @0, byte length
@4, data pointer @8, capacity @16.

Implemented:

- `__rt_new_bytes(src, len)` — allocation + copy + boxed constructor.
- `__rt_utf8_valid(ptr, len)` — RFC 3629 validation: rejects overlong encodings,
  UTF-16 surrogates, truncated sequences, bare continuation bytes and values
  above U+10FFFF.
- `__rt_bytes_concat(a, b)` — single allocation, both operands copied.
- Builtins: `bytes::from_text`, `bytes::to_text`, `bytes::hex`,
  `bytes::from_hex` (trimmed, strict digits, odd-length rejection),
  `bytes::to_list`, `bytes::from_list` (0..=255 validation).
- Methods: `len`, `is_empty`, `get` (checked, `Option`), `slice` (bounds-checked
  `Result`), `concat`, `hex`, `to_text`.
- Byte-exact `==` via `__rt_memeq`, deep `Clone` copy, `<Bytes n>` display.
- `fs::read_bytes` / `fs::write_bytes` return an explicit
  `Err("binary file operations are not supported on the wasm32 backend")`; there
  is no wasm32 file host import, and no success value is fabricated.

Evidence levels actually obtained:

| Level | Evidence |
| --- | --- |
| 1. Source written | `crates/syla_codegen/src/wasm_rt.rs` (+ VM/native/C99 corrections) |
| 2. Compiler check | `cargo check --workspace --locked` exit 0 |
| 3. Artifact generated | `.wasm`, native `.exe`, C99 `.exe` |
| 4. Artifact validated | WebAssembly instantiation in Node; host `cl.exe` accepted the C99 |
| 5. Program executed | VM, native, WASM (Node), C99 (`native-c`) |
| 6. Semantics verified | 8 new acceptance tests with independently derived expectations |
| 7. Cross-backend | app 23 + comprehensive spec byte-identical on all four backends |
| 8. Regression | `SYLA_REQUIRE_CC=1 cargo test --workspace` = 263 passed, 0 failed, 0 ignored |

Applications:

- App 23 `bytes_checksum`: identical output on VM, native, WASM and C99.
- App 24 `binary_file_roundtrip`: identical output on VM, native and C99.
  WASM is not applicable (no file host import); the test asserts an explicit
  runtime failure and **no fabricated output**, instead of claiming parity.

## Defects found and fixed during this correction

1. WASM `__rt_utf8_valid` control flow was unbalanced (two missing `end`s); split
   into a dedicated, correctly typed helper.
2. WASM `bytes::*` builtins were stubs (`Unit` fallback); implemented for real.
3. VM `bytes::from_hex` aborted the process on invalid digits instead of
   returning `Err`; fixed and made digit-strict.
4. VM/native/C99 `Bytes.slice` aborted on invalid bounds although the method is
   typed `Result<Bytes, String>`; all three now return `Err`.
5. C99 `bytes::from_hex` did not trim and accepted sign-prefixed chunks; fixed.
6. C99 `bytes::to_text` accepted overlong/surrogate sequences; now RFC 3629.
7. C99 `Bytes` display printed `<value>`; now `<Bytes n>`.
8. C99 `Clone` of Bytes aliased the buffer; now deep copies.

## Recorded limitations (not hidden)

- `wasm32` has no file host import, so binary file I/O is unsupported by design
  and returns an explicit `Err`. App 24 is not applicable to WASM.
- Error message text differs between backends (the VM includes numeric details
  for invalid UTF-8 and slice bounds). `Ok`/`Err` classification is identical
  and covered by tests.
- ~~C99 `Text` is NUL-terminated, so `bytes::to_text` of bytes containing
  U+0000 truncates at the NUL.~~ **Resolved 2026-12-05:** C99 `Text` is now a
  length-aware `SylaText { size_t len; char *data; }`. `len` is authoritative
  and may include U+0000; `data` stays NUL-terminated at `len` so the C ABI can
  borrow it without copying. Construction, length, equality, ordering,
  concatenation, `bytes::from_text`/`to_text`, method dispatch
  (`len`/`contains`/`starts_with`/`ends_with`/`upper`/`lower`/`repeat`/`trim`),
  `text::len`/`text::contains`/`text::split_once` and `Yield` are length-aware.
  Verified by `crates/syla_cli/tests/text_semantics.rs` on VM, native, C99 and
  WASM.
- Passing a `Text` containing U+0000 to a C function remains an explicit error:
  a `const char*` ABI cannot carry an embedded NUL, so the FFI boundary rejects
  it with a diagnostic instead of truncating (explicit marshalling).

## Increment 2026-12-05: C99 length-aware Text

- Representation: `SylaText { size_t len; char *data; }`, `SylaVal.u.text`.
- All `strlen`/`strcmp`/`strstr` text paths replaced with length/explicit bounds
  (`syla_text_eq`, `syla_text_cmp`, `syla_text_find`, `syla_utf8_count_n`).
- `Yield` writes `len` bytes with `fwrite`, so embedded U+0000 is preserved.
- New suite `crates/syla_cli/tests/text_semantics.rs`: 4 tests, 18 independent
  observations, plus raw-byte `Yield` comparison across VM/native/C99/WASM.

## Increment 2026-12-05: borrowed pointer-length foreign spans

- Sema accepts `Bytes` as a foreign parameter (rejects it as a return with
  `E0414`, because a return would transfer ownership) and the supported-type
  diagnostic now names the span expansion.
- Native codegen performs logical-to-physical ABI expansion: one logical `Bytes`
  argument becomes `*const u8` + `usize`. The buffer stays in the caller's
  `Vec<u8>` for the whole call, so the span is read-only and lifetime-bounded by
  construction; the callee receives an explicit length.
- `borrow data: Bytes` in the foreign declaration makes the borrow explicit at
  the call site and lets the same buffer be passed repeatedly without a move.
- The VM FFI dispatcher refuses span parameters with an explicit diagnostic
  instead of passing the address as an integer word. C99 and WASM do not support
  foreign calls.
- New suite `crates/syla_cli/tests/ffi_span.rs`: builds a real C shared library
  with the host compiler, builds and executes a native program against it,
  checks independently computed results (`508`, `5`, `1`, `0`, `0`, `0`), asserts
  the VM refusal, and asserts `E0414` for a `Bytes` return.

## Performance baseline

`docs/reviews/SYLA-006-PERFORMANCE-BASELINE.md` records the first reproducible
numbers before optimization: startup, `check`, VM run, `syla bench` across VM /
native -O0 / native -O2 / WASM, and artifact sizes. It also lists the gaps that
block speedup claims (no phase instrumentation, build vs execution time mixed in
`syla bench`, no memory measurement, C99 absent from the harness).

## Next objectives

Phase-level compiler timing instrumentation (lex/parse/sema/ownership/IR/opt/
codegen), separating build from execution in `syla bench`, adding C99 to the
harness, then mutable caller-owned output buffers, opaque foreign-resource handles with
ownership and cleanup, reproducible benchmark baselines, compiler optimization
and IR verification, VM/native maturity, architectural modularization, advanced
execution capabilities, standard library and language usability improvements,
developer tooling, security qualification and self-hosting preparation.

## Increment 2026-12-05: professional performance instrumentation

- `crates/syla_cli/src/timing.rs` records `PhaseTimings` (lex, parse, modules,
  sema, safety, lower, optimize, overhead, total) for every compilation. Always
  measured, reported when `SYLA_TIMINGS` is set; `check`, `run` and `build` print
  one `[timings]` line on stderr. Same binary and code path in both modes.
- `CompilationUnit::timings` exposes the values to the harness and the LSP.
- `syla bench` rewritten to measure **build time and run time separately**, add
  an ISO C99 (`-O2`) column, report generated artifact sizes, print phase
  timings (`--timings`) and name every limitation instead of aborting the suite.
- C99 backend limitation or missing-host-tool is reported as `N/A` with the
  backend's own message; an output mismatch or crash still fails the run, so a
  wrong answer can never look like a fast one.
- Numbers and methodology recorded in `SYLA-006-PERFORMANCE-BASELINE.md` §6–§8.
  §4 gaps 1–3 are closed; memory usage remains unmeasured and is not claimed.

## Increment 2026-12-05: C99 text coverage and WASM honesty

Defects found by making the benchmark harness exercise C99 and by writing
cross-backend expectations for the text API:

1. C99 was missing `text::split`, `text::join`, `text::replace`, `text::chars`,
   `text::substring` and the `String.replace` method, so `examples/08` could not
   run on C99 at all (`Unsupported builtin in C99 backend: text::split`). All six
   are now implemented length-aware (embedded U+0000 preserved by `join`, and
   `split`/`replace` follow the same empty-separator semantics as the VM).
2. **WASM fabricated values for unimplemented operations.** `__rt_call_builtin`
   and `__rt_call_method` ended in a `new_unit()` fallback, so an operation with
   no wasm32 implementation returned `Unit` where the declared type was `String`
   or `List`: `"banana".replace("an", "AN")` yielded `nothing`,
   `text::chars("ab").len()` yielded `0`, `text::substring("abcd", 1, 3)` yielded
   `nothing`. Both fallbacks now trap. This is a policy violation that was found
   and removed, not a new feature.
3. **WASM `text::split` with an empty separator** returned the whole string as a
   single piece instead of `["", each scalar value, ""]`. Fixed with an explicit
   empty-separator branch that advances by UTF-8 scalar value.

Tests (`crates/syla_cli/tests/text_semantics.rs`, now 8 tests):

- `text_operations_dispatch_matches_expectations_on_vm_and_native` — 17
  independently derived observations.
- `..._on_c99_when_cc_present` — same observations through the host C compiler.
- `text_split_and_join_match_expectations_on_wasm` — the WASM-supported subset.
- `unimplemented_wasm_text_operations_trap_instead_of_fabricating_values` —
  fails if the `Unit` fallback is restored.
- Plus the earlier length-aware `Text` tests (unchanged, still passing).

Evidence: workspace `SYLA_REQUIRE_CC=1 cargo test --workspace --locked` =
**278 passed, 0 failed, 0 ignored, 60 binaries, exit 0**; C99 and WASM programs
executed; parity compared on all four backends; `syla bench benchmarks -n 5`
produces identical output strings on VM, native `-O0`, native `-O2`, C99 and WASM
for every benchmark those backends support.

Recorded WASM limitation (unchanged capability, now honest): `text::replace`,
`text::chars` and `text::substring` have no wasm32 implementation and trap.

## Measured optimization target (next increment)

`fib_recursive`: VM 154.5 ms in-process, native `-O2` 407.1 ms process (≈304 ms
after the 103 ms startup baseline). Every SYLA call in the native backend becomes
`syla_dispatch("<name>", Vec<SylaVal>)`: one `Vec` allocation plus a string
comparison per call. Direct static dispatch for named calls is the measured fix.

## Increment 2026-12-05: native call and frame cost (measured optimization)

The baseline in `SYLA-006-PERFORMANCE-BASELINE.md` §7.2 attributed the native
backend's slowness on call-heavy code to two per-call costs. Both are removed in
`crates/syla_codegen/src/native.rs`:

1. **Every call allocated two `Vec`s** — one at the call site for the argument
   list, one in the callee for its register file. Generated functions now take
   `args: &[SylaVal]` and the call site passes a borrowed temporary array, so a
   call allocates nothing.
2. **The register file was a heap `Vec`.** It is now a fixed-size array
   `[SylaVal; N] = [const { SylaVal::Unit }; N]` (`N` is `num_regs`, known at code
   generation time); the inline-const literal fills in one pass. Functions with
   more than 512 registers keep the `Vec` so a pathological frame cannot overflow
   the stack.
3. **Named calls skipped the dispatcher.** A call to a function of the same
   module is emitted as a direct Rust call instead of
   `syla_dispatch("<name>", …)` with a string match; `syla_dispatch` remains for
   closures, methods, spawn and non-module (builtin/extern) names.

### Measurement (same binary, same host, interleaved, warm-up 1, `-n 10`)

`benchmarks/fib_recursive.syla`, output parity `46368` on every backend:

| Run | VM | Native -O0 | Native -O2 | C99 -O2 |
| --- | ---: | ---: | ---: | ---: |
| Before (2 runs) | 149.1, 155.1 | 360.4, 346.0 | 169.3, 187.6 | 59.5, 64.1 |
| After (2 runs) | 152.3, 156.7 | 212.0, 203.0 | 121.0, 122.9 | 58.5, 61.6 |

- Native `-O0`: 353.2 ms → 207.5 ms (**1.70×**, −41%).
- Native `-O2`: 178.5 ms → 122.0 ms (**1.46×**, −32%).
- VM and C99 are unchanged within noise, which is the control: the change is in
  the native backend only.

This is the first speedup claim in SYLA-006 and it is backed by comparable
measurements: the before and after runs interleave the same compiler binary path,
the same benchmark, the same iteration count and warm-up. Semantic equality is
enforced by the harness (a differing output fails the run) and by the full test
suite.

## Increment 2026-12-05: benchmark warm-up (harness defect)

The first execution of a freshly written executable costs 3–4× its steady-state
time on this host (OS/AV first touch). With no warm-up, `-n 5` numbers were
dominated by that effect: `json_pipeline`, `prime_sieve` and `selfhost_lex_parse`
reported 300–430 ms per run although they execute in ~20 ms. `syla bench` now
performs one untimed warm-up run per process-based backend (`--warmup N`), states
this in the report header, and instructs that comparisons are only valid at equal
`-n` and `--warmup`. §7 of the performance baseline was recorded before this fix
and is superseded by the warm-up table in §9.

## Increment 2026-12-06: structural IR verification (SYLA_IDENTITY resumed)

Resumed after SYLA-IDENTITY-001; all identifiers, commands and records in this
increment use the canonical `syla` / `SYLA_` identity.

The IR is produced once and read by four independent backends, which made a
malformed module a silent cross-backend divergence risk: a register outside the
frame, a jump to a missing block or a duplicated block id could trap in generated
code, index out of bounds in the VM, or be tolerated by the optimizer instead of
being reported. `crates/syla_ir/src/verify.rs` now verifies structure after
optimization and before any backend:

- module has functions and a valid `main` index;
- unique function names and unique block ids per function;
- every `Jump` / `Branch` target is a block of the same function;
- `Branch` with identical targets is rejected as a degenerate terminator;
- every register operand (destination, source, arguments, captured values, branch
  condition, return value) is inside the declared frame;
- the frame can hold `params + num_captures`;
- symbolic names used by calls, methods, records, variants, fields, closures,
  spawns and externs are not empty.

A violation is reported as `E0900` "Internal compiler error" at the program's file
with a note stating it is a compiler defect, and the compilation unit is returned
with `ir: None`, so no backend or emitted artifact can be produced from a module
that failed verification. Cost is linear in instruction count and measured as
negligible in the existing phase timings.

Evidence: 9 new unit tests in `syla_ir` (well-formed acceptance plus eight
corruption classes); `SYLA_REQUIRE_CC=1 cargo test --workspace --locked
--no-fail-fast` exit 0 with **297 passed, 0 failed, 61 binaries** — the verifier now
runs on every program compiled by the repository's suites (examples, applications,
self-hosting units, conformance fixtures, WASM/C99/native backends) and found no
violation, which is the evidence that lowering and optimization produce
well-formed modules for the whole existing corpus. `docs/DIAGNOSTICS.md` extended
with `E0900`; `cargo clippy --workspace --all-targets --locked -- -D warnings`
exit 0.

Next objective: mutable caller-owned output buffers for foreign calls, then
opaque foreign-resource handles with ownership and cleanup.

## Repository identity synchronized (2026-12-06, SYLA-IDENTITY-002)

The GitHub repository was renamed from `MohandasKosanam/syle-a` to
`MohandasKosanam/syla` with explicit founder authorization, and this development
branch is now published to it. Local `origin`, `Cargo.toml` repository/homepage,
README install and playground links, installer `SYLA_REPO` defaults and the VS Code
manifest use the canonical URL. Archived logs keep the commands they were captured
with, and the historical mission records keep the repository spelling they were
written under.

This changes where the code lives, not what it does: the gates for this checkpoint
were re-run with the canonical `syla` compiler and `SYLA_REQUIRE_CC=1`, and the
SYLA-006 objective queue is unchanged. The development branch is now published
without force (tip `ce630221c2b2107ae394ee62ad0396d86b93939f`) and remote CI
is green on ubuntu, macos and windows (run `47600232157`). Next objective remains
mutable caller-owned output buffers for foreign calls, then opaque
foreign-resource handles.

## Increment 2026-12-08: mutable foreign buffers and opaque foreign handles

- Mutable caller-owned foreign output buffers: `mutably borrow buf: Bytes` syntax,
  `BorrowMut` ownership, native codegen expansion to `*mut u8` + capacity,
  returned-length validation, caller buffer truncation, VM refusal. Qualification
  tests cover zero-capacity, negative and overflowing lengths, repeated calls,
  capability denial, caller-visible writes and VM refusal.
- Opaque foreign-resource handles: `Type::Handle` (non-Copy), sema resolution
  and unification, IR ffi_ty mapping to Integer, native + VM execution, ownership
  prevents use-after-release and double-release at compile time. Tests cover
  create/release with observable counters, use-after-release and double-release
  rejection, and VM parity.

Verification: `SYLA_REQUIRE_CC=1 cargo check --workspace --locked` exit 0;
`cargo clippy --workspace --all-targets --locked -- -D warnings` exit 0;
`SYLA_REQUIRE_CC=1 cargo test --workspace --locked --no-fail-fast` = 308 passed,
0 failed; `cargo build --release --locked --bin syla` exit 0.

Checkpoint: 5cb67ed.

## Increment 2026-12-08: architecture reconciliation and consolidation

Reconciliation of every SYLA-006 objective against the actual repository, not
against prior summaries:

| Objective | Actual implementation | Evidence | Classification |
| --- | --- | --- | --- |
| Phase instrumentation | `crates/syla_cli/src/timing.rs`; `SYLA_TIMINGS` | `PhaseTimings` per compile; `check`/`run`/`build` emit one line | IMPLEMENTED_AND_VERIFIED |
| Reproducible benchmarks | `crates/syla_cli/src/bench.rs` | separate build/run timing, C99 column, warm-up, `--timings` | IMPLEMENTED_AND_VERIFIED |
| Structural IR verification | `crates/syla_ir/src/verify.rs` | 9 unit tests; runs before every backend | IMPLEMENTED_AND_VERIFIED |
| Native call/frame optimization | direct static calls, borrowed args, fixed frame | measured 1.70x `-O0`, 1.46x `-O2` on `fib_recursive` | IMPLEMENTED_AND_VERIFIED |
| Concurrency / async | `Task`, `Channel`, `TaskScope`, `CancellationToken`, `spawn`, `await` | `structured_concurrency` and `execution_model` suites | IMPLEMENTED_AND_VERIFIED (default model) |
| Foreign spans | `borrow data: Bytes` -> `(const uint8_t*, size_t)` | `ffi_span` suite | IMPLEMENTED_AND_VERIFIED |
| Mutable output buffers | `mutably borrow buf: Bytes` | `ffi_mut_buffer` suite, 7 tests | IMPLEMENTED_AND_VERIFIED |
| Opaque handles | `Type::Handle`, non-Copy, native+VM | `ffi_handle` suite, 10 tests | IMPLEMENTED_AND_VERIFIED |
| Incremental compilation | `crates/syla_cli/src/cache.rs` (this increment) | `incremental_cache` suite, 7 tests; measured 7.84 s cold -> 0.21 s warm | IMPLEMENTED_AND_VERIFIED (local projects) |
| Reactive computing | VM signals (`Type::Signal`, `reactive::*`) | `reactive` suite, 6 VM tests; native explicit failure | IMPLEMENTED_PARTIALLY_VERIFIED (VM Integer slice) |
| Comprehensive security | `security_hardening`, `adversarial_compiler`, `fuzz_robustness` | adversarial inputs, capability gates, path confinement | IMPLEMENTED_PARTIALLY_VERIFIED |
| Self-hosting | `selfhost/*.syla`, `selfhost_bootstrap` tests | stage-1/stage-2 fixpoint parity vs Rust compiler | IMPLEMENTED_PARTIALLY_VERIFIED |

### Handle safety consolidation (this increment)

- The integer ABI word of a handle cannot become a language value: `Integer` to
  `Handle` casts are rejected by `is_valid_cast`, and only a foreign declaration
  returning `Handle` produces the type.
- Handles are non-Copy; passing one to a foreign function consumes it. This is
  the defined consumed-handle contract; borrowed (`borrow`) handle parameters are
  not supported and are rejected by the scalar-ABI validator rather than
  approximated.
- `Clone` of a handle or of any type containing one is rejected (E0232), so
  containers cannot duplicate resource identity.
- Moving a handle (or a type containing one) into `spawn` is rejected (E0307):
  foreign libraries have not declared their resources thread-safe.
- Null (0) is an ordinary handle value whose validity is foreign-code policy;
  the language does not fabricate liveness for it.
- Release on error paths remains the foreign library's contract: SYLA enforces
  exactly-once consumption but does not invent automatic release, because only
  the library knows how to destroy its resource.

### Incremental compilation (this increment)

- `BuildCache` fingerprints compiler version, target, optimization level,
  execution profile, manifest/lockfile bytes and every `.syla` file under the
  project root. Hashing the whole project tree is a conservative dependency set:
  it can over-invalidate but cannot reuse an artifact after a transitive module
  change.
- Entries carry a schema version and explicit length; missing, corrupt or
  truncated entries are misses. Writes are temp-file + rename. The cache is
  bounded to 64 entries.
- Disabled for external package dependencies (sources outside the root), when
  `SYLA_TIMINGS` is set, or when `SYLA_NO_INCREMENTAL=1` is set.
- Only clean compilations are stored, so a hit cannot suppress a warning.
- New `syla cache info|clear [project-dir]` CLI command.
- Measured on this host, debug compiler, `examples/08_self_hosting_mini_eval.syla`:
  cold 7843 ms, warm 214 ms (36.7x). Cold time is dominated by native backend
  `rustc` invocation; the warm path is fingerprint + artifact copy.

### Reactive computing — BLOCKED (concrete)

A coherent reactive model needs (a) observable cells with dependency
registration, (b) derived nodes invoked when a dependency changes, and (c)
deterministic propagation with cycle detection. In SYLA, closures are values but
the only entity that can invoke a closure is the VM/native dispatcher; the
stdlib builtin layer (`call_builtin`) has no evaluator handle, so
`reactive::derive(node, closure)` cannot call back into user code without a new
scheduler/evaluator interface threaded through the VM and both native runtimes.
Implementing it as a manual "recompute when you call `refresh`" helper would
violate the mission's explicit rule against presenting manual recomputation as
reactive execution, so it is not shipped as a placeholder. This is a genuine
architecture-level blocker, recorded rather than faked.

### Verification (2026-12-08 consolidation)

- `cargo check --workspace --locked` exit 0.
- `cargo clippy --workspace --all-targets --locked -- -D warnings` exit 0.
- `SYLA_REQUIRE_CC=1 cargo test --workspace --locked --no-fail-fast`:
  **321 passed, 0 failed** (the first full run reported 320 passed + the
  `release_v1` documentation-taxonomy test failing because `E0232`/`E0307` were
  not yet listed; both codes were added to `docs/DIAGNOSTICS.md` and that test
  was re-run green).
- `cargo build --release --locked --bin syla` exit 0.
- New suites: `ffi_handle` (10 tests), `incremental_cache` (7 tests).

## Increment 2026-12-08: blocker resolution and final consolidation

### Reactive computing — no longer blocked

The earlier blocker was that `call_builtin` has no evaluator handle. That is a
limitation of the *builtin layer*, not of the VM: `Vm::dispatch_call` is the
evaluator and can invoke closures. The reactive slice therefore lives in the VM
dispatch path, before the builtin fallback, and needs no new IR operation.

Implemented (`crates/syla_vm/src/lib.rs`, `Type::Signal`, `Value::Signal`):

- `Type::Signal<T>` with display/unification/non-Copy classification.
- `reactive::cell(Integer) -> Signal<Integer>`
- `reactive::derive(Signal<Integer>, (Integer)->Integer) -> Signal<Integer>`
- `reactive::get(Signal<Integer>) -> Integer` (evaluates dirty nodes)
- `reactive::set(Signal<Integer>, Integer)` (invalidates transitive dependents)
- Runtime graph with recorded dependencies, dependent lists, dirty flags,
  evaluating flags, cycle guard and depth bound.
- Deterministic BFS invalidation and DFS evaluation over insertion order.
- `E0308`: a `Signal` cannot be captured by `spawn`.

Evidence: `crates/syla_cli/tests/reactive.rs`, 6 tests executed on the VM:
automatic update without refresh (20 -> 14), two-level chain (20 -> 50), two
derivations from one source (103/9 -> 105/25), repeated set consistency, spawn
rejection, and explicit native-backend failure with no fabricated value.
Documented in `docs/EXECUTION_MODEL.md` §10, including the fixed-dependency and
single-backend limitations.

Classification: `IMPLEMENTED_PARTIALLY_VERIFIED` — VM Integer slice verified,
other backends and dynamic dependencies explicitly unsupported.

### Incremental cache trust boundary and integrity

- Schema is now `syla-build-cache-v2`.
- Every entry stores an explicit length **and a SHA-256 digest**; load verifies
  both. Same-length corruption is now a miss (test
  `same_length_artifact_corruption_is_detected`).
- Fingerprint now covers the running compiler binary's size and mtime, OS and
  architecture, the `rustc -V` / C compiler `--version` output for the selected
  backend, and `RUSTC`/`CC`/`CFLAGS`/`SYLA_OPT` environment values, in addition
  to target, opt level, execution profile, manifests and project sources.
- Project root is canonicalized; a filesystem root is refused; `store` refuses
  to write outside the canonical project root.
- Stale `.tmp` files from interrupted writers are pruned; cache files are
  bounded to 64 entries.
- Trust boundary documented in `crates/syla_cli/src/cache.rs`: project-local,
  not a defence against a local attacker who can rewrite metadata too; `build`
  only writes cached bytes and never executes them.
- Measured again with the stronger fingerprint (debug compiler, same benchmark):
  cold 10286 ms, warm 317–355 ms (≈29–32x).
- Fine-grained reuse assessment: `syla check` (parse + sema + safety + lowering
  + optimization) is ~126 ms on the same program, while the warm artifact path
  is ~317 ms and already skips the backend. A module-level IR cache would add
  invalidation complexity without a measured win over whole-artifact reuse, so it
  is not introduced.

### Foreign-resource remaining gaps

- Distinct resource identities: the type system has one opaque `Handle`; nominal
  per-resource handle types are not implemented. Distinctness is currently the
  foreign library's own tag policy, stated as a limitation rather than claimed.
- Borrowed handles: intentionally unsupported. Any `Handle` parameter consumes
  the value; `borrow h: Handle` is rejected by the scalar-ABI validator instead of
  aliasing a handle.
- Automatic cleanup: not provided. Only the foreign library knows how to destroy
  its resource; SYLA enforces exactly-once consumption but does not invent a
  destructor or a cleanup schedule.
- Library lifetime: native and VM loaders keep the library handle for the process
  lifetime and never `dlclose`/`FreeLibrary` it, so a live `Handle` cannot outlive
  its code. This is documented rather than enforced by a lifetime type.

### WASM runtime architecture assessment

`wasm_rt.rs` is large because it emits one WebAssembly function per runtime
helper (`build_alloc`, `build_memcpy`, `build_new_*`, `build_call_builtin`, …)
over a shared `RtIndices` and `FnBuilder`. It is already internally cohesive:
helpers are individually named, individually testable through emitted modules,
and share one index/type pool. Splitting it into multiple files would not remove
duplication or decouple interfaces; it would only redistribute code and risk
index drift. No split is performed. The measurable coupling that exists is the
shared `RtIndices` table, which is deliberate and verified by the WASM suites.

### Final verification (2026-12-08)

- `cargo check --workspace --locked`: exit 0.
- `cargo clippy --workspace --all-targets --locked -- -D warnings`: exit 0.
- `SYLA_REQUIRE_CC=1 cargo test --workspace --locked --no-fail-fast`:
  **330 passed, 0 failed**.
- `cargo build --release --locked --bin syla`: exit 0.
- New defect fixed during full-suite qualification: cache key collision across
  different entry files in one project root (the entry identity is now always
  hashed; regression test `different_entries_in_one_root_do_not_collide`).
- See `docs/reviews/SYLA-006-ENGINEERING-REPORT.md` for the full acceptance
  matrix and classifications.
