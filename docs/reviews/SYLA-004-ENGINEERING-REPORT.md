# SYLA-004 Engineering Report

> **Identity note (SYLA-IDENTITY-001):** this record predates the SYLA identity migration. Commands, crate names, environment variables and project file names quoted below are the historical `syle` spellings that were actually executed at the time. Current equivalents use `syla` — see `docs/IDENTITY_MIGRATION.md`.

God Mode Phase 4 — Advanced Execution Architecture, Ownership Dataflow,
Structured Concurrency, Async, Events and Reactive Computing.

**Overall status: `SYLA_ADVANCED_EXECUTION_MATURITY_PARTIALLY_VERIFIED`**

The mandatory ownership-dataflow correction, the mandatory WebAssembly profile
correction, the execution-model specification and four new applications are
implemented and verified. Structured task groups, bounded/closeable channels, a
real asynchronous executor and reactive computation are not implemented; they are
documented as deferred with concrete designs rather than presented as working.

---

## 1. Actual initial repository state

- Workspace `C:\Users\mohan\Downloads\syla`; branch `syle-autonomous-correction`;
  HEAD `84d1234`; working tree clean; no staged, unstaged or untracked changes.
- Read SYLA-003 mission state, decisions, report, conformance TSV, the language
  specification, semantics, diagnostics, backend matrix and security document.
- Baseline reproduced: `cargo check --workspace --locked` exit 0; Rust 1.100.1
  (MSVC), Node v25.2.1, MSVC `cl` 19.44 and CPython 3.14.10 were still available.
- The claimed baseline of 178 tests was confirmed by the final SYLA-003 log, not
  assumed from the summary.

## 2. Loop ownership dataflow implementation

`crates/syle_safety` previously rejected any move of an outer non-Copy binding
inside a loop via `loop_vars_stack` (`E0305`), before analyzing the rest of the
body. That check is removed. In its place:

- `check_loop` snapshots the outer scopes at loop entry, pushes a `LoopCtx`, and
  analyzes the body once with ordinary move/borrow state.
- `break` and `continue` record their scope state in the innermost `LoopCtx`;
  `return` and both diverge the current statement list, which is no longer
  analyzed after the divergent statement.
- After the body, every back edge (normal completion unless it diverged, and each
  `continue`) is checked: any outer binding or field that became moved *relative
  to its entry state* produces `E0305` at the move span.
- The post-loop state is the merge of the zero-iteration entry state, the body-end
  state, `continue` states and every `break` state. A value moved on a `break`
  path is therefore `MaybeMoved` after the loop and using it is `E0301`.
- Body-local borrows are released by scope exit and pruned from outer slots before
  merging, so loop-body borrow names do not leak into the following statement.
- Conditional branches now merge only reachable states (an `if` whose `then`
  returns does not contribute its moved state), which is what makes
  `if done { take(x). break. }` sound.

No second ownership analyzer was introduced.

## 3. E0305 correction results

`E0305` now means “moved inside the loop and not restored before the next
iteration”. The code and stability are preserved; the message, span and help now
point at the move and explain how to restore ownership.

Verified positives: unconditional replacement in `For` and `While`, replacement
before `continue`, early `return` inside a loop, nested loops that each discharge
their back edge, partial field replacement, replacement through a generic call,
`?` propagation during replacement, and a zero-iteration loop that leaves the
entry value intact.

Verified negatives: conditional reinitialization on only one branch, move then
`continue`, move then normal body completion, nested-loop move, partial field move
without replacement, using a value moved on a `break` path, and replacing a value
that still has a live borrow (`E0304`).

## 4. Move and reinitialization guarantees

- The old value is consumed normally; the new value is assigned through the normal
  assignment path, which resets whole-value and field move state only when no
  active borrow exists.
- No implicit clone is introduced: `x = f(x)` moves `x` into `f` and reinitializes
  from the result; `Clone x` remains explicit.
- Failure paths are covered by state merging: a mutation or move performed before
  an early `return` or propagated error is not treated as restored after the loop.
- `break` paths merge into post-loop state, so ownership is not silently regained.
- The analysis is a single pass, not a fixed point. A conditional reinitialization
  therefore yields `MaybeMoved` and is rejected. This is conservative and sound for
  the patterns it accepts; complete ownership soundness is not claimed from this
  increment.

## 5. Structured concurrency architecture

