# SYLA Execution Model

Verified 2026-12-03 on Windows (`x86_64-pc-windows-msvc`) against the VM, native,
WebAssembly (Node.js `v25.2.1`) and C99 (MSVC `19.44`).

This document is normative for the execution terms SYLA uses. It separates forms
of execution that are often conflated, states what each backend actually does,
and lists what is deliberately not implemented.

---

## 1. Terms

| Term | Meaning in SYLA | Status |
| --- | --- | --- |
| **Sequential** | Statements run in source order on one thread. | Core semantics on every backend. |
| **Concurrent** | Multiple tasks make progress independently; ordering between them is not guaranteed. | VM and native: real OS threads. WebAssembly: only under the explicit single-threaded profile, which is *not* concurrent. C99: rejected. |
| **Parallel** | Concurrent work that may execute simultaneously on different cores. | VM and native use OS threads, so a host may run them in parallel. SYLA guarantees concurrency and safe ownership transfer, not a specific degree of parallelism. |
| **Cooperative** | Tasks yield control explicitly and no task runs while another holds the interpreter. | Not implemented. `Yield` is console output, not a scheduler yield. |
| **Asynchronous** | A computation suspends and resumes without dedicating a thread while suspended. | Not implemented. `await` joins a thread; it does not poll a future. |
| **Event-driven** | A typed event value is dispatched to an explicit handler in queue order. | Supported in-language: typed `choice` events, a queue, and an explicit handler function (application 15). No implicit registration or prose inference. |
| **Reactive** | A derived value is recomputed automatically when a dependency changes. | VM only, Integer signals: `reactive::cell`, `reactive::derive`, `reactive::get`, `reactive::set`. Native, C99 and WASM reject reactive calls explicitly. `let` itself never becomes reactive. |

Concurrency permits non-deterministic scheduling. The language contract fixes
*observable* rules (ownership, channel FIFO per producer, join results), not the
interleaving between independent producers.

---

## 2. Task lifecycle (VM and native)

A task is created either by a bare `spawn { ... }` statement or by
`scope.spawn(fn() { ... })` inside a `TaskScope`:

1. Every captured non-Copy value is **moved** into the task. `Channel`,
   `TaskScope` and `CancellationToken` handles and Copy values are copied.
   Capturing a borrowed reference is `E0306`; moving a borrowed value is
   `E0304`; using the binding after the move is `E0301`.
2. The task function starts on a new OS thread. `spawn` returns `Task<T>` where
   `T` is the returned type.
3. `await task` joins the thread and yields its result. The handle is consumed:
   awaiting the same task twice fails at runtime with
   `Task was already joined`.
4. A failing task (assertion, trap, propagated error) fails the awaiting
   `await`, not silently.

A bare `spawn` statement is **detached**: if it is never awaited, it runs to
completion and its result is discarded, and it is not covered by any scope
cleanup. Use a `TaskScope` when a task must not outlive the code that created it.

Task creation requires the `Concurrency` capability at runtime when the policy
denies it (`E0403`). Source files that call `spawn`, construct a channel or use a
task scope must declare `Require capability Concurrency.` when the host requires
declarations (see [`SECURITY.md`](SECURITY.md)). A spawned task inherits the
parent's cancel token and runtime policy; it cannot widen either.

Capture validation is static: moved captures make later use of the same binding
`E0301`, and a function may not return or capture a reference to its own locals.

### 2.1 Structured task scopes

```syla
let outcome = TaskScope::run(fn(scope) {
    let a = scope.spawn(fn() { return 15. }).
    let b = scope.spawn(fn() { return 27. }).
    return (await a) + (await b).
}).
```

