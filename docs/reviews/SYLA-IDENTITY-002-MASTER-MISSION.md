# SYLA-IDENTITY-002 — Master mission

**Workspace:** `C:\Users\mohan\Downloads\syla`
**Branch:** `syle-autonomous-correction` (branch name retained; see §Repository)
**Starting checkpoint:** `bdf4d12` (SYLA-006 native call-cost optimization and
benchmark warm-up, 278 tests green) → local identity migration `a4343d3`
(SYLA-IDENTITY-001) → `bf75894` (structural IR verification, 297 tests)
**Status:** `SYLA_GITHUB_IDENTITY_MIGRATION_VERIFIED` (rename),
`SYLA_GITHUB_PUSH_VERIFIED` (non-force push of the development branch),
`SYLA_REMOTE_CI_VERIFIED` (green run observed on all three OS runners).

## Objective

Complete the GitHub half of the identity migration that SYLA-IDENTITY-001 left
authorization-gated: rename the repository in place from `MohandasKosanam/syle-a`
to `MohandasKosanam/syla`, re-point the local `origin`, update every active URL
in the tree, push the development branch without force, observe the remote CI
result, and record the outcome. Then hand control back to SYLA-006.

## Authorized scope

- Rename the repository in place (not a duplicate, not a deletion).
- Re-point `origin` at the canonical URL.
- Update repository description and homepage.
- Update active URLs in `Cargo.toml`, `README.md`, `scripts/install.sh`,
  `scripts/install.ps1`, `editors/vscode/package.json`.
- Normal, non-force push of `syle-autonomous-correction`.
- Observe the resulting CI run and record its real outcome.

Explicitly **not** authorized and not performed: duplicate repository, deletion,
force push, visibility change, default-branch rename, merge into `main`, package
or extension publication, releases, credential exposure.

## Constraints binding this mission

- `AGENTS.md` acceptance policy: no placeholder functionality, explicit failure
  for unsupported capabilities, eight evidence levels, exact test counts.
- No Git history rewrite, no force push, no remote mutation without
  authorization, no repository visibility change, no package or release
  publication.
- Historical engineering records keep their original wording and the `syle-a`
  spelling they were written with; only active files use `syla`.
- Remote CI success is never claimed unless the actual workflow result was
  observed.

## Dependency sequence actually followed

1. Pre-flight: verified HEAD, worktree cleanliness, exact outgoing commit range
   (`bdf4d12..HEAD`) audited for secrets and sensitive artifacts; confirmed the
   target name `syla` was free.
2. Rename through the GitHub CLI (`gh repo rename syla`); local `origin`
   re-pointed at `https://github.com/MohandasKosanam/syla.git`; description and
   homepage updated.
3. Verified redirect behaviour: old web URL 301, new web URL 200; GitHub Pages
   `https://mohandaskosanam.github.io/syla/` answers 200, old
   `/syle-a/` path answers 404.
4. Active URLs updated in one commit (`af77463`, 12 files) on top of the
   integrated remote commit `0aec003` (fast-forward rebase, no force).
5. Gates re-run to completion on that tree: `cargo check` exit 0, `cargo clippy`
   exit 0, `SYLA_REQUIRE_CC=1 cargo test` exit 0 with 297 passed / 0 failed /
   0 ignored over 61 binaries, `cargo build --release` exit 0.
6. Pushed `af77463` (fast-forward `0aec003..af77463`); remote tip verified equal
   to local HEAD.
7. Observed CI run `47599119590` on `af77463`: ubuntu-latest and macos-latest
   green, windows-latest red — `formatter_preserves_comments_idempotently_and_keeps_semantics`
   panicked at `crates/syla_cli/tests/formatter_roundtrip.rs:80` because
   application 24 hard-coded `/tmp/...` paths that do not exist on the Windows
   runner.
8. Fixed application 24 to use relative, portable `syla_out.*` names (matching
   the existing `.gitignore` convention) and dropped the `fs::remove_file`
   cleanup that the C99 backend does not support; verified local run prints
   `8 / 0001027f80ff002a / true / 0 / true / 1`; `formatter_roundtrip` 5
   passed, `wasm_bytes_semantics` 8 passed, `applications` 23 passed, all exit 0.
9. Committed as `ce63022` and pushed (fast-forward `af77463..ce63022`); remote
   tip verified equal to local HEAD.
10. Observed CI run `47600232157` on `ce63022`: all three runners green
    (windows 8m34s, macos 4m58s, ubuntu 3m41s).
11. Recorded the three SYLA-IDENTITY-002 records (this file and siblings) and
    updated `docs/IDENTITY_MIGRATION.md` and `SYLA-006-MISSION-STATE.md`.

## Acceptance criteria and their status

| Criterion | Status |
| --- | --- |
| Repository renamed in place to `MohandasKosanam/syla` | MET |
| Old web URL redirects 301 to new name | MET |
| New web URL and GitHub Pages answer 200; old Pages path 404 | MET |
| Local `origin` points at canonical URL | MET |
| Description and homepage updated | MET |
| Active URLs use canonical `syla` | MET |
| Development branch pushed without force | MET (`af77463`, then `ce63022`) |
| Remote tip equals local HEAD | MET (`ce630221c2b2107ae394ee62ad0396d86b93939f`) |
| Remote CI green on all three OS runners | MET (run `47600232157`) |
| `main` untouched | MET (no merge performed) |
| Historical records unchanged | MET |
| No force push, no deletion, no visibility change | MET |

**Overall status: `SYLA_GITHUB_IDENTITY_MIGRATION_VERIFIED`,
`SYLA_GITHUB_PUSH_VERIFIED`, `SYLA_REMOTE_CI_VERIFIED`.**

## Follow-on

SYLA-006 resumes under the canonical identity with its objective queue unchanged:
mutable caller-owned output buffers for foreign calls, then opaque foreign-resource
handles with ownership and cleanup.
