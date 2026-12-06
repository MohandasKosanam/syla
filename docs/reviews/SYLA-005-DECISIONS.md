# SYLA-005 — Architectural decisions

> **Identity note (SYLA-IDENTITY-001):** this record predates the SYLA identity migration. Commands, crate names, environment variables and project file names quoted below are the historical `syle` spellings that were actually executed at the time. Current equivalents use `syla` — see `docs/IDENTITY_MIGRATION.md`.

Each decision records the context, the decision, the consequences, and the
status. Decisions are binding on later phases of this mission.

## D-001 — Channel element types are generic, not erased at construction

**Context.** `channel()`, `Channel::new()` and `Channel::bounded(n)` were
declared as returning `Channel<Any>`. `Any` is a unifier wildcard, so a channel
whose element type was never annotated accepted a payload of any type, and
`recv()` returned `Any`. Only explicitly annotated channels were checked.

**Decision.** The three constructors are registered as generic builtins with a
fresh element type variable per call site, reusing the existing generic
instantiation machinery (`FnSig::type_params` → `TypeCtx::fresh_var`). The first
`send`/`try_send`/`send_result`, an explicit annotation, a declared parameter
type, or a return type fixes the element type; later sends and receives are
checked against it.

**Consequences.** `let ch = channel(). ch.send(1). ch.send("x")` is now `E0202`.
A freshly constructed channel with no constraining use stays polymorphic (like an
empty collection), so an empty `Channel<?T>` may still flow to a declared
`Channel<String>`; this is sound because no payload of a wrong type can reach it
and every later send is checked against the declared element type. Runtime
representations remain type-erased: static checking is the guarantee, and no
runtime tag was added because no dynamic boundary can observe a wrong payload.

**Status.** Implemented and verified (`crates/syle_cli/tests/channel_typing.rs`).

## D-002 — Type-mismatch diagnostics name the declared type level

**Context.** `TypeCtx::unify` reports the innermost failing pair, so checking a
`Channel<Integer>` return against `Channel<String>` printed `expected String,
found Integer`, hiding the container and making the channel rule hard to see.

**Decision.** `expect_type` compares the failing inner pair with the resolved
top-level `actual`/`expected`; when they differ it reports the top-level types.
Exact scalar mismatches keep their previous wording.

**Consequences.** All container mismatches (`List`, `Map`, `Set`, `Option`,
`Result`, `Task`, `Channel`, `Record`, `Choice`, references) now name the
container. Help text for reference-vs-owned errors is unchanged.

**Status.** Implemented and verified (channel suite + existing conformance).

## D-003 — Foreign declarations are validated before code generation

**Context.** IR lowering mapped any unrecognised foreign parameter or return type
to `Integer`, so `Extern "C" fn total(xs: List<Integer>)` produced a call with a
mismatched machine-level signature instead of a diagnostic. Library paths were
passed verbatim to `LoadLibraryA`/`dlopen`.

**Decision.**
- `E0413`: ABI other than `C` is rejected.
- `E0414`: a parameter or return type without a defined C representation
  (`List`, `Map`, `Set`, `Option`, `Result`, `Record`, `Choice`, `Character`,
  `Task`, `Channel`, ...) is rejected at the declaration.
- `E0415`: an empty library path, a bare name (host loader search order), or any
  path containing a `..` component is rejected.

Validation lives in `syle_sema::Analyzer::validate_foreign_decl`, so `check`,
`run`, and every backend agree.

**Consequences.** Valid Edition 2026 scalar/`Text` bindings are unaffected.
Programs that previously relied on a bare library name must write an explicit
absolute or `./`-relative path. Ownership is never transferred implicitly: the
supported set is by-value scalars plus borrowed `Text` passed as a NUL-terminated
C string, and `Text` results are copied from foreign memory.

**Status.** Implemented and verified (`crates/syle_cli/tests/ffi_contract.rs`).

## D-004 — One interoperability model, six explicit categories

**Decision.** Interoperability is documented as one architecture with explicit
categories (native operations, standard library, C ABI foreign calls, host
process integration, language adapters, serialized exchange) rather than several
competing systems. See `docs/INTEROPERABILITY.md`. No new binding generator,
package registry, or second FFI mechanism is introduced.

**Status.** Documented; implemented surface unchanged except D-003 hardening.

## D-005 — Deferred interoperability capabilities stay deferred

**Decision.** The following are explicitly not implemented and are not stubbed:
byte-buffer and opaque-handle FFI types, struct layout criteria, foreign resource
lifetime tracking (`use-after-release`/double-release cannot occur because no
handle type exists), C++ object ABI, arbitrary Rust crate interop, browser/WASI
targets, asynchronous executor, reactive engine, direct machine-code generation,
and compiler self-hosting. Each has a recorded blocker in
`SYLA-005-ENGINEERING-REPORT.md` §Limitations rather than a placeholder API.

**Status.** Recorded.

## D-006 — Local, reproducible packages only

**Decision.** Existing foundations are preserved and re-verified: `syle.toml`,
path dependencies, deterministic `syle.lock` with SHA-256 per package, transitive
capability audit, cycle detection. No registry, no network dependency fetching,
no dependency build scripts. New package sources use `.syla` only.

**Status.** Verified (`crates/syle_cli/tests/package_resolution.rs`).

## D-007 — Behaviour-preserving architecture work only

**Context.** `crates/syle_codegen/src/wasm_rt.rs` is 10,620 lines.

**Decision.** No mass refactor during an interoperability mission. Shared API
metadata is the only centralisation undertaken (channel methods), because sema
and the language server duplicated that list. Large-file decomposition is
recorded as a follow-up with a measured starting point instead of being attempted
without a comparable regression harness per module.

**Status.** Partially implemented; follow-up recorded.
