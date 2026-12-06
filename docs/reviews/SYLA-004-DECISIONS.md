# SYLA-004 Decision Log

> **Identity note (SYLA-IDENTITY-001):** this record predates the SYLA identity migration. Commands, crate names, environment variables and project file names quoted below are the historical `syle` spellings that were actually executed at the time. Current equivalents use `syla` — see `docs/IDENTITY_MIGRATION.md`.

Format: requirement → alternatives → decision → evidence.

## D1 — Back-edge ownership check instead of eager loop rejection

**Requirement.** Phase 1 must accept move-then-reinitialize in loops without
removing safety.

**Alternatives.** 1. Keep the `loop_vars_stack` rejection (no progress).
2. Remove the check (unsound: a second iteration uses a moved value).
3. Analyze the body with normal move state, record `break`/`continue` exit states,
   then require every back edge to leave outer bindings owned.

**Decision.** Option 3. `E0305` now means “moved inside the loop and not restored
on a continuing path”. A move already in effect at loop entry is not reported.
Zero-iteration entry, normal body completion, `continue` and `break` states are
merged into the post-loop state, so a value moved on a `break` path is `E0301`
when used afterwards. The analysis is a single sound pass rather than a full
fixed point: conditional reinitialization therefore merges to `MaybeMoved` and is
rejected (`E0305`), which is conservative but never accepts a use-after-move.

**Evidence.** `crates/syle_cli/tests/loop_ownership.rs` (16 tests: unconditional,
while, conditional, continue, break+dead, break+used, early return, nested,
partial field, generic call, `?` propagation, live borrow, zero iterations).
`conformance.rs` and `ownership_intelligence.rs` keep their original `E0305`
expectations.

## D2 — Refuse WebAssembly concurrency instead of warning

**Requirement.** Phase 6: a warning is not enough when behaviour changes.

**Alternatives.** A. Implement threads in WASM: no shared-memory/thread runtime
exists. B. Make the deterministic inline profile selectable. C. Reject.

**Decision.** B + C. `--target wasm|wat` refuses `spawn`, `await` and channel
construction with `E0412` and writes no artifact. Passing
`--execution-profile single-threaded` selects the documented deterministic profile
(inline spawn, stored task result, in-memory FIFO channel, empty `recv` traps).
`--execution-profile concurrent` is refused on WASM; the flag is rejected for
non-WASM targets. The empty-receive trap replaced an out-of-bounds read of stale
linear memory.

**Evidence.** `wasm_execution_profile.rs` (6 tests, Node.js execution),
`semantic_reliability::wasm_build_rejects_tasks_unless_the_single_threaded_profile_is_selected`.

## D3 — Sequential execution is the only C99 concurrency story for now

ISO C99 has no portable threads. The existing explicit runtime rejection is kept;
platform adapters would be a new, non-portable runtime dependency and are not
justified by the current application set. Sequential C99 remains fully verified.

## D4 — `await` joins a thread; there is no hidden future

**Requirement.** Phase 5 forbids shipping blocking wrappers as asynchrony.

**Decision.** `await task` is `join`: it blocks the awaiting thread until the task
finishes and propagates its result or failure. It is not a suspension point, so
borrows do not cross an async boundary because no such boundary exists. A real
async executor (polling, wakeups, cancellation, suspension lifetimes) is deferred
with the design recorded in report §8 rather than faked.

## D5 — Detached tasks are explicit runtime behaviour, not structured scopes

An un-awaited task runs to completion; awaiting twice is an error. Full structured
concurrency (task groups, cancellation, deterministic scope cleanup) needs new
syntax and IR operations plus coordinated VM/native runtimes. That work is
deferred; the current contract is documented in `docs/EXECUTION_MODEL.md` and
tested (`execution_model.rs`), so users are not told they have scoped tasks.

## D6 — Channels stay unbounded in this increment

Bounded capacity, `close`, `try_send`/`try_recv` and backpressure require a new
runtime channel representation in both the VM and the generated native runtime,
plus WASM and sema changes. The resource risk is documented explicitly
(unbounded growth, `recv` may block forever) rather than papered over. This is the
first pending channel objective.

## D7 — Events are a typed language pattern, not a new runtime

`choice` events + an explicit handler + an ordered `List<Event>` queue give
genuine event dispatch with no hidden registration and no prose inference. A
runtime event loop, handler removal and bounded queues are deferred until an
application requires them.

## D8 — Reactive computation is deferred, ordinary `let` stays non-reactive

**Decision.** No reactive binding is introduced. The prerequisite is a pure
recompute function over explicit sources, demonstrated by application 16. The
deferred design (explicit cells, dependency graph, deterministic propagation,
cycle rejection, no hidden effects, no implicit concurrency) is recorded in the
report. Implementing a partial reactive system without cycle/error semantics would
be worse than not implementing it.

## D9 — No new third-party dependencies

Everything is implemented with the standard library already in use. The lockfile
is unchanged.

## D10 — Documentation is normative for execution terms

`docs/EXECUTION_MODEL.md` defines sequential, concurrent, parallel, cooperative,
asynchronous, event-driven and reactive, the task and channel contracts, the
backend profile matrix, capability propagation and actual resource limits. Code
and tests are expected to match it.
