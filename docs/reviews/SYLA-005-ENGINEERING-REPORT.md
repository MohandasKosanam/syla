# SYLA-005 — Engineering report

> **Identity note (SYLA-IDENTITY-001):** this record predates the SYLA identity migration. Commands, crate names, environment variables and project file names quoted below are the historical `syle` spellings that were actually executed at the time. Current equivalents use `syla` — see `docs/IDENTITY_MIGRATION.md`.

Date: 2026-12-04
Branch: `syle-autonomous-correction`
Baseline checkpoint: `d8ee344` (SYLA-004B verified state)
Overall status: **`SYLA_INTEROPERABILITY_MATURITY_PARTIALLY_VERIFIED`**

The overall classification is deliberate: the primary objective (generic channel
payload enforcement) and the C-ABI validation/interoperability work are
implemented and executed, while byte buffers, opaque handles, struct layout,
arbitrary Rust/C++ ABI interop and browser/WASI targets remain unimplemented and
are recorded as deferred. Declaring full maturity would overstate the surface.

## 1. What was actually built

### Slice 1 — Channel element-type integrity (Phase A)

**Defect.** `channel()`, `Channel::new()` and `Channel::bounded(n)` returned
`Channel<Any>`. Because `Any` is a unifier wildcard, an inferred channel accepted
a payload of any type and `recv()` returned `Any`; only explicitly annotated
channels were checked.

**Fix.** The three constructors are registered through the existing generic
builtin path with `T` as a type parameter, giving each call site a fresh element
type variable (`syle_sema::register_builtins`). The first
`send`/`try_send`/`send_result`, an explicit annotation, a parameter type or a
return type fixes it. `syle_types::CHANNEL_METHODS` is now the single
authoritative description of the channel API; both `syle_sema` (typing) and
`syle_lsp` (hover/completion) read it.

Measured behaviour (`probe2` before → after):

```
let ch = channel().
ch.send(1).
ch.send("hello")     // before: accepted; after: E0202 expected `Integer`, found `String`
```

**Diagnostics.** `expect_type` now reports the compared types at their declared
level, so a `Channel<Integer>` returned where `Channel<String>` is declared says
`expected Channel<String>, found Channel<Integer>` instead of the bare inner
pair. Scalar mismatches keep their previous wording.

### Slice 2 — Foreign-call contract validation (Phases D, K, N)

Unsupported foreign signatures were lowered to `Integer` in IR, producing a call
with a mismatched machine-level signature. Declarations are now validated in
semantics (`Analyzer::validate_foreign_decl`), so every backend agrees:

| Code | Rule |
| --- | --- |
| `E0413` | ABI other than `C` rejected |
| `E0414` | Parameter/return type without a C representation rejected |
| `E0415` | Empty, bare-name or `..`-containing library path rejected |

`syle_codegen::c99::compile_c_shared_library` was added so a C fixture or local
foreign-library package can be built with the same compiler discovery and MSVC
environment as the C99 backend (no new dependency, no build script execution).

### Slice 3 — WebAssembly host export correctness (Phase H)

**Defect found by execution.** Exported wrappers passed raw host integers into a
runtime whose values are boxed 24-byte cells, and returned the raw tagged cell
pointer. `triangular(10)` returned `912`, `clamp_percent(140)` returned `140`,
`weighted(3,4)` returned `1200`.

**Fix.** `IrModule::exports` now records the explicit scalar ABI of each
top-level function that qualifies (`Integer`/`Float`/`Boolean` parameters;
scalar or `Unit` return). The WASM backend emits a wrapper that boxes each host
argument (`__rt_new_int`/`new_float`/`new_bool`), calls the internal function and
unboxes the result cell (`i32.wrap_i64` → `i64.load offset=8`, plus
`f64.reinterpret_i64` or a boolean normalisation). Functions with non-scalar
parameters or results are **not** exported, so no host is offered an export whose
representation it cannot interpret.

After the fix, the same Node.js adapter returns `55`, `100`, `130`, `690` — the
independently derived values.

### Slice 4 — Integration applications and package evidence (Phases J, P)

- `examples/apps/21_typed_channel_mesh.syla` — typed channels (`Integer`,
  `String`, `Channel<List<Integer>>`) inside one `TaskScope`; output
  `77|v=4 square=16|v=5 square=25|v=6 square=36`, `17`, `0`.
