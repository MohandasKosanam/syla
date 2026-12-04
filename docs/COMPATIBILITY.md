# Syle Compatibility, Edition & Stability Policy

## 1. Edition 2026 & Version Interpretation

The workspace package version `1.0.0 (Edition 2026)` and published git tag `v1.0.0` are preserved. Because some toolchain components remain under active hardening, this document defines explicit stability tiers grounded in current test evidence.

| Component / Surface | Maturity Tier | Evidence & Notes |
| --- | --- | --- |
| Lexer, Multi-Dialect Parser (`E0105`/`E0107`), Core Expressions | **Stable (Edition 2026)** | Verified across unit tests, conformance suite, and 2,400+ fuzz inputs |
| Static Type Inference, `Record`, `Choice`, `List`, `Map`, `Set<T>`, `Option`/`Result`/`?`, Traits & Bounded Generics | **Stable (Edition 2026)** | Verified across `syle_sema` (`E0222`–`E0226`), `conformance`, and VM/Native/WASM parity |
| `Channel<T>` element-type integrity (`send`/`recv`/`recv_result`/`try_recv`) | **Stable (Edition 2026)** | Constructors are generic in `T`; the first send or an annotation fixes the element type and later payloads are checked (`E0202`). Verified by `channel_typing` and application 21. Runtime representations stay erased by design |
| Destructuring, Match Guards, Collection/Option/Result Combinators & `std::path` | **Stable (Edition 2026)** | Verified end-to-end across `conformance` and multi-backend parity (`node` WASM, Native, VM) |
| Modules, `public`/`private` Visibility (`E0225`), Aliases (`alias::sym`) & Cycle Detection (`E0123`) | **Stable (Edition 2026)** | Verified across CLI and `syle_lsp` with shared `syle_diagnostics` root confinement (`E0122`) |
| Move / Ownership / NLL Borrow Checking (`E0301`–`E0306`) | **Stable (Core Scope)** | Tracks per-binding/field moves & NLL last-use expiry; generic lifetime params are not yet implemented |
| Register/CFG IR & Deterministic VM (`syle run`, `syle test`) | **Stable** | Reference execution engine across all tests |
| WebAssembly 1.0 Backend (`--target wasm`) | **Stable (Core + Console I/O + scalar host exports)** | Direct binary emitter verified via Node.js parity tests (4 base `env` imports + conditional `env.syle_read_line`). Top-level functions with all-scalar signatures are exported with typed wrappers; other functions are not exported |
| Native Backend (`--target native`) | **Toolchain-Dependent (`rustc`)** | Emits standalone Rust source and invokes host `rustc`; inherits `rustc` availability |
| Portable ISO C99 Backend (`--target c`, `--target native-c`) | **Preview (Structurally Verified; CI Host C-Compiler Dependent)** | Emits valid C99 source; runtime parity requires a host C compiler (`cc`/`clang`/`gcc`/`cl`), verified in Linux/macOS CI |
| Capabilities (`FileRead`, `FileWrite`, `Network`, `SystemEnv`, `Process`, `PythonHost`, `Console`, `Time`, `Concurrency`, `Ffi`) | **Stable (Explicit Gate Model)** | Statically (`E0401`) and dynamically (`E0403`) enforced |
| Python Bridge (`std::py`: `py::eval_json`, `py::call`) | **Experimental Host Bridge** | Requires explicit `PythonHost` capability (breaking split from `Process` for security) |
| Dynamic C-ABI FFI (`Extern "C"`) | **Experimental Host Bridge** | Requires `Ffi`; OS dynamic symbol binding across `Integer`/`Float`/`Boolean`/`Text` only. Unsupported signatures (`E0414`), non-`C` ABIs (`E0413`) and unconfined library paths (`E0415`) are rejected at compile time. Buffers, opaque handles and struct layout are not implemented |
| Scoped Grammar Extensions (`Extend grammar rule`) | **Experimental** | Core collision checks (`E0152`) enforced; long-term macro/extension design may evolve |
| `selfhost/` Modular `.syla` Compiler Frontend | **Bootstrap Frontend Prototype** | Compiles Syle syntax to Common IR with structural parity against `syle emit ir`; full end-to-end self-hosting is not yet achieved |
| `syle lsp` & `syle playground` | **Tooling / Local Dev** | JSON-RPC stdio LSP + hardened local HTTP dev server |

---

## 2. Backwards Compatibility Rules (Edition 2026)

1. **Additive changes**: New stdlib functions, improved error messages, and optimization improvements preserve valid Edition 2026 programs.
2. **Breaking security tightenings**: Narrowing an unsandboxed host interface into a dedicated capability (such as separating `PythonHost` from `Process`) or closing path traversal escapes (`E0122`) is permitted when required to enforce explicit capability bounds.
3. **Diagnostic codes**: Existing `E0001`–`E0403` error codes remain stable; human-readable prose hints may be refined without breaking machine JSON fields.
4. **`syle.lock` format**: Deterministic SHA-256 local integrity manifest (`[dependencies]`), not a cryptographic trust signature.

---

## 3. Deferred Features

### Interactive `Ask` English Statement (Deferred)
An earlier prototype proposed `Ask "Prompt"` fused with `Let number be an integer.` and implicit `Require capability SystemEnv.` injection. That syntax is **deliberately deferred** out of Edition 2026:
- `Let number be an integer with value <expr>.` retains normal pure declaration semantics with zero hidden I/O or hidden capabilities.
- Bare `Let number be an integer.` without initializer fails with `E0104`.
- `Ask ...` is deterministically rejected with diagnostic `E0110` so programmers are never surprised by implicit stdin reads or hidden capability escalation.
- Console line input is available explicitly via `Require capability Console.`, `Use module std::sys.`, and `sys::read_line(prompt)`.

### Generic Lifetime Parameters & Full Compiler Self-Hosting
- Explicit lifetime annotations (`'a`) remain out of scope for Edition 2026 (`&T`/`&mut T` borrows remain local/NLL-checked).
- Self-hosting currently covers the frontend (`selfhost/*.syla`), with full Stage-2 backend bootstrap reserved for a future milestone.

### Behavioral corrections from the SYLA-002 hardening pass

These are intentional correctness fixes; Edition 2026 code that depended on the
old behavior should be updated.

1. **Integer power with a negative exponent traps.** It previously returned a
   `Float`, silently changing the static type of an `Integer` operation. Use
   `Float` operands (`2.0 ** -1.0`) for fractional powers.
2. **`Float -> Integer` rejects NaN and out-of-range values** instead of
   saturating (`NaN -> 0`, `+inf -> i64::MAX`). Programs relying on saturation
   must check for non-finite values first.
3. **`i64::MIN / -1` traps** with a division-overflow error; `i64::MIN % -1` is `0`.
4. **`Integer -> Character` rejects surrogates and values above `U+10FFFF`.**
5. **Structural equality is now defined for containers** (lists, tuples, sets,
   maps, records) on every backend. Previously WebAssembly tuples compared equal
   to every other tuple.
6. **`syle fmt` refuses commented sources** unless `--strip-comments` is passed,
   because the formatter cannot preserve comments yet. Canonical formatting is
   now delegated to the precedence-aware formatter used by the language server.
7. **`sys::read_line_opt` is additive.** `sys::read_line` keeps its historical
   empty-string-at-EOF behavior, so existing programs are unaffected.
