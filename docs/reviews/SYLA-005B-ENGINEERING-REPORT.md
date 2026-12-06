# SYLA-005B — Engineering report

> **Identity note (SYLA-IDENTITY-001):** this record predates the SYLA identity migration. Commands, crate names, environment variables and project file names quoted below are the historical `syle` spellings that were actually executed at the time. Current equivalents use `syla` — see `docs/IDENTITY_MIGRATION.md`.

## Summary

Implemented first-class `Bytes` on VM and native backends with binary file I/O,
hex, list conversion, and explicit fallible UTF-8 decoding. Verified parity
across apps 23 and 24. Foreign spans and opaque handles deferred with documented
blockers.

## Verification

- cargo check: exit 0
- cargo clippy -D warnings: exit 0
- cargo test: 255 passed, 0 failed, 0 ignored
- cargo build --release --bin syle: exit 0

## C99 Bytes implementation (SYLA-005B.1)

Implemented length-aware binary runtime representation in C99 backend:
- `SYLE_T_BYTES` tag, `SyleBytes` struct (len/cap/data).
- Constructor, equality (memcmp), checked indexing, slicing (Result-wrapped),
  concatenation, hex, fallible UTF-8 to_text, from_text, from_hex, to_list,
  from_list (range validation), fs::read_bytes, fs::write_bytes.
- Embedded NUL and values 0-255 preserved.

Verified: apps 23 and 24 produce identical output on VM, native and C99.

## Classification

Overall: `SYLA_BINARY_INTEROPERABILITY_PARTIALLY_VERIFIED` (C99 now parity; WASM/FFI/handles remain).