- `examples/apps/22_wasm_export_metrics.syla` — module exported to JavaScript.
- Live C numerical library application (`interop_applications`) compiled from C
  source with the host compiler and called through the validated C ABI on the VM
  and as a native binary.
- Multi-package application with a transitive local dependency, deterministic
  lockfile and offline execution; missing dependency, cycle, version conflict and
  lockfile-integrity mismatch diagnostics.

### Slice 5 — Records, documentation and CI readiness

`docs/INTEROPERABILITY.md` (one architecture, explicit unsupported list),
`docs/LANGUAGE_SPEC.md` (§ channel element types, § WASM host exports),
`docs/DIAGNOSTICS.md` (`E0413`–`E0415`), `docs/BACKENDS.md`, `docs/COMPATIBILITY.md`,
`README.md`, and this mission's five record files.

`.github/workflows/ci.yml` now also triggers on pushes to
`syle-autonomous-correction` and on `workflow_dispatch`. This only prepares
verification for a future authorized push; nothing was pushed.

## 2. Verification performed (exact commands and results)

| Command | Exit | Result |
| --- | ---: | --- |
| `SYLE_REQUIRE_CC=1 cargo check --workspace --locked` | 0 | clean |
| `SYLE_REQUIRE_CC=1 cargo clippy --workspace --all-targets --locked -- -D warnings` | 0 | zero warnings |
| `SYLE_REQUIRE_CC=1 cargo test --workspace --locked --no-fail-fast` | 0 | **255 passed / 0 failed / 0 ignored** (53 test binaries) |
| `SYLE_REQUIRE_CC=1 cargo build --release --locked --bin syle` | 0 | release binary built |

Logs: `docs/reviews/logs/syla005-{check,clippy,workspace-test,release-build}.log`.

Focused evidence added by this mission:

| Test binary | Tests | What it proves |
| --- | ---: | --- |
| `channel_typing` | 9 | inference, annotations, recv/result typing, nesting, generic signatures, metadata consistency, VM+native parity |
| `ffi_contract` | 4 | `E0413`/`E0414`/`E0415`, accepted scalar signature, missing-library diagnostic |
| `interop_applications` | 2 | real C DLL built by MSVC and called on VM+native; Node.js invokes six WASM exports with independently derived values |
| `package_resolution` | 5 | deterministic lockfile, offline transitive run, missing dep, cycle, version conflict, integrity mismatch |
| `applications` | 23 | full application suite including app 21 on VM and native |

Baseline was 234 tests; 255 − 234 = 21 new tests plus one existing suite extended.
Both interoperability applications printed real results, not `SKIPPED`: the host
C compiler (MSVC `cl`) and Node.js `v25.2.1` were present.

## 3. Not verified / limitations (honest list)

- **Remote CI.** No push was performed (mission rule). The workflow change is
  local only, so remote CI has not run for this checkpoint and no CI result is
  claimed.
- **Byte buffers, opaque handles, struct layout, allocation-ownership transfer.**
  Deferred. No `Bytes` type and no foreign lifetime tracking exist; adding either
  touches VM, native, C99, WASM, safety and the data model. Declaring release
  semantics without ownership tracking would be an unsound claim.
- **Arbitrary Rust or C++ ABI interoperability.** Experimental: only the C ABI
  path (including `extern "C"` Rust adapters) is verified. C++ exceptions must be
  contained inside an adapter; cross-boundary propagation is not attempted.
- **Browser/WASI.** Unverified. Only the Wasm 1.0 module plus explicit `env`
  imports under Node.js is exercised. The playground page is not part of this
  mission's verification.
- **Python.** The bridge is executed when a CPython interpreter is available; the
  existing test skips with a printed line otherwise. No Python object handles
  cross the boundary.
- **Cancellation.** Cooperative observation points only; arbitrary CPU loops and
  blocked host I/O are still not interruptible (unchanged from SYLA-004B).
- **Foreign code safety.** Capabilities authorize calls, not behaviour. No
  sandbox exists for a hostile shared library; `docs/SECURITY.md` states this.
- **`wasm_rt.rs` decomposition.** Measured (10,620 lines) and deferred: splitting
  it needs per-module regression coverage that does not exist yet.

## 4. Compatibility consequences

1. **Channel inference is stricter (intended).** A program that sent mixed
   payloads into an unannotated channel now fails to compile. Fix: annotate the
   channel or the receiving parameter; no runtime migration is needed because the
   runtime representation did not change.
