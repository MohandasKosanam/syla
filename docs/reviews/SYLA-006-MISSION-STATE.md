# SYLA-006 — Mission state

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
`syle_stdlib`), stored in the standard 24-byte boxed cell: tag @0, byte length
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
| 1. Source written | `crates/syle_codegen/src/wasm_rt.rs` (+ VM/native/C99 corrections) |
| 2. Compiler check | `cargo check --workspace --locked` exit 0 |
| 3. Artifact generated | `.wasm`, native `.exe`, C99 `.exe` |
| 4. Artifact validated | WebAssembly instantiation in Node; host `cl.exe` accepted the C99 |
| 5. Program executed | VM, native, WASM (Node), C99 (`native-c`) |
| 6. Semantics verified | 8 new acceptance tests with independently derived expectations |
| 7. Cross-backend | app 23 + comprehensive spec byte-identical on all four backends |
| 8. Regression | `SYLE_REQUIRE_CC=1 cargo test --workspace` = 263 passed, 0 failed, 0 ignored |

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
  length-aware `SyleText { size_t len; char *data; }`. `len` is authoritative
  and may include U+0000; `data` stays NUL-terminated at `len` so the C ABI can
  borrow it without copying. Construction, length, equality, ordering,
  concatenation, `bytes::from_text`/`to_text`, method dispatch
  (`len`/`contains`/`starts_with`/`ends_with`/`upper`/`lower`/`repeat`/`trim`),
  `text::len`/`text::contains`/`text::split_once` and `Yield` are length-aware.
  Verified by `crates/syle_cli/tests/text_semantics.rs` on VM, native, C99 and
  WASM.
- Passing a `Text` containing U+0000 to a C function remains an explicit error:
  a `const char*` ABI cannot carry an embedded NUL, so the FFI boundary rejects
  it with a diagnostic instead of truncating (explicit marshalling).

## Increment 2026-12-05: C99 length-aware Text

- Representation: `SyleText { size_t len; char *data; }`, `SyleVal.u.text`.
- All `strlen`/`strcmp`/`strstr` text paths replaced with length/explicit bounds
  (`syle_text_eq`, `syle_text_cmp`, `syle_text_find`, `syle_utf8_count_n`).
- `Yield` writes `len` bytes with `fwrite`, so embedded U+0000 is preserved.
- New suite `crates/syle_cli/tests/text_semantics.rs`: 4 tests, 18 independent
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
- New suite `crates/syle_cli/tests/ffi_span.rs`: builds a real C shared library
  with the host compiler, builds and executes a native program against it,
  checks independently computed results (`508`, `5`, `1`, `0`, `0`, `0`), asserts
  the VM refusal, and asserts `E0414` for a `Bytes` return.

## Performance baseline

`docs/reviews/SYLA-006-PERFORMANCE-BASELINE.md` records the first reproducible
numbers before optimization: startup, `check`, VM run, `syle bench` across VM /
native -O0 / native -O2 / WASM, and artifact sizes. It also lists the gaps that
block speedup claims (no phase instrumentation, build vs execution time mixed in
`syle bench`, no memory measurement, C99 absent from the harness).

## Next objectives

Phase-level compiler timing instrumentation (lex/parse/sema/ownership/IR/opt/
codegen), separating build from execution in `syle bench`, adding C99 to the
harness, then mutable caller-owned output buffers, opaque foreign-resource handles with
ownership and cleanup, reproducible benchmark baselines, compiler optimization
and IR verification, VM/native maturity, architectural modularization, advanced
execution capabilities, standard library and language usability improvements,
developer tooling, security qualification and self-hosting preparation.

## Increment 2026-12-05: professional performance instrumentation

- `crates/syle_cli/src/timing.rs` records `PhaseTimings` (lex, parse, modules,
  sema, safety, lower, optimize, overhead, total) for every compilation. Always
  measured, reported when `SYLE_TIMINGS` is set; `check`, `run` and `build` print
  one `[timings]` line on stderr. Same binary and code path in both modes.
- `CompilationUnit::timings` exposes the values to the harness and the LSP.
- `syle bench` rewritten to measure **build time and run time separately**, add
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

Tests (`crates/syle_cli/tests/text_semantics.rs`, now 8 tests):

- `text_operations_dispatch_matches_expectations_on_vm_and_native` — 17
  independently derived observations.
- `..._on_c99_when_cc_present` — same observations through the host C compiler.
- `text_split_and_join_match_expectations_on_wasm` — the WASM-supported subset.
- `unimplemented_wasm_text_operations_trap_instead_of_fabricating_values` —
  fails if the `Unit` fallback is restored.
- Plus the earlier length-aware `Text` tests (unchanged, still passing).

Evidence: workspace `SYLE_REQUIRE_CC=1 cargo test --workspace --locked` =
**278 passed, 0 failed, 0 ignored, 60 binaries, exit 0**; C99 and WASM programs
executed; parity compared on all four backends; `syle bench benchmarks -n 5`
produces identical output strings on VM, native `-O0`, native `-O2`, C99 and WASM
for every benchmark those backends support.

Recorded WASM limitation (unchanged capability, now honest): `text::replace`,
`text::chars` and `text::substring` have no wasm32 implementation and trap.

## Measured optimization target (next increment)

`fib_recursive`: VM 154.5 ms in-process, native `-O2` 407.1 ms process (≈304 ms
after the 103 ms startup baseline). Every Syle call in the native backend becomes
`syle_dispatch("<name>", Vec<SyleVal>)`: one `Vec` allocation plus a string
comparison per call. Direct static dispatch for named calls is the measured fix.