| Operation | Contract |
| --- | --- |
| `TaskScope::run(body)` | Runs `body` with a fresh scope. Before returning, **joins every child spawned in the scope, including children the body never awaited**. Returns `Result<T, String>` where `T` is the body result. |
| `TaskScope::run_limited(n, body)` | Same, with at most `n` *concurrently running* children in this scope, `1 <= n <= 1024`. Exceeding the limit makes `spawn` fail explicitly; completed children release their slot. An out-of-range `n` returns `Err` without running the body. |
| `scope.spawn(f) -> Task<T>` | Starts a child bound to the scope. Spawning after teardown has begun fails with `TaskScope expired`. |
| `scope.cancel() -> Boolean` | Requests cooperative cancellation of the scope token; returns `true` only on the first request. |
| `scope.token() -> CancellationToken` | The scope's token, e.g. to pass to helpers. |
| `scope.active_tasks() -> Integer` | Children currently holdings a slot in this scope. |
| Scope value | `TaskScope` cannot be returned from `TaskScope::run` (`E0306`); it is a scope-bound handle, not a first-class value to store. |

Failure policy: the first failing child (or a failing body) records the first
error, cancels the scope token, and the scope still joins all children before
returning. If the body itself failed, its error is returned; otherwise a child
error is returned. A scope therefore never returns successfully while a child it
joined failed, and no child outlives `TaskScope::run`.

### 2.2 Cooperative cancellation

`CancellationToken::new()` creates a root token. `token.child()` creates a linked
child that is cancelled when an ancestor is cancelled. `token.cancel()` returns
`false` if the token was already cancelled and propagates to linked children.
`token.is_cancelled()` observes the flag, `token.check()` yields
`Result<Unit, String>` (`Err("Cancelled")` when set), and `token.run(f)` makes
`f` the current token for the dynamic extent of the call.

`Concurrency::is_cancelled()` and `Concurrency::check_cancelled()` observe the
current task's token. Cancellation is **cooperative**: a task observes it at
explicit check points and at blocking channel operations. It never stops an
arbitrary host thread, cannot interrupt a CPU-bound loop or blocking I/O call,
and makes no deadlock-freedom claim. Programs must poll long-running work.

Blocking channel operations are cancellation points: a sender blocked on a full
channel or a receiver blocked on an empty channel wakes when the current token
is cancelled. `send`/`recv` then fail with a `Cancelled` message, and
`send_result`/`recv_result` return `Err("Cancelled")`. Callers that must
distinguish cancellation from a closed channel use the `_result` forms.

## 3. Channels

`Channel::new()` creates an **unbounded** queue; `Channel::bounded(n)` creates a
queue with capacity `n` (`1 <= n <= 1_000_000`, otherwise construction fails).
Both are multi-producer/multi-consumer.

| Property | Contract |
| --- | --- |
| Element type | `Channel<T>`; `send` requires `T`, `recv` yields `T`. |
| Ordering | FIFO. Messages from one producer are received in send order. The interleaving of different producers is unspecified. |
| Ownership | `send(value)` moves a non-Copy value into the channel. `recv()` returns an owned value. |
| `send` | Blocks while a bounded channel is full; returns `Unit` or a runtime error. Never drops a message. |
| `try_send(value)` | Non-blocking. `Ok(Unit)` when queued, `Err("Channel full")`, `Err("Channel closed")`. |
| `send_result(value)` | `Result<Unit, String>`; blocking form whose failure is a value (`"Cancelled"`, `"Channel closed"`). |
| `recv` | Blocks while empty. Fails when the channel is closed and drained. |
| `recv_result()` | `Result<T, String>`; same contract with a value-shaped error. |
| `try_recv()` | `Result<Option<T>, String>`: `Ok(Some(v))` when a message was available, `Ok(None)` when empty, `Err("Channel closed")`. |
| `close()` | Marks the channel closed and wakes all waiters; returns `true` only on the first call. Send fails afterwards; queued messages remain receivable, then `recv` fails. |
| `is_closed()`, `len()`, `is_empty()`, `capacity()` | Observers; `capacity()` is `None` for unbounded channels. |
| Copies | Copying a `Channel` value creates another handle to the same queue, so passing a channel to several tasks is intentional and safe. |
| Backends | VM and native implement this contract with real threads. Under the WebAssembly single-threaded profile channels are in-memory FIFO queues: `recv` on an empty channel **traps** instead of blocking, and blocking/backpressure cannot be observed, so concurrent programs are refused there. C99 rejects channel operations explicitly. |