2. **WASM exports changed shape.** Previously every top-level function was
   exported with an all-`i64` signature carrying internal tagged values (and the
   results were unusable by a host). Now only scalar-ABI functions are exported,
   with typed signatures and correct values. A host that depended on the raw
   tagged words was depending on a defect; functions with non-scalar signatures
   are no longer exported at all.
3. **Foreign declarations are validated.** `List`/`Record`-typed parameters that
   previously compiled (and mis-called) are rejected. Bare library names such as
   `"demo.dll"` are rejected with `E0415`; write an absolute or `./`-relative
   path. Absolute paths and existing fixtures are unaffected.
4. **`E0202` messages for container mismatches** now name the container. Machine
   fields (`code`, `span`) are unchanged.

## 5. Dependencies

No dependency was added, removed or upgraded. `Cargo.lock` is unmodified. The C
fixture uses the host compiler already required by the C99 backend; the
JavaScript adapter uses the host Node.js already required by existing WASM tests.

## 6. Codebase statistics

Rule: code lines = physical lines minus blank lines and comment-only lines
(`//`, `/* … */`, `*`, and `#` for `.syla`/TOML/shell), measured over the tracked
tree (`git ls-files` at `9e8ab19`). Markdown, verification logs and generated
artifacts are excluded from programming-language totals.

| Category | Baseline `d8ee344` | Now (`9e8ab19`) | Δ |
| --- | ---: | ---: | ---: |
| Rust production (`crates/*/src`, 32 files) | 49,452 | 49,813 | +361 |
| Rust integration tests (`crates/*/tests`, 28 files) | 8,950 | 10,022 | +1,072 |
| Rust total (60 files, 64,552 physical) | 58,402 | 59,835 | +1,433 |
| `.syla` sources (55 → 57 files, 5,266 physical) | 4,365 | 4,424 | +59 |
| JavaScript/TypeScript/HTML/CSS (5 files) | 931 | 931 | 0 |
| TOML configuration (16 files) | 196 | 196 | 0 |
| Shell/installer scripts (2 files) | 102 | 102 | 0 |
| **Languages + configuration total** | **63,996** | **65,488** | **+1,492** |
| Markdown (41 files, documentation) | 4,099 physical | 4,908 physical | records added |

Tracked files: 205 → 221.

**Reconciliation with SYLA-004B's numbers.** The earlier report stated 58,043 Rust
code lines + 4,179 `.syla` = 62,222, and 66,760 for a broader scope. Re-measuring
the committed baseline with the rule above gives 58,402 Rust and 4,365 `.syla`
(62,767 combined, +545 / 0.87% over 62,222). The difference is the earlier rule
also excluded Rust lines beginning with `#` — attributes such as `#[test]` and
`#[derive]` — which this report counts as code. The 66,760 figure additionally
included tooling, scripts and configuration without a stated rule and is not
reproducible category by category, which is why this report uses explicit
categories.

Largest production files (unchanged by this mission except `syle_sema`):

| File | Lines |
| --- | ---: |
| `crates/syle_codegen/src/wasm_rt.rs` | 10,620 |
| `crates/syle_sema/src/lib.rs` | 4,843 |
| `crates/syle_parser/src/lib.rs` | 4,149 |
| `crates/syle_lsp/src/analysis.rs` | 3,899 |
| `crates/syle_codegen/src/native.rs` | 2,860 |

## 7. Supported platforms

Verified on `x86_64-pc-windows-msvc` (Windows, Git Bash): VM, native (via
`rustc 1.100.1`), C99 (MSVC `19.44.35230`), WASM under Node.js `v25.2.1`,
CPython bridge when an interpreter is present, MSVC-built C shared library
through the dynamic C ABI. Linux/macOS behaviour is covered by code paths shared
with the existing `cc`/`clang` discovery but was not executed on this host.

## 8. Next concrete engineering action

Implement a `Bytes` value type end-to-end (VM, native, C99, WASM, safety,
`json`/`text` conversions) together with FFI mapping to a `(ptr, len)` span, then
build the deferred opaque-handle mechanism on top of it with explicit
`release`/`clone` operations and use-after-release tests. That is the single
blocker behind the deferred items in `docs/INTEROPERABILITY.md` §6 and it is too
large to be an incidental patch in this mission.
