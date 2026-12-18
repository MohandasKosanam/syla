# SYLA-E2E-001 — Final Qualification

Status: **SYLA_E2E_001_PARTIALLY_VERIFIED** (qualification is ongoing; this
record captures the current verified state after the rc.2 publication, public
installer correction and live-site redeployment on 2026-12-18).

## Starting state and current state

- Starting remote HEAD: `dcfc2acb24eee400a3af7a75178e93cf61cd32dc` (development
  branch `syle-autonomous-correction`, workspace `C:\Users\mohan\Downloads\syla`).
- Verified development commit: `dc80a57` on `syle-autonomous-correction`,
  pushed to `origin`; CI run `49847819747` green on all five jobs
  (`ubuntu-latest`, `windows-latest`, `macos-latest`,
  `Self-Host Bootstrap (ubuntu-latest)`, `Self-Host Bootstrap (macos-latest)`).
- Public `main` corrected from historical `e7c8b19` to `d4406d5`:
  - `99975c8`, `50a544f` — canonical SYLA rc.2 installers, README, Pages guard.
  - `a1d20fe` — historical `release_v1` test aligned with the Pages guard.
  - `1c3383c`, `d4406d5` — public installer verification workflow added and its
    POSIX `native-c` build/run check split.
- Local main fix branch `main-identity-fix` is at `d4406d5` and matches
  `origin/main`.

## Publication and public verification (2026-12-18)

- Tag `v1.0.0-rc.2` created on `dc80a57` and pushed to `origin`.
- Release workflow run `50318578256`: **success**. All build, clean-install
  qualification and VSIX jobs passed on Windows, Ubuntu and macOS; the macOS
  clean-install job was retried after GitHub hosted-runner capacity cancels.
- Prerelease `v1.0.0-rc.2` published (`isPrerelease: true`, `isDraft: false`,
  https://github.com/MohandasKosanam/syla/releases/tag/v1.0.0-rc.2) with:
  - `syla-v1.0.0-rc.2-x86_64-pc-windows-msvc.zip` (2,473,198 bytes) and sidecar
    (`sha256sum -c` OK; SHA-256
    `c244dcc56e77434ea5d694f89c826fbaec4b2bfa3c8b95f5a824f52819fe3d72`);
  - `syla-v1.0.0-rc.2-x86_64-unknown-linux-gnu.tar.gz` (2,587,626 bytes) and
    sidecar (SHA-256
    `b32a9448c0c858bfe958568571073202e03bcd25bb82a64e810d62650c44ff4d`);
  - `syla-v1.0.0-rc.2-aarch64-apple-darwin.tar.gz` (2,352,129 bytes) and sidecar;
  - `syla-language.vsix` and sidecar.
  - Release notes body is `docs/RELEASE-NOTES-v1.0.0-rc.2.md`.
- Public installer verification run `50331020232` on `main` (`d4406d5`):
  **success** on `ubuntu-latest`, `macos-latest` and `windows-latest`. Each job
  used the exact public one-line command from `main` (`curl .../main/scripts/
  install.sh | sh`; PowerShell 5.1 `irm .../main/scripts/install.ps1 | iex`),
  verified `SYLA 1.0.0-rc.2 (Edition 2026)`, PATH setup, module VM run `81`,
  formatter idempotence, bytecode `81`, WASM and C artifacts, `native-c` run
  `81`, and generic impl output `42,42,text`. Windows job is explicitly
  PowerShell 5.1; POSIX job covers Linux and macOS.
- Main CI run `50330967157` on `d4406d5`: **success** on `ubuntu-latest`,
  `windows-latest`, `macos-latest`.
- Pages workflow run `50318981560` (`workflow_dispatch` on
  `syle-autonomous-correction`): **success** (`build-pages`, `deploy`).
- Live site https://mohandaskosanam.github.io/syla/ returns HTTP 200 with the
  current SYLA title and wordmark. Live playground check (headless Chrome,
  2026-12-18): example `09_modular_import` ran `144`; after editing
  `square_int(12)` to `square_int(22)` it ran `484`; no failed requests and no
  console errors.
- The historical tag `v1.0.0` and its `syle-*` assets were not changed.

## Current test evidence

- Existing baseline (checkpoint `9d17cee`): 395 workspace tests passed locally;
  CI runs `49792643984` and `49798369178` green across Windows/Ubuntu/macOS
  including both self-host bootstrap jobs.
- Formatter fixes: `syla fmt` parses only the requested source file; LSP
  formatter preserves generic bounds and block tail expressions.
  `cargo test -p syla_cli --locked --offline --test formatter_roundtrip` passed
  6/6.
- Full local gate on `dc80a57` (offline, `SYLA_REQUIRE_CC=1`):
  `cargo check --workspace --locked` exit 0; `cargo clippy --workspace
  --all-targets --locked -- -D warnings` exit 0; `SYLA_REQUIRE_CC=1 cargo test
  --workspace --locked --no-fail-fast` **407 passed, 0 failed**, exit 0;
  `cargo build --release --locked --bin syla` exit 0. Evidence:
  `dist/gate3.log`, `dist/gate3.exit` (exit 0).
- Local Windows rc.2 qualification (`scripts/qualify-install.py`):
  `QUALIFICATION_PASS version=v1.0.0-rc.2 platform=Windows arch=x86_64`
  (module VM, formatter idempotence, bytecode, WASM, C emission, C99 native-c,
  generic impl, Rust-mediated native).
- Browser: headless Chrome 158, static export: all 14 examples swept unchanged
  (13 outputs equal CLI VM; example 10 CLI-only with explanation, empty output,
  no trap); edited `09` (12→22) prints `484`; edited `12` prints independently
  expected `2/164/8/10`; new program prints `42`; missing module reports `E0121`
  with empty output; `ERRORS=[]`.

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

- Fixed and verified publicly: D-BROWSER-001 (founder modular-edit defect),
  D-BROWSER-002 (example 10 trap), D-IDENT-002-02..05 (version drift,
  misleading installer instructions, verification/PATH gaps, archive precedence),
  D-IDENT-002-01 (public `main` installer now serves SYLA rc.2; verified on
  Linux, macOS and Windows PowerShell 5.1 by run `50331020232`).
- Documented/accepted: D-BROWSER-003 (single-threaded inline WASM concurrency
  profile; page now states it).
- Open qualification gaps: performance/stress measurements, full
  feature-by-feature backend parity rerun, additional browser engines,
  self-host rerun on the final published commit.

## Release blockers

None for public installation or publication of the rc.2 prerelease. Remaining
work is qualification depth (performance/stress, full parity matrices,
self-host evidence on the final commit), not release correction.

## Classification

**SYLA_E2E_001_PARTIALLY_VERIFIED** — the browser defect, identity migration,
public installers on Linux/macOS/Windows, prerelease publication and live-site
deployment are verified with real execution evidence, but the full E2E scope
(all features, backends, platforms, performance and stress) is not yet complete.
