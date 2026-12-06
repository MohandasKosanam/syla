# SYLA-004B Engineering Report

> **Identity note (SYLA-IDENTITY-001):** this record predates the SYLA identity migration. Commands, crate names, environment variables and project file names quoted below are the historical `syle` spellings that were actually executed at the time. Current equivalents use `syla` — see `docs/IDENTITY_MIGRATION.md`.

- **Project:** SYLA (`syle` compiler, repository `syle-a`)
- **Workspace:** `C:\Users\mohan\Downloads\syla`
- **Branch:** `syle-autonomous-correction`
- **Canonical source extension:** `.syla` (legacy `.syl` accepted with `W0001`)
- **Report scope:** SYLA-004B execution architecture, source-identity migration, developer tooling, application qualification, GitHub synchronization
- **Status token:** `SYLA_EXECUTION_FOUNDATIONS_VERIFIED` / `SYLA_EXTENSION_MIGRATION_VERIFIED` / `SYLA_GITHUB_PUSH_VERIFIED` (see §11 for the exact push evidence)

## 1. Handover and recovery

Antigravity stopped mid-implementation with uncommitted work for structured task
scopes. Recovery established the actual state instead of trusting reports:

- HEAD was `804c716` (bounded channels), with `4b83053` (extension migration) and
  `1fd6afa` (SYLA-004 baseline) beneath it.
- Twelve modified files plus one untracked test carried the interrupted
  `TaskScope` work: `syle_stdlib`, `syle_vm`, `syle_codegen` (native + WASM),
  `syle_sema`, `syle_safety`, `syle_types`, `syle_lsp`, `syle_cli`.
- The reported failing test was reproduced exactly: 5 of 6
  `structured_concurrency` tests passed, and
  `scope_escape_ownership_and_capability_checks_are_enforced` failed because
  `scope.spawn` did not move a captured non-`Copy` value.

No history was rewritten and no work was discarded.

## 2. Recovered defect: lambda divergence leaked into the enclosing statement

**Symptom.** `syle check` accepted a program that used a list after
`scope.spawn` moved it into a child task, so the expected `E0301` was missing.

**Root cause.** In `syle_safety`, the `ExprKind::Lambda` arm evaluated the body
without isolating control-flow state. A `return` inside the lambda made the body
block `diverged`, and `ExprKind::Block` writes that flag into
`self.diverged`. The flag then leaked into the enclosing statement list, so the
safety analyzer treated everything after `let res = TaskScope::run(...)` as
unreachable and skipped its ownership checks. The capture check itself ran and
did mark `items` as moved; the later use was simply never analyzed.

**Fix.** Save and restore divergence around lambda bodies:

```rust
let prev_diverged = self.diverged;
self.push_scope();
... existing body checks ...
self.pop_scope();
self.diverged = prev_diverged;
```

**Why this is the correct fix.** Ownership analysis was too permissive, not too
strict. The repair restores strictness; it does not weaken `E0301`, allow
use-after-move, clone implicitly, or extend borrow lifetimes. A regression test
covers three cases: the suppressed use-after-move (now reported), a plain closure
whose `return` must not hide a later double move (now reported), and a
borrow-only lambda that must still pass.

## 3. Structured task scopes

`TaskScope::run(body)` and `TaskScope::run_limited(n, body)` implement lexical
task lifetimes:

1. A fresh scope owns a child registry, a token linked to the current token, and
   an optional concurrency limit.
2. The body runs with the scope token installed as the dynamic current token.
3. On body failure the token is cancelled.
4. **The scope closes to new children before teardown**, so a straggler child
   cannot push an orphan after the join loop observes an empty batch.
5. Every registered child is joined in batches until none remain — including
   children the body never awaited.
6. The result is `Err(body error)` if the body failed, otherwise `Err(first child
   error)`, otherwise `Ok(body value)`.

`scope.spawn` moves non-`Copy` captures (`E0301` after the move), rejects
borrowed-reference captures (`E0306`), and enforces both a per-scope slot and the
process-wide `MAX_ACTIVE_TASKS = 1024` slot. `TaskScope` itself cannot be returned
from `TaskScope::run` (`E0306`), so a dead scope cannot be retained.

