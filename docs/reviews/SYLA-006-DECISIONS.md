# SYLA-006 — Decisions

1. C99 Bytes implemented as length-aware buffer, not null-terminated strings.
2. Native slice corrected to return Result<Bytes,String> to match VM.
3. WASM Bytes deferred: requires TAG_BYTES + runtime allocators + host binary-output import; high risk; not yet implemented.
4. Foreign spans and opaque handles deferred with documented blockers.