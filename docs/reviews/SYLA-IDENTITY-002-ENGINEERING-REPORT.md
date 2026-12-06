# SYLA-IDENTITY-002 — Engineering report

**Date:** 2026-12-06
**Scope:** GitHub repository rename `MohandasKosanam/syle-a` → `MohandasKosanam/syla`,
active URL migration, non-force push of the development branch, CI observation,
and the portability fix for application 24 that the first remote run exposed.
**Local result:** `SYLA_IDENTITY_MIGRATION_VERIFIED` (unchanged from 001)
**Remote result:** `SYLA_GITHUB_IDENTITY_MIGRATION_VERIFIED`,
`SYLA_GITHUB_PUSH_VERIFIED`, `SYLA_REMOTE_CI_VERIFIED`

## 1. Method

1. Pre-flight audit of the outgoing commit range for secrets and sensitive
   artifacts; confirmation that the target name `syla` was free.
2. Rename through the GitHub CLI; re-point `origin`; update description and
   homepage.
3. Verify redirect and Pages behaviour before touching any URL in the tree.
4. Migrate active URLs in one commit; integrate the unseen remote commit by
   fast-forward rebase, never by force.
5. Re-run all four verification gates on the migrated tree.
6. Push the development branch normally; verify remote tip equals local HEAD.
7. Observe the CI run; on failure, diagnose root cause, fix the code (not the
   test), verify locally, commit and push again.
8. Observe the final CI run and record its real per-job result.
9. Write the three mission records and update the migration index documents.

## 2. Rename evidence

| Check | Result |
| --- | --- |
| `gh repo rename syla` against `MohandasKosanam/syle-a` | succeeded; identity, stars, issues, releases, history preserved |
| `git remote -v` after re-point | `https://github.com/MohandasKosanam/syla.git` (fetch and push) |
| Repository visibility | public (unchanged) |
| Default branch | `main` (unchanged) |
| Description | *SYLA — Human Expression. Machine Precision. Deterministic compiled language with Controlled English, mathematical and conventional syntax on one static type system.* |
| Homepage | `https://mohandaskosanam.github.io/syla/` |
| Old web URL `github.com/MohandasKosanam/syle-a` | HTTP 301 → new name |
| New web URL `github.com/MohandasKosanam/syla` | HTTP 200 |
| GitHub Pages `mohandaskosanam.github.io/syla/` | HTTP 200 |
| GitHub Pages old path `mohandaskosanam.github.io/syle-a/` | HTTP 404 |

No duplicate repository was created, no deletion performed, no visibility change,
no default-branch rename, no merge into `main`.

## 3. Active URL migration

Commit `af77463` "SYLA-IDENTITY-002: point every active URL at the renamed
repository" touched 12 files:

- `Cargo.toml` — repository/homepage.
- `README.md` — 5 links (install one-liners, playground, CI badge).
- `scripts/install.sh`, `scripts/install.ps1` — `SYLA_REPO` defaults.
- `editors/vscode/package.json` — repository/homepage.

The one unseen remote commit `0aec003` ("Fix formatting in README header") was
integrated with `git rebase origin/syle-autonomous-correction` (fast-forward
semantics; verification `git diff --stat 6945525 af77463` was empty). No force
push was used.

Historical records (`SYLA-002`…`SYLA-006`, `SYLE_*`,
`docs/SYLE_ARCHITECTURE_AUDIT.md`, archived logs under `docs/reviews/logs/`) keep
the literal `syle-a` spelling they were written with; `docs/IDENTITY_MIGRATION.md`
§5 documents this.

## 4. Verification gates on `af77463`

| Gate | Command | Exit | Evidence |
| --- | --- | --- | --- |
| Type/borrow check | `cargo check --workspace --locked` | 0 | finished without warnings |
| Lints | `cargo clippy --workspace --all-targets --locked -- -D warnings` | 0 | zero warnings |
| Full suite | `SYLA_REQUIRE_CC=1 cargo test --workspace --locked --no-fail-fast` | 0 | **297 passed, 0 failed, 0 ignored, 61 test binaries** |
| Release build | `cargo build --release --locked --bin syla` | 0 | `target/release/syla.exe`, 6,004,224 bytes |