Current model (normative in `docs/EXECUTION_MODEL.md`): tasks are thread-backed,
move their non-Copy captures, return `Task<T>`, and are joined with `await`.
Awaiting twice is a runtime error. A task that is never awaited is detached and its
result is discarded. Task creation is capability-gated by `Concurrency` at runtime.

Classification: **IMPLEMENTED_PARTIALLY_VERIFIED**. Task groups, deterministic
scope cleanup, parent-child registration and cooperative cancellation are not
implemented. They require new syntax, IR operations and coordinated runtime work in
both the VM and the generated native runtime; claiming them without that would be
misrepresentation.

## 6. Task lifecycle and cleanup

Verified: creation and capture move rules; execution; result collection; failure
propagation through `await` (assertion failures fail the parent); double-join
error; nested tasks; parallel range aggregation; ownership transfer of sent
values; rejection of captures that borrow a reference (`E0306`); rejection of use
after a capture move (`E0301`).

Not verified/implemented: cancellation, task groups, guaranteed join of detached
tasks at process exit, per-task resource accounting. Scope-exit drops still run for
owned values inside the completing task, and the VM reports deterministic drop
counts.

## 7. Channel and message-passing semantics

Verified contract: `Channel::new()` is an unbounded multi-producer,
multi-consumer FIFO queue; per-producer send order is preserved; `recv` blocks
until a message exists; sending a non-Copy value transfers ownership; copying a
channel handle aliases the same queue; posting a channel into a task does not move
it.

Tested: FIFO per producer under two concurrent producers (interleaving not
asserted), blocking handshake without sleeps, ownership transfer rejection,
multiple consumers receiving distinct values, and channel use across awaited
tasks.

Not implemented: bounded capacity, backpressure, `close`, `try_send`,
`try_recv`, and sender/receiver lifetime APIs. The resource-exhaustion risk of
unbounded queues is documented rather than hidden. No deadlock-freedom claim is
made; `recv` may block indefinitely.

## 8. Async implementation or precise deferral

`await` is `join` on a thread. It does not suspend a computation. No `async`
keyword, future, poll loop, waker or executor was added, because a blocking wrapper
presented as nonblocking would violate the mission.

Deferred design: an async function would lower to a state machine in IR with
explicit suspension points; ownership across suspension would require either
move-only locals at awaits or lifetime-checked borrowed state; a single-threaded
executor with a ready queue and capability-gated host operations would be the
smallest coherent version; cancellation would be a token checked at suspension
points. Classification: **DEFERRED**.

## 9. WebAssembly execution-profile behavior

Previously `syle build --target wasm` emitted a warning and silently ran `spawn`
bodies inline before creating the task value. A warning cannot justify a semantic
change, especially when a program depends on concurrent progress.

Now:

- Concurrent programs (`Spawn`, `Await`, `Channel::new`) are refused with `E0412`
  and no artifact is written.
- `--execution-profile single-threaded` is the explicit opt-in. Semantics: spawn
  runs inline before the task value exists; `await` returns the stored result;
  channels are in-memory FIFO queues; `recv` on an empty channel traps.
- `--execution-profile concurrent` is refused on WASM; the flag is rejected for
  non-WASM targets.
- Sequential WebAssembly is unchanged and requires no flag.
- The empty-receive trap replaced an unchecked read past the queue head.

Verified with real Node.js execution: sequential output, inline task result 5050,
channel message 5050, refusal without the flag, refusal of `concurrent`, and a
non-zero trap for empty receive. Classification:
**IMPLEMENTED_AND_VERIFIED**.

## 10. C99 concurrency support or restrictions

Unchanged and explicit: tasks, channels and `await` are unsupported in the C99
backend and fail at runtime with a named unsupported-feature error. ISO C99 has no
portable threads; adding platform adapters would create a non-portable runtime
dependency not justified by the application set. Sequential C99 remains mandatory
and was executed under `SYLE_REQUIRE_CC=1` in the full gate.

## 11. Event-driven implementation

A bounded vertical slice exists as a language pattern and application 15: a typed
`choice Event`, an explicit handler `apply(event, mutably borrow stock) -> Boolean`,
an explicit ordered `List<Event>` queue, and list-order dispatch. Handler rejection
is observable. There is no hidden registration, no background dispatcher, no
handler removal, no bounded runtime queue and no English-to-event inference.

Classification: **IMPLEMENTED_PARTIALLY_VERIFIED** (executable pattern, not an event
runtime).