Because a bounded `send` blocks, a full channel provides backpressure: the
producer cannot run ahead of the consumer. Blocking rules out a claim of
deadlock freedom; a program that never drains a full channel blocks forever.

## 4. Backend execution profiles

| Backend | Sequential | Tasks / channels |
| --- | --- | --- |
| VM (`syla run`, `syla test`) | Yes | Real threads, full contract. |
| Native (`--target native`) | Yes | Real threads, full contract. |
| WebAssembly (`--target wasm`) | Yes | Refused by default with `E0412`. The deterministic **single-threaded profile** is selected explicitly with `--execution-profile single-threaded`: spawn bodies run inline before the task value exists, `await` returns the stored result, channels are in-memory FIFO queues, and an empty `recv` traps. This profile makes no concurrency claim. |
| C99 (`--target native-c`) | Yes | Rejected at runtime with an explicit unsupported-feature error; sequential C99 remains fully supported. |

A build warning is never used as a substitute for changing program behavior:
before this rule, `--target wasm` silently ran concurrent programs sequentially.
It now refuses them unless the restriction is chosen deliberately.

## 5. Capability propagation

- A spawned task inherits the runtime policy of its parent. A task cannot grant
  itself a capability.
- Capability checks happen at the operation site (`fs`, `net`, process, FFI,
  Python host, time, concurrency), so a closure or task body that performs a
  denied operation fails with `E0403`.
- Static source declarations (`Require capability ...`) are separate from runtime
  authorization. Declaring a capability never grants it.
- Event handlers and reactive observers are ordinary functions and inherit the
  same policy; no execution form bypasses `RuntimePolicy::check`.
- This is an authorization model, not an operating-system sandbox. `PythonHost`,
  `Ffi` and `Process` remain explicitly unsandboxed.

## 6. Resource limits

| Resource | Limit | Failure |
| --- | --- | --- |
| Call depth (VM) | 512 frames | `Stack overflow calling ...` |
| VM instruction steps per function invocation | 50,000,000 | `Execution step limit exceeded` |
| Bounded channel capacity | 1,000,000 messages per channel | `Channel::bounded` fails above the limit |
| Unbounded channel capacity | unbounded (by design) | host memory exhaustion |
| Active tasks (process-wide) | 1,024 | spawn fails with a resource-limit error |
| Children per scope (`run_limited`) | caller-chosen, 1–1,024 concurrently running | `spawn` returns a scope limit error |
| WebAssembly empty receive | n/a | explicit `unreachable` trap |

There is no garbage collector: ownership and deterministic drops remain the
memory model.

## 7. Typed event dispatch (applications 15 and 20)

Events are ordinary typed values, dispatched by an explicit ordered handler list:

```syla
choice Event { Added(Integer), Removed(Integer), Reset }
choice Handler { Guard, Apply, Audit }

let handlers = [Handler::Guard, Handler::Apply, Handler::Audit].
for each event in queue do:
    let mut rejection = None.
    for each handler in handlers do:
        If rejection.is_none() then:
            rejection = dispatch(Clone handler, event, ledger).
        End.
    End.
End.
```

This is event *dispatch*, not a runtime event loop: the queue is an explicit
`List<Event>`, registration is the explicit `handlers` list, ordering is list
order, the first rejection stops that event's chain, and the outcome is an
ordinary `Option<String>` value. There is no hidden registration, no
English-to-event inference, and no background dispatch thread. Application 20
exercises the full pattern; application 15 is the single-handler form.

## 8. Reactive status

Not implemented, and deliberately so. Ordinary bindings are never reactive, and
`docs/reviews/SYLA-004-ENGINEERING-REPORT.md` records the design that would be
required: explicit source/derived cells, a dependency graph built from actual
reads, cycle rejection, deterministic single-threaded propagation, and no hidden
side effects. Until that exists, application 16 shows the supported pattern: a
pure `recompute` function called explicitly, with the same results a reactive
system would produce but no automatic invalidation.

