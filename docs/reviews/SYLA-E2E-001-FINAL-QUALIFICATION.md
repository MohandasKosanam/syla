# SYLA-E2E-001 — Final Qualification

Status: **SYLA_E2E_001_PARTIALLY_VERIFIED** (qualification is ongoing; this
record captures the current verified state after the rc.2/browser/identity
milestone).

## Starting state and current state

- Starting remote HEAD: `dcfc2acb24eee400a3af7a75178e93cf61cd32dc` (development
  branch `syle-autonomous-correction`, workspace `C:\Users\mohan\Downloads\syla`).
- Local main fix branch: `main-identity-fix` at `99975c8`, parent
  `origin/main` `e7c8b19` (historical Syle release). Not pushed.
- Current working tree: browser virtual-module fix, `E0416` FFI refusal,
  version `1.0.0-rc.2`, canonical installers/packager/workflows, new tests,
  E2E records and identity report. Local commit on `syle-autonomous-correction`:
  `c8d1cbdcd3c3878561684f3955946984520edae5` (parent `dcfc2ac`). Nothing
  pushed; local `main-identity-fix` remains at `99975c8`.

## Current test evidence

- Existing baseline (checkpoint `9d17cee`): 395 workspace tests passed locally;
  CI runs `49792643984` and `49798369178` green across Windows/Ubuntu/macOS
  including both self-host bootstrap jobs.
- New permanent tests added in this milestone:
  - `crates/syla_web/src/lib.rs`: 5 new unit tests (browser virtual modules:
    edited 12/22, alias+nested, missing/cycle/private, path confinement,
    `E0416` FFI refusal), total 10 in the file.
  - `crates/syla_cli/tests/identity_distribution.rs`: 6 tests.
  - `crates/syla_web/tests/wasm_bridge.rs`: extended existing Node bridge test
    to compile/execute edited multi-file program (`MOD:484`).
- Targeted runs observed green: `syla_web` 10 unit + bridge; `identity_distribution`
  6/6; `identity` 10/10; `release_v1` (version assertion updated to
  `CARGO_PKG_VERSION`).
- Full local gate on the final working tree (offline, `SYLA_REQUIRE_CC=1`):
  `cargo check --workspace --locked --offline` exit 0; `cargo clippy
  --workspace --all-targets --locked --offline -- -D warnings` exit 0;
  `SYLA_REQUIRE_CC=1 cargo test --workspace --locked --offline --no-fail-fast`
  ran 406 tests: 405 passed and 1 failed (`release_v1` line 153: release.yml
  lacked a lowercase `sha256` check). `.github/workflows/release.yml` was fixed
  by adding `(cd dist/release && sha256sum -c *.sha256)`; the targeted trio
  `identity` (10 passed), `identity_distribution` (6 passed) and `release_v1`
  (1 passed) then passed, and `cargo build --release --locked --offline --bin
  syla` exit 0 reporting `SYLA 1.0.0-rc.2 (Edition 2026)`. Logs preserved in
  `dist/gate.log`; tests total 406 (395 existing + 11 new).
- Browser: headless Chrome 158, fresh static export served at
  `http://127.0.0.1:8971/playground/index.html`: all 14 examples swept
  unchanged (13 outputs equal CLI VM; example 10 CLI-only with explanation,
  empty output, no trap); edited `09` (12→22) prints `484`; edited `12` prints
  independently expected `2/164/8/10`; new program prints `42`; missing module
  reports `E0121` with empty output; `ERRORS=[]`.
- Distribution (Windows): final rc.2 archive 2,470,258 bytes SHA-256
  `56c04d4d74c5e2723151f152b37ba526925b7460d1f91cbf185d32df056b861c`;
  `sha256sum -c` OK; fresh clean install after final repack observed
  `SYLA 1.0.0-rc.2 (Edition 2026)` and ran a new 40+2 program with output `42`
  (exit 0); earlier clean-install run of the same candidate verified module VM
  run `81`, bytecode run `81`, WASM 16,853 bytes, C build and `fmt`; legacy,
  tampered and `v1.0.0` installer paths rejected.

## Feature counts (current inventory)

The feature inventory TSV currently tracks 35 feature groups across language,
runtime, tooling, browser, website, distribution, CI and performance. It is a
work-in-progress matrix, not a claim of exhaustive feature enumeration.
Current statuses in that file: 1 PASS (generic functions/records/choices and
generic impl<T>, prior verified suite plus self-host corpus/fixpoint), 33
PARTIALLY_VERIFIED, 1 NOT_TESTED (performance), 0 FAIL, 0 NOT_IMPLEMENTED
rows (the absent Python backend is recorded in the backend matrix as
NOT_IMPLEMENTED; SYLA/0 async/reactive is a documented subset limitation).
Explicit limitations are recorded per row. These are feature-group counts, not
individual function/construct counts; no fabricated coverage numbers are
reported.

## Defect status

- Fixed locally and verified: D-BROWSER-001 (founder modular-edit defect),
  D-BROWSER-002 (example 10 trap), D-IDENT-002-02..05 (version drift,
  misleading installer instructions, verification/PATH gaps, archive precedence).
- Corrected locally but PUBLICLY BLOCKED: D-IDENT-002-01 (public `main`
  installer still legacy until authorized merge/push/publication).
- Documented/accepted: D-BROWSER-003 (single-threaded inline WASM concurrency
  profile; page now states it).
- Open qualification gaps: Linux/macOS install execution, performance/stress
  measurements, full feature-by-feature backend parity rerun, browser
  interaction/security retest, additional browser engines, self-host rerun on
  final commit.

## Release blockers

1. Public one-line installer still serves legacy Syle because `origin/main` is
   the historical release and no authorized correction has been pushed/merged.
2. No genuine SYLA release (`v1.0.0-rc.2`) is published and the development
   commits are not pushed; requires explicit founder authorization.
3. Linux/macOS distribution installation has not been executed on real hosts.

## Classification

**SYLA_E2E_001_PARTIALLY_VERIFIED** — the founder-reported browser defect and
the local identity/distribution implementation are verified with real execution
evidence, but the full E2E scope (all features/backends/platforms/performance)
and public installation correction are not yet complete or authorized.
