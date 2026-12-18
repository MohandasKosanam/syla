# SYLA-IDENTITY-002 — Mission state

**Updated:** 2026-12-06
**Branch:** `syle-autonomous-correction` (name pre-migration, retained)
**Status:** `SYLA_GITHUB_IDENTITY_MIGRATION_VERIFIED`,
`SYLA_GITHUB_PUSH_VERIFIED`, `SYLA_REMOTE_CI_VERIFIED`

## Starting state

| Item | Value |
| --- | --- |
| HEAD at mission start | `bf75894` — structural IR verification (SYLA-006, 297 tests green) |
| Worktree at start | clean |
| Remote at start | `MohandasKosanam/syle-a` (pre-rename) |
| Local `origin` | pointed at the pre-rename URL |

## Work completed

1. **Pre-flight.** Audited the outgoing commit range for secrets and sensitive
   artifacts; confirmed the target name `syla` was free; obtained explicit
   founder authorization for the rename.
2. **Rename.** `gh repo rename syla` executed against `MohandasKosanam/syle-a`;
   repository identity, stars, issues, releases and history preserved.
   `origin` re-pointed at `https://github.com/MohandasKosanam/syla.git`.
   Description set to *SYLA — Human Expression. Machine Precision. Deterministic
   compiled language with Controlled English, mathematical and conventional
   syntax on one static type system.* Homepage set to
   `https://mohandaskosanam.github.io/syla/`.
3. **Redirect verification.** Old web URL `github.com/MohandasKosanam/syle-a`
   answers 301 to the new name; new web URL answers 200. GitHub Pages
   `https://mohandaskosanam.github.io/syla/` answers 200; old
   `/syle-a/` path answers 404.
4. **Active URL migration.** Commit `af77463` "SYLA-IDENTITY-002: point every
   active URL at the renamed repository" (12 files): `Cargo.toml`, `README.md`
   (5 links), `scripts/install.sh`, `scripts/install.ps1`,
   `editors/vscode/package.json`. Integrated the one unseen remote commit
   `0aec003` ("Fix formatting in README header") by fast-forward rebase
   (`git rebase origin/syle-autonomous-correction`); rebase produced a tree
   identical to the tested commit (verified `git diff --stat 6945525 af77463`
   empty). No force push.
5. **Gates re-run on `af77463`.** `cargo check --workspace --locked` exit 0;
   `cargo clippy --workspace --all-targets --locked -- -D warnings` exit 0;
   `SYLA_REQUIRE_CC=1 cargo test --workspace --locked --no-fail-fast` exit 0 —
   297 passed / 0 failed / 0 ignored over 61 binaries;
   `cargo build --release --locked --bin syla` exit 0
   (`target/release/syla.exe`, 6,004,224 bytes).
6. **Push `af77463`.** Fast-forward `0aec003..af77463`; remote tip verified
   equal to local HEAD.
7. **CI observation — first run (`47599119590`).** ubuntu-latest ✓ 3m36s,
   macos-latest ✓ 2m28s, windows-latest ✗ 3m30s. Failure:
   `formatter_preserves_comments_idempotently_and_keeps_semantics` panicked at
   `crates/syla_cli/tests/formatter_roundtrip.rs:80`:
   `run failed for D:\a\syla\syla\examples\apps\24_binary_file_roundtrip.syla:
   Called 'unwrap()' on 'Err(The system cannot find the path specified.
   (os error 3))'`. Root cause: application 24 hard-coded `/tmp/...` paths;
   the local `C:\tmp` directory had masked the portability defect.
8. **Fix application 24.** `examples/apps/24_binary_file_roundtrip.syla` now uses
   relative `syla_out.roundtrip.bin` / `syla_out.empty.bin` names (matching the
   existing `.gitignore` `syla_out.*` convention); the `fs::remove_file` cleanup
   was dropped because the C99 backend reports "Unsupported builtin in C99
   backend: fs::remove_file". Local run prints
   `8 / 0001027f80ff002a / true / 0 / true / 1`. Suites verified locally:
   `formatter_roundtrip` 5 passed, `wasm_bytes_semantics` 8 passed,
   `applications` 23 passed, all exit 0 under `SYLA_REQUIRE_CC=1`.