Calling manual recomputation "reactive" would be false; this document does not.

## 9. Asynchronous execution status

Not implemented. `await` is a thread **join**; it does not suspend and resume a
computation, and there is no executor, task queue or wakeup mechanism. Genuine
async execution requires, at minimum:

1. an executor with a run queue and a park/unpark protocol;
2. suspension points that preserve evaluation state (state machine lowering or
   stackful continuations) in the VM, and an equivalent in native codegen;
3. ownership rules across suspension points, so a captured value cannot be
   observed by two resumptions after a move;
4. cancellation integrated with suspension rather than only with channel waits;
5. a documented policy for the WASM single-threaded profile and C99.

None of those can be faked by wrapping a blocking call, so no async API is
exposed. Structured scopes plus cooperative cancellation cover the practical
"wait for children, then stop them" cases without that machinery.

## 10. Reactive signals (VM vertical slice)

A reactive signal is a runtime-managed node in the VM's dependency graph. The
initial slice is deliberately narrow and genuinely automatic:

```syla
Let mutable counter be reactive::cell(10).
Let doubled be reactive::derive(counter, |x| x * 2).
Yield reactive::get(doubled).            // 20
reactive::set(Mutably borrow counter, 7).
Yield reactive::get(doubled).            // 14, with no explicit refresh
```

- **Typed inputs.** A signal has type `Signal<T>`; the slice constructs
  `Signal<Integer>` and derivations are `(Integer) -> Integer`. There is no
  `Any`-typed reactive escape hatch.
- **Dependency registration.** `derive` records the source node as a dependency
  and itself as a dependent of that source.
- **Invalidation and recomputation.** `set` marks every transitive dependent
  dirty; the next `get` evaluates dirty nodes before returning. There is no
  `refresh`/`poll` call in the API.
- **Deterministic propagation.** Invalidation is a breadth-first walk over the
  dependent list in insertion order; evaluation is depth-first over the recorded
  dependency order. Two runs with the same updates produce the same values.
- **Cycles.** Public construction only adds edges to already-created nodes, so
  the graph is a DAG by construction. `reactive_get` additionally refuses to
  re-enter a node whose `evaluating` flag is set, and depth is bounded at 512.
- **Error propagation.** A failing derivation returns the VM error to the
  `get`/`derive` call that triggered evaluation; it is never converted into a
  placeholder value.
- **Lifetimes.** Nodes live for the VM session; there is no explicit free and no
  automatic release. A `Signal` can be cloned only through an explicit `Clone`
  (shared identity), and it cannot be captured by `spawn` (`E0308`), because
  cross-task evaluation would have no deterministic propagation order.
- **Backends.** Native, C99 and WASM have no reactive runtime: calls reach an
  unknown-builtin trap/error rather than returning a fabricated value. The tests
  assert that native execution fails.

Dynamic dependencies (a derivation whose dependency set changes between
computations) are not supported: the slice registers a fixed dependency list at
`derive` time. Non-Integer signals and reactive interaction with channels/tasks
are deferred with the backend limitation above stated explicitly.

## 11. Shared execution metadata and tooling

The execution API is registered once in `syla_sema` (`add_fn` / `add_generic_fn`
for `Channel`, `TaskScope`, `CancellationToken` and `Concurrency::*`), and the
type checker, safety analyzer, VM, native runtime, WASM runtime and LSP all
consume that registry or mirror it deliberately:

- `syla_sema` owns call signatures, parameter ownership modes and required
  capabilities.
- `syla_safety` owns capture and escape rules (`E0301`, `E0304`, `E0306`).
- `syla_vm`, `syla_codegen` (native) and `syla_codegen/src/wasm_rt.rs` implement
  the runtime contracts above; C99 rejects unsupported operations explicitly.
- `syla_lsp` exposes the same methods for member completion and hover, including
  the keyword-named `scope.spawn`, and indexes `.syla` documents.
