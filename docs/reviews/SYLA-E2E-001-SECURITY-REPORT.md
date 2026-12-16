# SYLA-E2E-001 — Capabilities, FFI and Security Report

Status: PARTIALLY_VERIFIED.

## Verified in this segment

- **Browser virtual filesystem confinement** (new unit tests in
  `crates/syla_web/src/lib.rs`): only in-memory bundled module sources are
  supplied; absolute paths, drive prefixes, backslashes, `..` traversal and
  oversized file sets are rejected (`E_BRIDGE_FILES`); missing module `E0121`,
  cycles `E0123`, ambiguous extension `E0120`, private item `E0225`; host
  filesystem is never exposed to the worker/compiler.
- **Host FFI refusal**: C `Extern` and `std::py` calls are rejected at compile
  time with `E0416` and no WASM artifact is produced (unit test, headless
  Chrome example 10, and node wasm_bridge). The CLI still supports these
  operations with capabilities on VM/native/C99, so denial does not remove host
  functionality.
- **Identity/installer security**: SHA-256 sidecar is mandatory; tampered
  sidecar and legacy archive names are rejected with no binary installed;
  extracted binary must report `SYLA ` and must not contain `syle`; `v1.0.0`
  leak/legacy release is explicitly refused. Tests:
  `identity_distribution` (6 tests, including real installer invocation).
- Public instructions no longer advertise the legacy installer; test scans
  README and all playground pages for forbidden legacy references.

## Prior verified evidence (not all re-run this turn)

`docs/reviews/SYLA-GOD-001-MISSION-STATE.md` and earlier E2E security records
cover capability enforcement (`E0401`–`E0403`), host-only operation refusals
(filesystem, process, FFI, `std::py`), infinite-loop timeout and worker restart,
output-size limits, markup escaped as text, and imported-bytes/WASM memory
ceiling with explicit distinction between artifact size and runtime limits.
Those checks were not fully repeated after the rc.2 changes; they must be
re-run on the published candidate.

## Known limits and remaining work

- Capability/runtime-denial matrix should be re-executed across VM/native/C99
  and browser after the rc.2 version bump.
- True concurrency is unavailable in the browser (single-threaded inline
  semantics documented); host-only APIs remain unavailable in WASM.
- Public installation remains unsafe until the authorized main-branch installer
  correction and genuine SYLA release are published.
