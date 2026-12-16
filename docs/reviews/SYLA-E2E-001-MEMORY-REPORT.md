# SYLA-E2E-001 — Memory and Ownership Report

Status: PARTIALLY_VERIFIED (prior verified memory evidence preserved; no new
sanitizer or churn run was performed in this segment).

## Verified design and prior evidence (checkpoint 9d17cee, suite 395 passed)

- Static ownership/borrowing checks (`syla_safety`, SYLA/0 `verify_ownership`)
  reject use-after-move, double move and aliasing in suites
  `ownership_intelligence`, `loop_ownership`, `semantic_reliability`.
- C99 backend uses reference counting; `c99_reclamation` exercises a
  200,000-iteration non-retaining string churn workload under the
  `SYLA_MAX_ALLOC_BYTES` live-byte ceiling (2 MB) and passes. The suite's
  shorter 20,000-iteration probe confirms peak/final tracked live bytes stay
  bounded instead of growing linearly, and retained program data is
  distinguished from leaks.
- SYLA/0 bootstrap runtime (P1-01) tracks live bytes per allocation: list
  growth arrays, map rehash buckets and file-read scratch buffers are freed on
  normal and error paths; `syla_peak_alloc_bytes()` reports the high-water
  mark; retained values use the documented bootstrap-arena lifetime.
- Known limitation remains documented: the C99 backend's deep reclamation is
  partial for some temporary/discarded borrowed-call results in hot loops.
  `README.md` / `CHANGELOG.md` mention P1-03–P1-05 as remaining.

## This segment

- New browser virtual-file resolver copies only in-memory `String` sources and
  enforces bounded file count/name/path rules; no host filesystem access.
- New `E0416` host-FFI rejection prevents generating WASM that would trap.
- No AddressSanitizer / UBSan / LSan / TSan run and no new allocation
  instrumentation were performed on this Windows host in this turn. No claim
  of global memory safety is made.

## Required next evidence

Re-run `c99_reclamation` and the full workspace gate on the final candidate,
extend churn to bytes/lists/maps/records/variants/closures as required by
SYLA-E2E-001 section 14, and run sanitizer-capable Unix CI jobs where available.
