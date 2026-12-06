# SYLA-006 — Autonomous engineering acceptance correction

> **Identity note (SYLA-IDENTITY-001):** this record predates the SYLA identity migration. Commands, crate names, environment variables and project file names quoted below are the historical `syle` spellings that were actually executed at the time. Current equivalents use `syla` — see `docs/IDENTITY_MIGRATION.md`.

Date: 2026-12-05
Scope: correct the Phase A1 completion claim, replace WASM `Bytes` stubs with real
implementations, verify binary-data semantics on executed backends.

## 1. Classification correction

| Item | Previous claim | Corrected state at that time | State now |
| --- | --- | --- | --- |
| Phase A1 WASM Bytes | "completed" while functions were stubs | `IMPLEMENTED_PARTIALLY_VERIFIED` | `IMPLEMENTED_AND_VERIFIED` |
| Reason | — | compilation/validation/instantiation prove infrastructure, not data semantics | builtins exist, execute and match independent expectations on four backends |

The claim was wrong under the repository's no-placeholder policy: the WASM
`bytes::*` calls reached `__rt_call_builtin`'s `Unit` fallback, so `hex()` and
friends produced `nothing` at runtime while the program still compiled and
instantiated.

## 2. Repository verification

- Active root: `C:/Users/mohan/Downloads/syla`
- Branch: `syle-autonomous-correction`
- HEAD at start: `9b85fb0` (`SYLA-006: mission records and C99 Bytes parity checkpoint`), working tree clean.
- Worktrees: primary root plus two auxiliary `.claude/worktrees/*` trees. The
  earlier stale-worktree problem is resolved: all verification in this report ran
  in the primary worktree, which contains the current HEAD and the edited sources.
- Nothing was pushed.

## 3. What was implemented (WASM)

`TAG_BYTES = 18` (same tag as `syla_stdlib::Value::Bytes`). Layout: tag @0,
length @4, data pointer @8, capacity @16 in the existing 24-byte boxed cell.

New runtime helpers (decomposed instead of one large unverifiable block):

- `__rt_new_bytes(ptr, len)` — allocate, copy, box.
- `__rt_utf8_valid(ptr, len)` — RFC 3629 validator returned as `i32`; used by
  `to_text`. Rejects overlongs (`C0/C1`, `E0 80..9F`, `F0 80..8F`), surrogates
  (`ED A0..BF`), truncation and `> U+10FFFF` (`F4 90..`).
- `__rt_bytes_concat(a, b)` — one allocation, operand-independent result.

Builtins: `bytes::from_text`, `bytes::to_text`, `bytes::hex`,
`bytes::from_hex` (trims ASCII whitespace, rejects odd length and non-hex
digits, accepts both cases, emits lowercase), `bytes::to_list`,
`bytes::from_list` (explicit 0..=255 validation with `Err`).

Methods: `len`, `is_empty`, `get` (`Option`, negative and out-of-range → `None`),
`slice` (`Result`, inverted/out-of-range → `Err`), `concat`, `hex`, `to_text`.
Equality is byte-exact (length + `memcmp`), `Clone` copies the buffer, and
`str`/display yields `<Bytes n>`.

## 4. Defects corrected outside WASM

Verification exposed real semantic defects on other backends; fixing them was
required for conformance, not optional polish:

- VM `bytes::from_hex` propagated `?` out of the builtin, aborting the program on
  `"0g"`; now returns `Err`. Also made digit-strict (`+1`/`-1` rejected).
- VM, native and C99 `Bytes.slice` aborted on invalid bounds even though the
  method's declared type is `Result<Bytes, String>`; all now return `Err`.
- C99 `from_hex` did not trim and accepted sign-prefixed chunks; fixed.
- C99 `to_text` accepted overlong/surrogate sequences; replaced with an RFC 3629
  validator.
- C99 `Bytes` display was `<value>`; now `<Bytes n>`.
- C99 `Clone` of `Bytes` returned an aliasing value; now deep copies.

## 5. Evidence

The 49-observation specification program (`bytes_spec`) covers: empty Bytes,
byte lengths, all 256 byte values, embedded NUL, values above 127, invalid byte
values, `get` at 0/127/128/255 and out of range, valid and invalid UTF-8
(overlong, surrogate, truncated, bare continuation), UTF-8 round trip, hex
round trip (uppercase input), hex trimming, invalid/odd hex, equality and
inequality, slice boundaries and invalid bounds, concatenation with operand
immutability, clone equality and display, generic `List<Bytes>` containers.

Executed results:

- VM: 49/49 expected observations.
- Native (`--target native`, rustc): 49/49, identical bytes to VM.
- WASM (`--target wasm`, Node 25.2.1 `WebAssembly.instantiate`): 49/49,
  identical bytes to VM.
- C99 (`--target native-c`, host `cl.exe` from Visual Studio 2022): 49/49,
  identical after CRLF normalization.

Applications:

- App 23 `bytes_checksum`: 7/7 observations identical on VM, native, WASM, C99.
- App 24 `binary_file_roundtrip`: 6/6 identical on VM, native, C99. WASM has no
  file host import; the test asserts a loud runtime failure with no fabricated
  output rather than claiming support.

Gates:

| Gate | Result |
| --- | --- |
| `cargo check --workspace --locked` | exit 0 |
| `cargo clippy --workspace --all-targets --locked -- -D warnings` | exit 0 |
| `SYLA_REQUIRE_CC=1 cargo test --workspace --locked --no-fail-fast` | 263 passed, 0 failed, 0 ignored (58 test binaries) |
| `cargo build --release --locked --bin syla` | exit 0 |

The 8 new tests in `crates/syla_cli/tests/wasm_bytes_semantics.rs` fail against
stubs: they assert independently derived output, not merely "compiles".

## 6. Remaining limitations (explicit)

1. WASM binary file I/O is unsupported (no host import) and returns an explicit
   `Err`; app 24 is not applicable to WASM.
2. Error message text for invalid UTF-8 and invalid slice bounds differs in
   detail between backends; `Ok`/`Err` classification is identical and tested.
3. C99 `Text` is NUL-terminated: `bytes::to_text` of data containing U+0000
   truncates at the NUL. VM/native/WASM preserve it. Documented representation
   limit, not approximated.

## 7. Next objectives

Foreign pointer-length spans, opaque foreign-resource handles and cleanup,
broader/live C buffer interoperability, reproducible benchmarks, frontend and
optimizer work with IR verification, VM/native maturity, modularization,
advanced execution capabilities, standard library and usability improvements,
developer tooling, security qualification, self-hosting preparation.
