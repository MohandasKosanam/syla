# SYLA Interoperability Architecture

One architecture, explicit categories, explicit trust boundaries. This document
is normative for what SYLA supports today and what it does not.

## 1. Coherent categories

| # | Category | Mechanism | Capability | Backends |
| --- | --- | --- | --- | --- |
| 1 | Language-native operations | Pure expressions, control flow, ownership, channels, scopes, cancellation | — (`Concurrency` for tasks/channels) | VM, native, C99 (restricted), WASM (single-threaded profile) |
| 2 | Standard library | `std::*` modules compiled into the program | per function (`FileRead`, `FileWrite`, `Network`, `SystemEnv`, `Process`, `Time`, `Console`) | per function |
| 3 | Foreign-function interface | `Extern "C" from "<path>" fn ...` / `Use foreign C function ...`, dynamically resolved symbol | `Ffi` | VM (≤3 args of mixed scalar/Text, plus homogeneous 4-arg forms), native (any supported arity) |
| 4 | Host process integration | `sys::exec` | `Process` | VM, native |
| 5 | Foreign-language adapters | CPython bridge (`std::py`); Node.js adapter for emitted WASM modules | `PythonHost`; WASM host imports | VM, native; WASM under Node.js |
| 6 | Serialized data exchange | JSON text through `py::eval_json` / `py::call` and JSON standard library | as the transport function requires | VM, native |
| 7 | Embedded execution | A compiled SYLA WASM module loaded by a JavaScript host | WASM `env` imports | Node.js (verified), browser (not claimed) |

There is exactly one FFI mechanism. Adapters are not new type systems; they are
capability-gated functions that exchange supported values.

## 2. Foreign type representations (C ABI)

| SYLA type | C representation | Direction | Ownership | Null |
| --- | --- | --- | --- | --- |
| `Integer` | `int64_t` | in/out | by value | n/a |
| `Float` | `double` | in/out | by value | n/a (IEEE-754; non-finite preserved) |
| `Boolean` | `bool` (1 byte) | in/out | by value | n/a |
| `Text` / `String` | `const char*` NUL-terminated UTF-8 | in | borrowed for the call; SYLA keeps ownership of the `CString` until return | foreign code must not receive null from SYLA |
| `Text` / `String` | `const char*` | out | copied into SYLA-owned `String` before return | null is read as `""` |
| `Bytes` | `const unsigned char*`, `size_t` | in | borrowed read-only for the call; SYLA keeps ownership and the buffer outlives the call | pointer is never null for a non-empty buffer; length is exact, never NUL-derived |
| `Unit` | `void` | out only | n/a | n/a |

A `Bytes` parameter is one logical argument that expands to two physical
arguments (`const unsigned char*`, `size_t`). The callee receives a bounded
read-only view and cannot justify reading past the supplied length; SYLA retains
ownership, so no allocation or release crosses the boundary. `Bytes` is accepted
as a parameter only: a `Bytes` return would transfer ownership, so it is rejected
with `E0414`. Declare the span `borrow` (`fn span_sum(borrow data: Bytes)`) to make
borrowing explicit at the call site.

Anything else — `List`, `Map`, `Set`, `Option`, `Result`, `Record`, `Choice`,
`Character`, `Task`, `Channel`, references — is rejected with `E0414`, because it
has no defined C representation. Opaque resource handles and struct layout are
**not implemented** (see §6).

## 3. Calling conventions and validation

- ABI: only `C`. Other ABIs are rejected with `E0413`.
- Arity is checked statically (`FnSig::params`) and again at the dynamic call
  boundary (`FFI arity mismatch`).
- Argument values are converted by declared parameter type; a mismatched value
  is a runtime error (`FFI argument type mismatch`), never a silent cast, except
  the documented `Integer` → `Float` promotion for a `Float` parameter.
- `Text` arguments are converted to `CString`; an embedded NUL byte fails with an
  explicit diagnostic rather than truncating the string. This is the only place a
  length-aware `Text` is narrowed: the C ABI's `const char*` cannot carry an
  embedded NUL, so the boundary rejects it instead of lying about the contents.
- `Bytes` span expansion is implemented on the native target. The VM FFI
  dispatcher is arity-compositional and refuses a `Bytes` parameter explicitly
  ("... which the VM dispatcher does not support; build with `--target native`")
  rather than passing the buffer address as an integer word. The C99 and WASM
  targets do not support foreign calls at all.
- Symbol resolution happens once per library and symbol; a missing symbol or
  library is a diagnostic naming the library and symbol.

## 4. Library resolution and confinement

- A library must be named by an explicit path: absolute, or relative with an
  explicit `./`/`../` prefix. A bare file name is rejected (`E0415`) because the
  host loader search order can resolve it to an unintended library.
- A `..` component is rejected (`E0415`): relative resolution must not escape into
  unrelated directories.
- `Extern "C" fn ...` with no `from` clause binds a symbol in the current process
  image only; no search path is consulted.
- The loader caches one handle per library path for the lifetime of the process;
  `unload_library` exists for explicit release. Loading a library executes its
  initialisers, so `Ffi` is an explicit privilege.

## 5. Capability and trust boundary

`Require capability Ffi.` is required statically (`E0401`) and can be denied at
runtime (`--deny-capability Ffi`, `E0403`). The capability authorises the
*ability to call*; it does not make foreign code memory safe, terminate safely,
or respect SYLA's ownership rules. Declaring a signature never grants a
permission that the program has not declared, and a capability declaration never
changes a signature's ABI validity.

Foreign callbacks are not supported, so there is no path by which a foreign
library executes a SYLA closure with unaudited capabilities.

## 6. Explicitly unsupported (recorded, not stubbed)

| Capability | Status | Reason |
| --- | --- | --- |
| Byte-buffer / span FFI types | IMPLEMENTED (native), REJECTED (VM) | A `borrow`ed `Bytes` parameter expands to `(const unsigned char*, size_t)` on the native target and is executed against a real C fixture. The VM dispatcher refuses it explicitly; C99 and WASM do not support foreign calls. |
| Opaque resource handles, allocation-ownership transfer | DEFERRED | `Bytes` spans are borrowed only; no foreign handle type, lifetime token or release protocol exists yet. Asserting handle release semantics without ownership tracking would be an unsound claim. |
| Struct layout exchange | DEFERRED | Depends on a stable aggregate ABI representation; no such representation is defined. |
| Static linking of foreign libraries | DEFERRED | The `native` backend emits Rust and delegates linking to `rustc`; `native-c` emits C99 and delegates to the host C compiler. Neither exposes a controlled link-line interface today. |
| C++ object ABI, templates, exception propagation | EXPERIMENTAL | Only C-ABI adapters are supported; C++ exceptions must be caught inside the adapter. Cross-boundary exception propagation is not attempted. |
| Arbitrary Rust crate interop | EXPERIMENTAL | Rust has no stable ABI; only `extern "C"` adapters (the same mechanism as C) are supported, verified by fixtures. |
| Browser / WASI targets | DEFERRED | Only the emitted Wasm 1.0 module plus explicit `env` imports is verified, under Node.js. |
| Python object handles, persistent interpreter sharing across processes | PARTIAL | `py::call`/`py::eval_json` execute with JSON in/out; process lifecycle and Unicode are handled by the bridge, but no object handles cross the boundary. |

## 7. Honest claim

SYLA is not universally interoperable. It has one validated C ABI path with
scalar, text and borrowed-binary-span exchange (native target), a capability-gated
CPython JSON bridge, and verifiable WebAssembly modules loadable from JavaScript.
Every other integration is either deferred with the reason above or experimental
with the stated restriction.
