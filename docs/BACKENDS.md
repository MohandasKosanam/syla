# SYLA Backend Support Matrix

Verified 2026-12-13 on Windows (`x86_64-pc-windows-msvc`):

- VM: `syla run` / `syla test` (`syla_vm`).
- Native: `syla build --target native` (generated Rust compiled by host `rustc 1.100.1`).
- WASM: `syla build --target wasm` executed in Node.js `v25.2.1` with the `env` host imports.
- C99: `syla build --target native-c` compiled by MSVC `19.44.35230` (VS 2022 14.44.35207) and executed.
- x64: `syla build --target x64` emits PE32+/ELF64/COFF directly; the Windows
  PE32+ file is executed and compared with the VM for the verified subset.
- Bytecode: `syla build --target bytecode` writes `.sylabc`, validated before
  execution by `syla run` / `syla test`.

Legend: **E** = executed and compared against an independently expected result,
**S** = structurally generated and inspected only, **—** = not supported (fails explicitly).

| Feature | VM | Native | WASM | C99 | Evidence |
| --- | :--: | :--: | :--: | :--: | --- |
| Integer arithmetic, wrapping, traps | E | E | E | E | `semantic_edge_cases::numeric_boundary_semantics_parity`, `numeric_traps_fail_across_all_backends` |
| Float arithmetic, `fmod`, `pow`, division-by-zero trap | E | E | E | E | `numeric_traps_fail_across_all_backends`, `backend_parity::differential_parity_numeric_semantics_and_division_by_zero` |
| `Float -> Integer` / `Integer -> Character` validation | E | E | E | E | trap tests above (NaN, ±inf, U+D800, U+110000, negative) |
| Structural equality (list/tuple/set/map/record/choice) | E | E | E | E | `deep_equality_collections_and_ordering_parity` |
| `Character` ordering, Unicode text storage | E | E | E | E | same test; `examples/apps/dual/text_stats_*` |
| Sets: `insert`/`contains`/`remove`/`len`/`to_list` | E | E | E | E | `deep_equality_collections_and_ordering_parity` |
| Maps: sorted `keys`/`values`/`entries`, `contains_key`, `get`, `insert`, `remove` | E | E | E | E | same test, `conformance/spec_suite.syla`, app 10 on all four backends |
| Function types `(T) -> U`, closures, higher-order calls | E | E | E | E | `semantic_reliability::function_typed_parameters_accept_closures_on_vm_and_native`, `c99_backend_executes_application_programs_with_vm_parity`, app 10 |
| `collections::sort`, `List.sort`, `List.reverse` | E | E | E | E | `spec_suite`, app 10 C99/VM parity |
| Match guards, block arms, destructuring | E | E | E | E | `match_guard_scoping_and_punctuation_free_match_parity`, `conformance/spec_suite.syla` |
| `match ... with` (punctuation-free) | E | E | E | E | `match_guard_scoping_and_punctuation_free_match_parity` |
| Traits, default methods, bounded generics | E | E | E | E | `spec_suite`, `c99_backend_executes_traits_combinators_tuples_and_paths_matching_vm`, application 7 |
| Lists/tuples: `map`/`filter`/`fold`/`find`/`any`/`all`/`zip`/`enumerate`/`slice` | E | E | E | E | `spec_suite`, `c99_backend_executes_...`, applications 3/7 |
| `text::split_once`, `text::split/lines/trim/pad_left/chars`, `path::*` | E | E | E | E | `spec_suite`, application 4, dual text statistics |
| `String` methods: codepoint `len`, Unicode `trim`, `contains`/`starts_with`/`ends_with`/`repeat`, ASCII `upper`/`lower` | E | E | E | E | app 10 C99/VM parity; C99 rejects non-ASCII `upper`/`lower` explicitly instead of using byte-wise case mapping |
| `Option`/`Result` combinators and `?` propagation | E | E | E | E | `spec_suite`, examples 01-12 |
| Records and choices (`Define record/choice`, `impl`) | E | E | E | E | applications 2/6/7, `spec_suite` |
| Multi-module programs (`Use module`) | E | E | E | E | application 6 (native + VM), `module_system` tests |
| `Json`: `stringify`/`parse` | E | E | E | E | application 5, `spec_suite` |
| Filesystem `fs::*` with capabilities | E | E | S | S | application 8 (VM + native); WASM/C99 intentionally have no host filesystem imports |
| Console output (`Yield`) | E | E | E | E | every parity test |
| Console input (`sys::read_line`, `sys::read_line_opt`) | E | E | E | E | `console_io::eof_loop_parity_across_backends` with EOF on all four |
| `spawn` / `await` / `Channel` | E (threads) | E (threads) | E (explicit single-threaded profile only) | E (OS threads) | VM/native use real `std::thread` (`execution_model` tests). WASM refuses these programs with `E0412` unless `--execution-profile single-threaded` is passed (`wasm_execution_profile`). C99 emits a thread runtime (`c99_genuine_os_threads_lockstep_ping_pong_and_cancellation_wakeup`) |
| `async fn`, `async { ... }`, `await`, `Future<T>`, `FutureExecutor`, `Waker`, suspension/resumption | E | E | E (single-threaded profile) | E | `async_executor::interleaved_cooperative_suspension_and_async_channels_four_backend_parity` runs one program on VM, native, C99 and WASM and compares outputs; `m4_cross_backend::c99_emitted_source_compiles_with_zero_warnings_and_full_m4_parity` |
| `TaskScope` structured joins, child-failure cancellation, run limit | E | E | E (single-threaded profile) | E | `structured_concurrency::task_scope_joins_unawaited_children_and_nested_scopes_before_exit`, `child_failure_cancels_siblings_wakes_blocked_channels_and_joins_cleanly`, `wasm_and_c99_profile_boundaries_for_scopes_and_cancellation`; `m4_cross_backend::c99_task_scope_run_limited_and_child_error_propagation_parity` |
| Bounded channels: backpressure, close/drain, async send/receive | E | E | E | E | `bounded_channels` (7 tests), `async_executor` channel interleaving |
| Generic `Signal<T>` reactive values: automatic recomputation, dependency chains, cycle rejection, disposal | E | E | E | E | `reactive::derived_value_recomputes_without_explicit_refresh`, `signal_capture_in_spawn_is_rejected`, `generic_dynamic_signals_diamond_rewire_and_four_backend_parity` |
| `py::eval_json` / `py::call` | E | S | — | — | `ffi_and_packages` executes CPython 3.14.10; native emits the same bridge source |
| C-ABI `Extern "C"` FFI (Integer/Float/Boolean/Text) | E | E | — | — | `ffi_and_packages::c_abi_dynamic_ffi_works_across_vm_and_native_and_enforces_capability`; `interop_applications::c_numerical_library_application_qualifies_on_vm_and_native` calls a real C shared library built with the host compiler |
| Foreign signature validation (`E0413`–`E0415`) | E | E | E (static) | E (static) | `ffi_contract` rejects unsupported ABI types, non-`C` ABIs and unconfined library paths before any backend runs |
| Channel element-type enforcement | E | E | E (static) | E (static) | `channel_typing` (mixed inferred payloads, annotations, nested and generic channel types) plus application 21 |
| Host-callable WASM exports (scalar ABI) | — | — | E | — | `interop_applications::javascript_host_invokes_scalar_wasm_exports` loads the module in Node.js and compares six export results with independently derived values |
| Runtime trap / assert failure exits non-zero | E | E | E | E | `backend_parity::differential_parity_runtime_trap_fails_across_all_backends` |

