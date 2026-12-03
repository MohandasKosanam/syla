# Syle Execution Model

Verified 2026-12-03 on Windows (`x86_64-pc-windows-msvc`) against the VM, native,
WebAssembly (Node.js `v25.2.1`) and C99 (MSVC `19.44`).

This document is normative for the execution terms Syle uses. It separates forms
of execution that are often conflated, states what each backend actually does,
and lists what is deliberately not implemented.

---

## 1. Terms

| Term | Meaning in Syle | Status |
| --- | --- | --- |
| **Sequential** | Statements run in source order on one thread. | Core semantics on every backend. |
| **Concurrent** | Multiple tasks make progress independently; ordering between them is not guaranteed. | VM and native: real OS threads. WebAssembly: only under the explicit single-threaded profile, which is *not* concurrent. C99: rejected. |
| **Parallel** | Concurrent work that may execute simultaneously on different cores. | VM and native use OS threads, so a host may run them in parallel. Syle guarantees concurrency and safe ownership transfer, not a specific degree of parallelism. |
| **Cooperative** | Tasks yield control explicitly and no task runs while another holds the interpreter. | Not implemented. `Yield` is console output, not a scheduler yield. |
| **Asynchronous** | A computation suspends and resumes without dedicating a thread while suspended. | Not implemented. `await` joins a thread; it does not poll a future. |
| **Event-driven** | A typed event value is dispatched to an explicit handler in queue order. | Supported in-language: typed `choice` events, a queue, and an explicit handler function (application 15). No implicit registration or prose inference. |
| **Reactive** | A derived value is recomputed automatically when a dependency changes. | Deferred. `let` never becomes reactive, and no dependency graph exists. Explicit recomputation is application 16. |

Concurrency permits non-deterministic scheduling. The language contract fixes
*observable* rules (ownership, channel FIFO per producer, join results), not the
interleaving between independent producers.

---

## 2. Task lifecycle (VM and native)

A task is created by `spawn { ... }`:

1. Every captured non-Copy value is **moved** into the task. `Channel` handles and
   Copy values are copied. Capturing a borrowed reference is `E0306`; moving a
   borrowed value is `E0304`.
2. The task function starts on a new OS thread. `spawn` returns `Task<T>` where
   `T` is the returned type.
3. `await task` joins the thread and yields its result. The handle is consumed:
   awaiting the same task twice fails at runtime with
   `Task was already joined`.
4. A failing task (assertion, trap, propagated error) fails the awaiting
   `await`, not silently. An un-awaited task is **detached**: it runs to
   completion and its result is discarded. Syle does not currently enforce
   lexically scoped task groups; do not assume a detached task outlives the
   process.
5. Tasks are not cancellable. There is no cancellation API, so no cancellation
   cleanup guarantee is claimed.

Task creation requires the `Concurrency` capability at runtime when the policy
denies it (`E0403`). Source files that call `spawn` or construct a channel must
declare `Require capability Concurrency.` when the host requires declarations
(see [`SECURITY.md`](SECURITY.md)).

Capture validation is static: moved captures make later use of the same binding
`E0301`, and a function may not return or capture a reference to its own locals.

## 3. Channels

`Channel::new()` creates an **unbounded**, multi-producer/multi-consumer queue.

| Property | Contract |
| --- | --- |
| Element type | `Channel<T>`; `send` requires `T`, `recv` yields `T`. |
| Ordering | FIFO. Messages from one producer are received in send order. The interleaving of different producers is unspecified. |
| Ownership | `send(value)` moves a non-Copy value into the channel. `recv()` returns an owned value. |
| Blocking | `recv()` blocks while the channel is empty. `send` never blocks (unbounded). A receiver can therefore block indefinitely if no producer sends; this is documented, not a deadlock-freedom guarantee. |
| Closure | There is no `close` operation. Because every channel value holds both ends, a channel never reports closure; a consumer must be structured so that the expected number of messages is known. |
| Capacity | Unbounded. Memory grows with queued messages; capacity limits are not enforced. |
| Copies | Copying a `Channel` value creates another handle to the same queue, so passing a channel to several tasks is intentional and safe. |
| Backends | VM and native implement this contract. Under the WebAssembly single-threaded profile the queue is an in-memory buffer: `recv` on an empty channel **traps** instead of blocking. C99 rejects channel operations explicitly. |

The VM and native runtime use `std::sync::mpsc`, which provides the FIFO and
blocking guarantees above.

### 3.1 Not implemented

Bounded channels, `try_send`, `try_recv`, explicit `close`, and backpressure are
not part of the language yet. They are the next channel objective; see
`docs/reviews/SYLA-004-ENGINEERING-REPORT.md` §7.

## 4. Backend execution profiles

| Backend | Sequential | Tasks / channels |
| --- | --- | --- |
| VM (`syle run`, `syle test`) | Yes | Real threads, full contract. |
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
| Channel capacity | unbounded (by design) | host memory exhaustion |
| Task count | OS thread creation limits | spawn failure surfaces from the runtime |
| WebAssembly empty receive | n/a | explicit `unreachable` trap |

There is no garbage collector: ownership and deterministic drops remain the
memory model.

## 7. Event-driven slice (application 15)

Events are ordinary typed values:

```syle
choice Event {
    Received(String, Integer),
    Shipped(Integer),
}

fn apply(event: Event, mutably borrow stock: Stock) -> Boolean { ... }

for each event in events do:
    If apply(Clone event, stock) then: ... End.
End.
```

This is event *dispatch*, not a runtime event loop: the queue is an explicit
`List<Event>`, handler binding is an explicit function call, ordering is list
order, and a rejected event is reported by the handler's `Boolean` result. There
is no hidden registration, no English-to-event inference, and no background
dispatch thread.

## 8. Reactive status

Ordinary bindings are never reactive. `docs/reviews/SYLA-004-ENGINEERING-REPORT.md`
records the deferred design: explicit source/derived cells, a dependency graph
with cycle rejection, deterministic single-threaded propagation, and no hidden
side effects. Until that exists, application 16 shows the supported pattern: a
pure `recompute` function called explicitly.
