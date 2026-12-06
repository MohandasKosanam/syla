# SYLA-005B — Master mission (binary data & foreign interop)

> **Identity note (SYLA-IDENTITY-001):** this record predates the SYLA identity migration. Commands, crate names, environment variables and project file names quoted below are the historical `syle` spellings that were actually executed at the time. Current equivalents use `syla` — see `docs/IDENTITY_MIGRATION.md`.

**Branch:** `syle-autonomous-correction`  
**Baseline HEAD:** `db5e07f` (SYLA-005 metrics checkpoint)  
**Status:** COMPLETE (local checkpoints; nothing pushed)

## Objective

First-class `Bytes` binary data distinct from `String`, pointer-length foreign spans,
opaque foreign-resource handles, binary file I/O, backend parity, and verified
integration applications. Local commits only.

## Scope delivered

- `Type::Bytes` in `syle_types` (non-Copy), `BYTES_METHODS` shared table.
- Parser normalisation: `bytes`/`byte` → `Bytes`.
- Sema: `Type::Bytes` method arm; builtins `bytes::*`, `fs::read_bytes`, `fs::write_bytes`.
- VM: `Value::Bytes(Vec<u8>)`, method dispatch, builtins.
- Native: `SyleVal::Bytes`, method dispatch, builtins; parity verified.
- LSP: hover/completion from `BYTES_METHODS`.
- C99/WASM: Bytes builtins surface as unsupported (explicit runtime rejection).
- Apps 23 and 24 (binary checksum + file round-trip).
- Records: this file set.

## Deferred

- Foreign pointer-length `Bytes` spans into C libraries: deferred; FFI dispatcher
  currently maps scalar/String only. Next action: extend `FfiType` with a
  `BytesSpan` variant expanding to `(const uint8_t*, int64_t)` and add
  dispatch arms.
- Opaque foreign-resource handles: deferred; requires non-Copy handle type with
  explicit release and use-after-release tests. Next action: introduce
  `Type::Handle`/`Value::Handle` with release semantics.
- Mutable/output byte buffers: deferred with precise reason (lifetime/ownership).

## Overall classification

`SYLA_BINARY_INTEROPERABILITY_PARTIALLY_VERIFIED` (Bytes implemented and verified
on VM+native; foreign spans and handles deferred).
