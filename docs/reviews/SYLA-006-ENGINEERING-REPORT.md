# SYLA-006 — Engineering report

> **Identity note (SYLA-IDENTITY-001):** this record predates the SYLA identity migration. Commands, crate names, environment variables and project file names quoted below are the historical `syle` spellings that were actually executed at the time. Current equivalents use `syla` — see `docs/IDENTITY_MIGRATION.md`.

## Summary

WASM `Bytes` is now genuinely implemented (not stubbed) and verified by execution
on VM, native, WASM and C99. The previous Phase A1 completion claim is corrected
to `IMPLEMENTED_PARTIALLY_VERIFIED` for that point in time. Binary-data
conformance defects in the VM, native and C99 backends were fixed. The permanent
engineering acceptance policy is persisted in `AGENTS.md`.

## Verification levels

| Level | Evidence |
| --- | --- |
| Source written | WASM Bytes representation/helpers/builtins/methods; semantic fixes in VM/native/C99 |
| Compiler check | `cargo check --workspace --locked` exit 0 |
| Artifacts generated | `.wasm`, native executable, C99 executable |
| Artifacts validated | Node/WebAssembly instantiation succeeded; host `cl.exe` compiled the C99 |
| Programs executed | VM, native, WASM (Node 25.2.1), C99 (`native-c`) |
| Semantics verified | 8 acceptance tests with independent expectations; 49-observation spec |
| Cross-backend conformance | App 23 + spec identical on all four; app 24 identical on VM/native/C99 |
| Regression qualification | 263 passed, 0 failed, 0 ignored with `SYLA_REQUIRE_CC=1` |

Exact test counts:

- `cargo test --workspace --locked --no-fail-fast` (with `SYLA_REQUIRE_CC=1`):
  263 passed, 0 failed, 0 ignored across 58 test binaries.
- New suite `wasm_bytes_semantics`: 8 tests, all passing, all stub-sensitive.

Gates:

- `cargo check --workspace --locked`: exit 0
- `cargo clippy --workspace --all-targets --locked -- -D warnings`: exit 0
- `cargo build --release --locked --bin syla`: exit 0

## Classification

- WASM Bytes / binary-data conformance: `IMPLEMENTED_AND_VERIFIED`.
- Overall SYLA-006: `SYLA_COMPREHENSIVE_COMPILER_MATURITY_PARTIALLY_VERIFIED`
  (foreign spans, opaque handles, optimization, async, tooling, security and
  self-hosting objectives remain).

See `SYLA-006-CORRECTION-REPORT.md` for the defect list and recorded limitations.