## 4. Cooperative cancellation

- `CancellationToken::new()`, `.child()`, `.cancel()` (first call only),
  `.is_cancelled()`, `.check()`, `.run(f)`.
- Cancellation propagates parent → child.
- Blocking channel `send`/`recv` register their channel with the current token,
  so cancellation wakes blocked senders and receivers. `send`/`recv` then fail
  with a `Cancelled` message; `*_result` forms return `Err("Cancelled")`.
- Cancellation never terminates a host thread and cannot interrupt CPU-bound
  loops or blocking I/O. There is no deadlock-freedom claim. These limits are
  documented in `docs/EXECUTION_MODEL.md`.

## 5. Channels (Phases B–C, verified during recovery)

`Channel::new()` (unbounded) and `Channel::bounded(n)` (`1..=1_000_000`) provide
FIFO, multi-producer/multi-consumer queues with `send`, `try_send`,
`send_result`, `recv`, `recv_result`, `try_recv`, `close`, `is_closed`, `len`,
`is_empty`, `capacity`. A full bounded queue blocks the sender (real
backpressure); `close` wakes all waiters, keeps queued messages receivable, then
fails further sends and drained receives. Verified by
`bounded_channels` (7/7) on VM, native, WASM single-threaded and C99 rejection.

## 6. Backend boundaries

| Backend | Structured scopes + cancellation | Evidence |
| --- | --- | --- |
| VM | Full contract, real threads | `structured_concurrency`, `execution_model`, apps 13–20 |
| Native (`--target native`) | Full contract, real threads | same tests, native binary output identical to VM |
| WebAssembly | Refused by default (`E0412`); explicit `--execution-profile single-threaded` runs deterministically | `wasm_execution_profile` 6/6, `structured_concurrency` Node execution `1024`,`42` |
| C99 | Emits, then rejects at runtime with `Unsupported builtin in C99 backend: ...` | manual live check + `c99_backend` 3/3 with `SYLE_REQUIRE_CC=1` |

The WASM default refusal is deliberate: before SYLA-004, a concurrent program
built for WASM silently ran sequentially. It now fails unless the restriction is
chosen explicitly.

## 7. Typed events, async and reactive

- **Events (implemented, application 20).** Typed `choice` events, an explicit
  ordered `List<Handler>`, first-rejection-stops-the-chain, ordinary
  `Option<String>` results. No hidden loop, no implicit registration.
- **Async (deferred, documented).** `await` is a join. No executor, suspension
  points, wakeups, or ownership-across-suspension rules exist, so no async API is
  claimed. Section 9 of `docs/EXECUTION_MODEL.md` lists the prerequisites.
- **Reactive (deferred, documented).** No dependency tracking or automatic
  invalidation exists. Application 16 performs explicit pure recomputation and is
  not described as reactive. Section 8 of `docs/EXECUTION_MODEL.md` records the
  design that a real implementation would require.

## 8. Developer tooling

- Completion now offers `Channel::bounded`, `TaskScope::run`,
  `TaskScope::run_limited`, `CancellationToken::new` and `Concurrency::*`.
- Hover on `scope.spawn` works: `spawn` lexes as `KwSpawn`, which the method-name
  locator previously rejected. It now accepts the keyword token as a method name.
- Hover keeps a precise explicit annotation (`Channel<Integer>`) instead of the
  erased inferred element type when the inference left an `Any` slot.
- LSP indexing, diagnostics, hover and completion were exercised on a real
  `.syla` document (`hover_and_completion_cover_scopes_channels_and_cancellation`).

## 9. Applications

Applications 1–16 continue to pass (18 tests). New in SYLA-004B:

