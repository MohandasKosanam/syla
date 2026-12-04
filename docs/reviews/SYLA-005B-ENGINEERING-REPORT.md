# SYLA-005B — Engineering report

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

## Classification

Overall: `SYLA_BINARY_INTEROPERABILITY_PARTIALLY_VERIFIED`.