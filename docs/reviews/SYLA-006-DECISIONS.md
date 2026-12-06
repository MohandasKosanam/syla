# SYLA-006 — Decisions

> **Identity note (SYLA-IDENTITY-001):** this record predates the SYLA identity migration. Commands, crate names, environment variables and project file names quoted below are the historical `syle` spellings that were actually executed at the time. Current equivalents use `syla` — see `docs/IDENTITY_MIGRATION.md`.

1. C99 Bytes implemented as length-aware buffer, not null-terminated strings.
2. Native slice corrected to return Result<Bytes,String> to match VM.
3. ~~WASM Bytes deferred: requires TAG_BYTES + runtime allocators + host
   binary-output import; high risk; not yet implemented.~~
   **Superseded 2026-12-05:** WASM Bytes is implemented with `TAG_BYTES = 18` in
   the existing boxed-value layout. No host binary-output import is needed.
4. ~~Foreign spans and opaque handles deferred with documented blockers.~~
   Reclassified 2026-12-05 as an active implementation objective; the text
   representation prerequisite is complete (see 10). Read-only borrowed `Bytes`
   spans are implemented on the native target (pointer + explicit length, SYLA
   keeps ownership, `Bytes` returns rejected). The VM refuses them explicitly.
   Opaque handles with release semantics remain open.
5. `Bytes` tag is 18, matching `syla_stdlib::Value::Bytes`; layout is length @4,
   data pointer @8, capacity @16.
6. Invalid `Bytes` slice bounds are a recoverable `Err` on every backend because
   the method's declared type is `Result<Bytes, String>`; process aborts were
   defects, not semantics.
7. `bytes::from_hex` trims ASCII whitespace and accepts only hexadecimal digits
   on every backend; sign prefixes and odd lengths are rejected.
8. wasm32 binary file I/O is explicitly unsupported: the builtins return `Err`
   with a backend-specific message. No placeholder success value is returned.
9. Error message detail may differ between backends; `Ok`/`Err` classification
   must not.
10. ~~C99 `Text` remains NUL-terminated; `bytes::to_text` of data containing
    U+0000 is a documented C99 representation limitation.~~ **Superseded
    2026-12-05:** C99 `Text` is a length-aware `SylaText { size_t len; char
    *data; }` with authoritative `len` and NUL-terminated storage, so embedded
    U+0000 is preserved by construction, comparison, concatenation, encoding
    and `Yield`. The C ABI still sees `data` as `const char*`; a `Text`
    containing U+0000 remains an explicit FFI error rather than being truncated.