`SYLA_REQUIRE_CC=1` genuinely gated the C99 work: MSVC `cl.exe` was used and the
suite fails loudly if no host C compiler is found.

## 5. Push evidence

- First push: fast-forward `0aec003..af77463` (remote tip verified equal to
  local HEAD `af77463`).
- Second push: fast-forward `af77463..ce63022` (remote tip verified equal to
  local HEAD `ce630221c2b2107ae394ee62ad0396d86b93939f`).
- No force push was used at any point; `main` was not touched or merged into.

## 6. Remote CI — first run (`47599119590`, on `af77463`)

| Job | Conclusion | Duration |
| --- | --- | --- |
| ubuntu-latest | ✓ passed | 3m36s |
| macos-latest | ✓ passed | 2m28s |
| windows-latest | ✗ failed | 3m30s |

Failure detail (observed, not inferred):

```
thread 'formatter_preserves_comments_idempotently_and_keeps_semantics' panicked at
crates\syla_cli\tests\formatter_roundtrip.rs:80:5:
run failed for D:\a\syla\syla\examples\apps\24_binary_file_roundtrip.syla:
Called 'unwrap()' on 'Err(The system cannot find the path specified. (os error 3))'
```

Root cause: application 24 hard-coded absolute `/tmp/syla_out.*.bin` paths. The
local Windows host had a `C:\tmp` directory, which masked the portability defect;
the GitHub Actions Windows runner does not. This is a portability defect in the
example, not a test weakness.

## 7. Fix: application 24 portability

`examples/apps/24_binary_file_roundtrip.syla` now uses relative names
`syla_out.roundtrip.bin` and `syla_out.empty.bin`, matching the existing
`.gitignore` convention `syla_out.*`. The `fs::remove_file` cleanup calls were
removed because the C99 backend reports "Unsupported builtin in C99 backend:
fs::remove_file" (a documented unsupported capability; per policy it must fail
explicitly rather than be silently simulated, and the cleanup was not essential
to the round-trip assertion).

Local verification after the fix:

- Program output: `8 / 0001027f80ff002a / true / 0 / true / 1`.
- `formatter_roundtrip`: 5 passed.
- `wasm_bytes_semantics`: 8 passed.
- `applications`: 23 passed.
- All exit 0 under `SYLA_REQUIRE_CC=1`.

The fix was **not** a test weakening: the test assertion and expected output are
unchanged; only the example's file paths were made portable.

## 8. Remote CI — second run (`47600232157`, on `ce63022`)

| Job | Conclusion | Duration |
| --- | --- | --- |
| windows-latest | ✓ passed | 8m34s |
| macos-latest | ✓ passed | 4m58s |
| ubuntu-latest | ✓ passed | 3m41s |

All three runners green. Non-blocking annotation present on all three jobs:
Node.js 20 deprecation notice for `actions/checkout@v4` and `actions/setup-node@v4`
(forced to Node.js 24). No test failures, no warnings promoted to errors.

This is the observed result; `SYLA_REMOTE_CI_VERIFIED` is recorded on the basis
of this run, not on the earlier failed run or on local execution.

## 9. Honest limitations

- The Node.js 20 deprecation annotation is pre-existing in `.github/workflows/ci.yml`
  and was not addressed by this mission; it is non-blocking but should be tracked
  separately.
- The development branch retains the pre-migration name `syle-autonomous-correction`
  because renaming a remote-backed branch needs its own authorization; this is
  documented, not hidden.
- `raw.githubusercontent.com/.../syle-a/...` paths are not updated automatically
  by a repository rename; README install one-liners now use `.../syla/...`.
- Performance was not re-baselined as part of this mission; the rename and the
  application-24 fix are semantics-preserving for all verified behaviour, and the
  SYLA-006 measurements stand on their own.

## 10. Continuation

SYLA-006 resumes under the canonical identity with its objective queue unchanged:
mutable caller-owned output buffers for foreign calls, then opaque foreign-resource
handles with ownership and cleanup. Repository identity work is complete and
verified; no further remote mutation is authorized by this mission.
