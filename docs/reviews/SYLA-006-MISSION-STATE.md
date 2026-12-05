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
- C99 `Text` is NUL-terminated, so `bytes::to_text` of bytes containing U+0000
  truncates at the NUL; VM/native/WASM preserve the NUL. This is a C99 string
  representation limit, documented rather than approximated.

## Next objectives

Foreign pointer-length spans, opaque foreign-resource handles with ownership and
cleanup, broader interoperability, reproducible benchmarks, compiler optimization
and IR verification, VM/native maturity, architectural modularization, advanced
execution capabilities, standard library and language usability improvements,
developer tooling, security qualification and self-hosting preparation.