## Intentional backend boundaries

- **WASM** has no filesystem, process, network or Python host imports. Programs
  that call those host operations fail explicitly rather than silently no-op.
  Console input is the single optional import and is capability-gated.
  **WASM has no threads:** concurrent programs are refused with `E0412` unless
  the programmer explicitly selects `--execution-profile single-threaded`. Under
  that profile `spawn` executes its body inline and yields an already-completed
  task, channels are in-memory queues, and an empty `recv` traps. Results are
  deterministic but not parallel; code that depends on true overlap must run on
  the VM or native backend.
- **C99** compiles a self-contained program: no FFI. Tasks, channels, async and
  reactive programs are supported through the emitted C runtime, which uses OS
  threads where the program needs real overlap.
  Closures and function values are supported by the emitted runtime, as are sets,
  maps with `get`/`insert`/`entries` and `collections::sort` (stable, ascending),
  all following the VM’s semantics. String `len`, `trim`, `contains`,
  `starts_with`, `ends_with` and `repeat` operate on UTF-8, exactly like the VM;
  `upper`/`lower` are ASCII-only and **fail explicitly** for non-ASCII text
  rather than silently computing a different case mapping.
- **Native** lowers to standalone Rust and therefore inherits `rustc` availability;
  it supports the widest host surface (filesystem, Python, C ABI, concurrency).
