# Syle Backend Support Matrix

Verified 2026-12-03 on Windows (`x86_64-pc-windows-msvc`):

- VM: `syle run` / `syle test` (`syle_vm`).
- Native: `syle build --target native` (generated Rust compiled by host `rustc 1.100.1`).
- WASM: `syle build --target wasm` executed in Node.js `v25.2.1` with the `env` host imports.
- C99: `syle build --target native-c` compiled by MSVC `19.44.35230` (VS 2022 14.44.35207) and executed.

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
| `spawn` / `await` / `Channel` | E (threads) | E (threads) | E (explicit single-threaded profile only) | — | VM/native use real `std::thread` (`execution_model` tests). WASM refuses these programs with `E0412` unless `--execution-profile single-threaded` is passed, in which case bodies run inline and empty receives trap (`wasm_execution_profile`). C99 fails at runtime with "Unsupported builtin in C99 backend" |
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
- **C99** has no task or channel runtime; such programs exit non-zero with an
  explicit "Unsupported builtin" error instead of emulating concurrency.
- **C99** compiles a self-contained program: no FFI, tasks or channels.
  Closures and function values are supported by the emitted runtime, as are sets,
  maps with `get`/`insert`/`entries` and `collections::sort` (stable, ascending),
  all following the VM’s semantics. String `len`, `trim`, `contains`,
  `starts_with`, `ends_with` and `repeat` operate on UTF-8, exactly like the VM;
  `upper`/`lower` are ASCII-only and **fail explicitly** for non-ASCII text
  rather than silently computing a different case mapping.
- **Native** lowers to standalone Rust and therefore inherits `rustc` availability;
  it supports the widest host surface (filesystem, Python, C ABI, concurrency).
- Direct machine-code generation (Cranelift or a hand-written x86-64 emitter) is
  **not** part of this matrix. The existing native backend continues to go through
  generated Rust, and the C99 backend through a host C compiler; both are verified
  by execution, so replacing them is not currently justified by a measured
  correctness or capability gain.

## Reproducing the matrix

```bash
# Full gate (requires a C compiler for the C99 execution rows)
SYLE_REQUIRE_CC=1 cargo test --workspace --locked --no-fail-fast

# Focused evidence
SYLE_REQUIRE_CC=1 cargo test --locked -p syle_cli --test semantic_edge_cases
SYLE_REQUIRE_CC=1 cargo test --locked -p syle_cli --test console_io
SYLE_REQUIRE_CC=1 cargo test --locked -p syle_cli --test applications
SYLE_REQUIRE_CC=1 cargo test --locked -p syle_cli --test backend_parity
SYLE_REQUIRE_CC=1 cargo test --locked -p syle_cli --test channel_typing
SYLE_REQUIRE_CC=1 cargo test --locked -p syle_cli --test ffi_contract
SYLE_REQUIRE_CC=1 cargo test --locked -p syle_cli --test interop_applications
SYLE_REQUIRE_CC=1 cargo test --locked -p syle_cli --test package_resolution
```

`interop_applications` prints an explicit `SKIPPED` line and returns if the host
C compiler or Node.js is genuinely absent; that is recorded as an unavailable
check, not as a pass.