## 12. Reactive computation implementation or deferral

No reactive binding was added. Ordinary `let` keeps its existing meaning.
Application 16 demonstrates the supported prerequisite: a pure `recompute` over
explicit source values, called explicitly.

Deferred design: explicit reactive cells (`source` and `derived`), a dependency
graph built from recorded reads, topological deterministic propagation on one
thread, cycle detection at definition/update time, transactional batched updates,
observer subscriptions with explicit disposal, and a rule that derived
computations must be pure. Classification: **DEFERRED**.

## 13. Runtime resource management

Documented actual limits: VM call depth 512, VM step limit 50,000,000 per
invocation, OS thread creation limits for tasks, unbounded channel memory, no GC,
deterministic scope drops. Allocation failure is not converted into a recoverable
language error. No claim is made about recovering from host termination. Task-count
and queue-capacity limits are not implemented (blocked on bounded channels and a
task registry).

## 14. Ownership and concurrency security

- Captures into tasks follow the same move/borrow rules; borrowing a reference
  across a task boundary is `E0306`, moving a borrowed value is `E0304`.
- Channel sends transfer ownership; using a sent value afterwards is `E0301`.
- No mutable aliasing across tasks is possible for owned values without a channel
  or an explicit `Channel`/shared runtime handle; `&mut T` cannot cross a task.
- The loop analysis rejects a replacement while a live borrow exists.
- Remaining limitation: `spawn` task bodies are not modeled as separate lifetimes
  in the type system; the rules are capture-based, and detached tasks are not
  joined automatically.

## 15. Capability propagation

Tasks inherit the parent `RuntimePolicy`; closures, generic calls and handlers run
under the same policy object. Capability checks remain at the operation site, so
a task cannot obtain a capability the policy denies (`E0403`). Static
`Require capability` declarations never grant runtime permission. No sandbox
check was weakened. `PythonHost`, `Ffi` and `Process` remain explicitly
unsandboxed. The check-based model is not an OS sandbox.

## 16. Controlled English syntax improvements

None were added. Concurrency, events and recomputation use the existing English
and concise forms (`spawn`, `await`, `for each`, `If ... then`). Adding new English
execution sentences without a complete grammar, ownership and backend story would
violate the mission; this remains a deferred objective.

## 17. Standard-library changes

No new builtins or signatures were added in this increment. The existing
`Channel::new`, `send`, `recv`, `join`/`await` and `spawn` contracts were verified
and documented normatively in `docs/EXECUTION_MODEL.md` §2–3. The deferred
centralized stdlib metadata objective remains open.

## 18. Developer tooling changes

- `E0305` now reports the move location and a restoration remedy.
- `E0412` reports the WebAssembly profile refusal with the exact opt-in.
- CLI help mentions the wasm execution-profile requirement; `build` parses
  `--execution-profile` and validates its target and value.
- Formatter and LSP were not changed; no new syntax was introduced, so the
  comment-preserving formatter contract still covers the language. LSP
  function-type hover/completion remains deferred.

## 19. IR architecture changes

No new IR instruction was required. Existing `Spawn`, `Await` and `Call` already
represent the runtime operations; the WebAssembly decision is made before emission
from the IR, and the C99 rejection remains at runtime. This is the smallest coherent
extension: absence of a backend scheduler abstraction is a known limitation, not a
silent assumption. Optimization was not changed; task operations are not removed.

## 20. Real application qualification

Four applications were added and executed on the VM and native backend with
independently derived expectations:

| App | Workload | Independent result |
| --- | --- | --- |
| 13 | Two-worker concurrent order pipeline | sorted `2,4,6,8,10,12`, 6 results |
| 14 | Four-task parallel sum of squares 1..1000 | 333833500, equality true |
| 15 | Event-driven inventory with typed events | 4 accepted, quantity 6 |
| 16 | Explicit pricing recomputation | 85.8, 214.5, difference 128.7 |

The application suite is now 16 programs. `applications.rs` has 18 passing tests
(including module-based and dual-form pairs). No unsupported feature was simulated;
application 16 is documented as explicit recomputation, not reactive programming.

## 21. Actual backend execution evidence

- VM: all ownership, execution, WASM-profile-independent and application tests.
- Native: the same positive ownership programs, task/channel programs and
  applications 13–16 were compiled to executables and run.
- WebAssembly: six profile tests and the example-corpus parity test built real
  modules and executed them in Node.js, including the explicit single-threaded
  profile and the empty-receive trap.