## Direct x64 and bytecode backends

Both are narrower than the matrix above, and both fail explicitly outside their
subset; neither falls back to another backend.

- **x64** (`crates/syla_codegen/src/x64.rs`) emits PE32+ executables, ELF64 and
  COFF objects from verified IR. The verified subset is `Integer`, `Boolean`,
  `String` literals, `len` on strings, direct named calls, arithmetic,
  comparison, branches and `Yield` of those values; the emitted PE32+ file is
  executed on Windows and compared with the VM. Floats, `Character`, lists,
  maps, tuples, records, choices, closures, dynamic calls, extern FFI,
  non-console capabilities and `Spawn`/`Await` are rejected with
  `unsupported construct in x64 backend: ...` before any bytes are written.
- **Bytecode** (`crates/syla_vm/src/bytecode.rs`) writes `.sylabc`, which is
  validated (version, flags, counts, register bounds, constant references)
  before execution; corrupt containers are rejected with a diagnostic instead
  of being run. `syla run file.sylabc` (or `syla file.sylabc` directly)
  executes the validated module.
- **Self-hosted backends** (`selfhost/syla0/compiler.syla --target wat|wasm|bytecode`)
  cover the corpus programs (`selfhost/syla0/corpus/m5_core_parity`) and reject
  unsupported constructs with `E0910` instead of emitting approximations.

## Native compilation and the host toolchain

The native backend lowers IR to standalone Rust and invokes `rustc`. The
self-hosted compiler produces a 3.95 MB Rust file with functions up to 4,594
lines; optimizing that file needs a large stack, so the backend sets
`RUST_MIN_STACK=268435456` for the `rustc` child when the caller has not set it.
Without it, `rustc 1.100.1` fails with
`thread 'thin-LTO module ...' has overflowed its stack` on Windows.

## Reproducing the matrix

```bash
# Full gate (requires a C compiler for the C99 execution rows)
SYLA_REQUIRE_CC=1 cargo test --workspace --locked --no-fail-fast

# Focused evidence
SYLA_REQUIRE_CC=1 cargo test --locked -p syla_cli --test semantic_edge_cases
SYLA_REQUIRE_CC=1 cargo test --locked -p syla_cli --test console_io
SYLA_REQUIRE_CC=1 cargo test --locked -p syla_cli --test applications
SYLA_REQUIRE_CC=1 cargo test --locked -p syla_cli --test backend_parity
SYLA_REQUIRE_CC=1 cargo test --locked -p syla_cli --test channel_typing
SYLA_REQUIRE_CC=1 cargo test --locked -p syla_cli --test ffi_contract
SYLA_REQUIRE_CC=1 cargo test --locked -p syla_cli --test interop_applications
SYLA_REQUIRE_CC=1 cargo test --locked -p syla_cli --test package_resolution
SYLA_REQUIRE_CC=1 cargo test --locked -p syla_cli --test async_executor
SYLA_REQUIRE_CC=1 cargo test --locked -p syla_cli --test m4_cross_backend
SYLA_REQUIRE_CC=1 cargo test --locked -p syla_cli --test reactive
SYLA_REQUIRE_CC=1 cargo test --locked -p syla_cli --test structured_concurrency
SYLA_REQUIRE_CC=1 cargo test --locked -p syla_cli --test x64_and_bytecode
```

`interop_applications` prints an explicit `SKIPPED` line and returns if the host
C compiler or Node.js is genuinely absent; that is recorded as an unavailable
check, not as a pass.