9. **Commit and push `ce63022`.** "SYLA-006: make application 24 binary
   round-trip portable"; pushed fast-forward `af77463..ce63022`; remote tip
   verified equal to local HEAD (`ce630221c2b2107ae394ee62ad0396d86b93939f`).
10. **CI observation — second run (`47600232157`).** All three runners green:
    windows-latest ✓ 8m34s, macos-latest ✓ 4m58s, ubuntu-latest ✓ 3m41s.
    Node.js 20 deprecation annotations present on all three jobs (non-blocking).
11. **Records.** Created `SYLA-IDENTITY-002-{MASTER-MISSION,MISSION-STATE,
    ENGINEERING-REPORT}.md`; updated `docs/IDENTITY_MIGRATION.md` (push status →
    `SYLA_GITHUB_PUSH_VERIFIED`, CI status recorded); updated
    `SYLA-006-MISSION-STATE.md` repository-identity section.

## Local checkpoints

| Commit | Content |
| --- | --- |
| `af77463` | SYLA-IDENTITY-002: point every active URL at the renamed repository (12 files) |
| `ce63022` | SYLA-006: make application 24 binary round-trip portable |

## Remote state

- Repository: `MohandasKosanam/syla` (public, default `main`, unchanged)
- Development branch: `syle-autonomous-correction` (published, tip `ce63022`)
- `main`: untouched (no merge performed)
- Remote CI: run `47600232157` green on ubuntu, macos and windows

## Next

Continue SYLA-006 under the canonical identity. Next objective: mutable
caller-owned output buffers for foreign calls, then opaque foreign-resource
handles with ownership and cleanup.

## 2026-12-18 — main correction pushed, rc.2 published, public install verified

- `main` corrected from historical `e7c8b19` to `d4406d5`:
  - `99975c8` / `50a544f` — canonical SYLA rc.2 installers, README, Pages guard
    refusing deployment from historical `main`.
  - `a1d20fe` — historical `release_v1` test aligned with the Pages guard.
  - `1c3383c` / `d4406d5` — public installer verification workflow added; POSIX
    `native-c` build and run split.
- Tag `v1.0.0-rc.2` created on `dc80a57` and pushed. Release workflow run
  `50318578256` **success**; prerelease `v1.0.0-rc.2` published with
  `syla-v1.0.0-rc.2-x86_64-pc-windows-msvc.zip` (2,473,198 bytes, SHA-256
  `c244dcc56e77434ea5d694f89c826fbaec4b2bfa3c8b95f5a824f52819fe3d72`),
  `syla-v1.0.0-rc.2-x86_64-unknown-linux-gnu.tar.gz` (SHA-256
  `b32a9448c0c858bfe958568571073202e03bcd25bb82a64e810d62650c44ff4d`),
  `syla-v1.0.0-rc.2-aarch64-apple-darwin.tar.gz`, sidecars and
  `syla-language.vsix`.
- Public installer verification run `50331020232` **success** on Ubuntu, macOS
  and Windows PowerShell 5.1 with the exact `main` one-line commands.
- Main CI run `50330967157` **success** on Ubuntu, Windows and macOS.
- Pages run `50318981560` **success**; live site and example 09 edit (`484`)
  verified in headless Chrome.
- Historical `v1.0.0` tag and assets unchanged. Records updated in
  `SYLA-IDENTITY-002-REPORT.md`, `SYLA-E2E-001-FINAL-QUALIFICATION.md`,
  `SYLA-E2E-001-DISTRIBUTION-REPORT.md`, `SYLA-E2E-001-DEFECT-REGISTER.md`
  and `SYLA-GOD-001-MISSION-STATE.md`.
