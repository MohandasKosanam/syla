# SYLA-005B — Decisions

> **Identity note (SYLA-IDENTITY-001):** this record predates the SYLA identity migration. Commands, crate names, environment variables and project file names quoted below are the historical `syle` spellings that were actually executed at the time. Current equivalents use `syla` — see `docs/IDENTITY_MIGRATION.md`.

1. `Bytes` is a distinct, non-Copy type from `String`; zero bytes, bytes >127,
   and invalid UTF-8 are preserved. No silent replacement.
2. Text↔bytes conversion is explicit and fallible in the decoding direction
   (`bytes::to_text` returns `Result<String, String>`).
3. Byte lengths are byte counts, not character counts.
4. C99/WASM do not approximate Bytes; unimplemented Bytes builtins fail
   explicitly at runtime.
5. Foreign `Bytes` spans and opaque handles are deferred rather than shipped as
   placeholder APIs; reasons documented in the master mission.