| App | Demonstrates | Independent expected result |
| --- | --- | --- |
| 17 `bounded_pipeline` | capacity-2 backpressure, scope join, close idempotence | `45\|produced\|consumed:5`, queue `0`, `false`, `true` |
| 18 `structured_parallel` | nested scopes, join of unawaited children, `run_limited(2)` slot reuse | `2686700` (= 200·201·401/6), `0`, `600` |
| 19 `cancellation_recovery` | sibling failure cancels scope, blocked receiver wakes | `true`, `woke:Cancelled`, `0`, `true` |
| 20 `typed_event_dispatch` | ordered typed handlers, rejection stops chain | `5`, `1`, `-20`, `5`, `ok:added\|rejected:added:over-limit\|ok:removed\|ok:reset\|ok:added\|ok:removed` |

Expected values are derived from the specifications, not copied from program
output. An initial version of app 17 raced two acknowledgements onto one channel;
it was corrected to use separate acknowledgement channels rather than weakening
the assertion.

## 10. Codebase statistics

Line-oriented counting with blanks and comment-only lines removed (`//`, `#`,
`/* */`), over `git ls-files`:

| Measure | Value |
| --- | --- |
| Tracked files | 195 |
| Total tracked lines | 73,682 |
| Code lines (excluding blank + comment) | 66,760 |
| Rust | 62,860 lines / 58,043 code |
| SYLA `.syla` | 4,903 lines / 4,179 code |
| Markdown docs | 3,984 lines / 2,792 code |
| Rust production (`crates/*/src`) | 52,608 lines (2,311 blank, 1,013 comment) |
| Rust integration tests (`crates/*/tests`) | 10,252 lines (906 blank, 587 comment) |
| Files renamed to `.syla` | 51 |
| Largest source file | `crates/syle_codegen/src/wasm_rt.rs` (10,620 lines, embedded WASM runtime) |

Production and test Rust overlap because 16 `src` files contain inline
`#[cfg(test)]` modules; the split above is by directory, not by exact test-line
attribution. The extension migration renamed files; the line growth in this
checkpoint comes from the concurrency runtime, tests, apps and records, not from
renames.

## 11. Verification

| Command | Exit | Result |
| --- | --- | --- |
| `cargo check --workspace --locked` | 0 | clean |
| `cargo clippy --workspace --all-targets --locked -- -D warnings` | 0 | clean (one redundant `clone` in the new LSP test was removed rather than allowed) |
| `SYLE_REQUIRE_CC=1 cargo test --workspace --locked --no-fail-fast` | 0 | **234 passed, 0 failed, 0 ignored** across 53 binaries |
| `cargo build --release --locked --bin syle` | 0 | `target/release/syle.exe` produced |

Logs: `docs/reviews/logs/syla004b-{check,clippy,tests,release}.log`.

Backends exercised live: VM, Rust-mediated native, C99 via MSVC `cl`, and
WebAssembly via Node.js. No test was skipped, filtered, or weakened to obtain
these results.

## 12. Remaining limitations

- Async execution and reactive computation are deferred with documented
  prerequisites; no placeholder API exists.
- Cancellation is cooperative; blocking I/O and CPU loops are not interrupted.
- `Channel<Any>` remains the erased runtime representation; the LSP now prefers
  an explicit annotation for hover, but the checker does not yet reject a payload
  that contradicts a `Channel<T>` annotation.
- Legacy `.syl` acceptance remains with `W0001`/`E0120`; removal conditions are
  recorded in `docs/SOURCE_EXTENSION_MIGRATION.md`.
- `dist/` is a local, untracked build artifact; only tracked sources were
  migrated.
- GitHub Actions results are reported only if observed (see final status).

## 13. GitHub synchronization

Pushed `syle-autonomous-correction` to `origin`
(`https://github.com/MohandasKosanam/syle-a.git`) with a normal non-force push
after the pre-push audit of all 23 outgoing commits (170 files). Local and remote
HEAD are both `571c1e01250c5713e821cc65e34a0ce88573be57`. No `main` merge, tag,
release or settings change was performed.

`ci.yml` triggers only on `main` pushes and PRs to `main`, so the branch push
produced no workflow run; the last observed remote runs are the v1.0.0 release
(`e7c8b19`), all successful. Remote CI is therefore **not** claimed for this
commit range.