- C99: the full suite ran with `SYLE_REQUIRE_CC=1`; sequential programs were
  compiled with MSVC and executed. No C99 concurrency is claimed.

## 22. Exact verification commands and results

| Command | Result |
| --- | --- |
| `cargo check --workspace --locked` | exit 0 (`logs/syla004-check.log`) |
| `cargo clippy --workspace --all-targets --locked -- -D warnings` | exit 0 (`logs/syla004-clippy.log`) |
| `SYLE_REQUIRE_CC=1 cargo test --workspace --locked --no-fail-fast` | exit 0 — **213 passed, 0 failed, 0 ignored** (`logs/syla004-tests.log`) |
| `cargo build --release --locked --bin syle` | exit 0 (`logs/syla004-release.log`) |

Targeted suites: `loop_ownership` 16, `execution_model` 9,
`wasm_execution_profile` 6, `applications` 18, `backend_parity` 5,
`semantic_reliability` 9, `conformance` 10, `ownership_intelligence` 13,
`adversarial_compiler` 13.

## 23. Dependency changes

None. No new third-party crate, no `Cargo.toml` dependency change and no
`Cargo.lock` change. Offline/`--locked` builds remain valid.

## 24. Local checkpoints

- Base: `84d1234` (SYLA-003 final state).
- SYLA-004 checkpoint: recorded in `SYLA-004-MISSION-STATE.md` after the verified
  commit (this report and the state file are committed together; a follow-up
  state-only commit pins the hash).

## 25. Compatibility consequences

- **Behavioral change (intentional):** WebAssembly builds of concurrent programs
  now fail with `E0412` instead of silently running sequentially. Scripts must pass
  `--execution-profile single-threaded` to keep the old deterministic behavior.
- **Relaxation:** `E0305` no longer rejects every move in a loop; previously
  rejected safe programs now compile. No previously accepted program is rejected
  except conditional reinitialization that was already rejected before.
- **No change:** function types, comments, C99 sequential support, capability
  checks, map keys, error codes, CLI command names and file extensions.
- `docs/EXECUTION_MODEL.md` is new and normative.

## 26. Remaining safety limitations

- The loop analysis is flow-sensitive but not a true fixed point; conditional
  reinitialization on all paths is not proven and is rejected.
- Ownership across detached tasks is capture-based; a detached task can outlive the
  statement that created it, and its failure is not observed.
- Channels are unbounded and never close; a receiver can block forever.
- No cancellation or task-group cleanup.
- `await` is not asynchronous; long computations block the awaiting thread.
- WebAssembly concurrency is limited to the explicit single-threaded profile.
- C99 has no concurrency and no runtime ownership checks.
- Capability checks are authorization, not OS containment.
- Events are a pattern over lists, not a runtime event loop; reactive values do not
  exist.

## 27. Deferred objectives

1. Bounded channels with `close`, `try_send`/`try_recv`, backpressure and bounded
   queues (first channel objective).
2. Task groups/scopes with deterministic join and cooperative cancellation.
3. A real async executor with suspension, wakeups and cancellation.
4. Reactive cells, dependency graph, cycle rejection, batching and observers.
5. Runtime event loop with registration/removal, bounded queue and handler errors.
6. LSP function-type hover/completion and execution-aware diagnostics.
7. Shared stdlib signature/capability metadata.
8. New controlled-English execution sentences lowering to identical IR.
9. Cross-style execution application pairs.
10. True WebAssembly concurrency (requires a threaded WASM host design).
11. Direct native backend and self-hosting fixpoint (unchanged deferrals).

## 28. Precise next engineering action

Implement bounded, closeable channels as one vertical slice:

1. Extend `ChannelPair` in `syle_stdlib` to carry capacity, a closed flag and a
   `SyncSender`/`Sender` split; define `Channel::bounded(n)` (n ≥ 1), `close()`,
   `try_recv() -> Option<T>` and send-after-close errors.
2. Mirror the representation in `syle_codegen::native`'s embedded runtime and in
   the WebAssembly in-memory queue (capacity ignored under the deterministic
   profile, documented).
3. Add semantic method types, diagnostics and docs, then tests for full-channel
   blocking, drain-after-close, send-after-close, double close and ordering under
   two producers.
4. Re-run the full gate and checkpoint.

After that, add task groups on top of the same runtime registry so scoped cleanup
and cancellation have a sound owner.
