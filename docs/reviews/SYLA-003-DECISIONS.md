# SYLA-003 Decision Log

> **Identity note (SYLA-IDENTITY-001):** this record predates the SYLA identity migration. Commands, crate names, environment variables and project file names quoted below are the historical `syle` spellings that were actually executed at the time. Current equivalents use `syla` — see `docs/IDENTITY_MIGRATION.md`.

Format: requirement → alternatives → decision → evidence.

## D1 — Comment preservation via lexer-captured trivia, not a CST

**Requirement.** The formatter must preserve line, block and documentation comments
without a large syntax framework (Phase 7).

**Alternatives.**
1. Concrete syntax tree with full trivia: complete, but a new parallel syntax
   representation and a rewrite of every producer/consumer.
2. Comments as AST nodes: pollutes every semantic match and still cannot place
   comments between tokens.
3. Lexer records comments as side trivia with spans; the AST carries them as an
   inert `comments` vector; the formatter re-anchors them onto statement spans.

**Decision.** Option 3. `syle_lexer::tokenize_with_comments` returns
`Comment { text, span, own_line, prev_code_end }`; `Program.comments` carries them;
`syle_lsp::formatter::format_program_preserving_comments` formats the AST first,
re-parses the layout to obtain exact statement spans, then inserts each comment
before the following statement (own-line) or on the line where the preceding
statement ends (trailing). Alive comments inside a single expression are placed
adjacent to the enclosing statement; their text, order and meaning are preserved.

**Evidence.** `crates/syle_cli/tests/formatter_roundtrip.rs` — whole example corpus,
comment-for-comment equality, idempotence, identical IR and output; nested and
trailing placement; style conversion refuses commented sources; malformed input
never overwrites; `--write` publishes through a staged file. LSP protocol test
covers editor formatting.

**Rejected detail.** Source blank lines are not preserved (layout is canonical);
comments are preserved verbatim.

## D2 — Field assignment must resolve its root for borrow checks

**Requirement.** A live shared borrow must never observe unsilent mutation.

**Finding.** `p.x = 99.` parses as `AssignTarget::Field` with `object = Ident("p")`.
`extract_field_path` returned `None` for a bare identifier (it expects a field
chain), so the assignment skipped every borrowed-root check while `p.x = 15.`
still mutated the value. E0302 caught only the reverse order (taking a mutable
borrow while a shared borrow existed).

**Decision.** Treat a bare identifier object as a complete assignment path with an
empty prefix; the existing E0304 (mutate borrowed record) then applies.

**Evidence.** `ownership_intelligence::field_mutation_through_a_live_shared_borrow_is_rejected`
(field and compound assignment).

## D3 — Mutating through a `borrow` parameter is a static error

**Requirement.** A shared reference may not be used to write.

**Finding.** `fn poke(borrow p: Point) { p.x = 5. }` compiled and mutated the
caller's record, because parameter slots were only checked for *active borrows*,
not for the reference type itself.

**Decision.** E0303 when an assignment's root slot has type `&T` (mutable: false).
`mutably borrow` (`&mut T`) remains writable, and `borrow self` methods cannot
write while `mutably borrow self` can.

**Evidence.** `mutation_through_a_shared_borrow_parameter_is_rejected`,
`methods_with_borrow_and_mutably_borrow_receivers_work_and_respect_aliasing`.

## D4 — Implicit argument borrowing stays as-is

**Requirement.** Function calls should not force explicit `Borrow` at every
borrow-parameter call site (Phase 2 ergonomics).

**Finding.** The checker already borrows owned arguments for `borrow`/`mutably
borrow` parameters without moving them, and reborrows an existing `&T` argument.
What is *not* done — and must not be done — is implicitly cloning an owned value
for a by-value parameter or implicitly dereferencing `&T` into `T`; the latter is
rejected with E0202 (expected `String`, found `&String`), which is sound.

**Decision.** Keep implicit borrow-on-call; no implicit clone or deref-move.
Document that `Borrow x` is for forming a reference, not for satisfying an owned
parameter.

**Evidence.** `implicit_borrow_arguments_do_not_move_and_mutably_borrow_updates_caller`,
`local_reference_reborrows_into_borrow_parameters`, probe showing E0202.

## D5 — Keep WASM spawn synchronous, but make the profile explicit

**Requirement.** Do not present sequential execution as concurrency (Phase 6).

**Alternatives.**
1. Web Workers/atomics: no shared-memory or thread import story exists in the WASM
   runtime; a large, speculative runtime for one target.
2. Reject `spawn` at WASM compile time: breaks the existing parity example and
   useful deterministic programs.
3. Execute the spawned body inline and state the restriction explicitly in the
   compiler output, the spec and the backend matrix.

**Decision.** Option 3: WASM defines an explicit deterministic single-threaded
execution profile. The CLI warns on stderr when a WASM build contains tasks. True
thread concurrency remains verified on VM and native; C99 rejects the operation at
runtime.

## D6 — No direct native backend

Unchanged from SYLA-002: generated Rust and C99 already execute real programs;
replacing them requires measured evidence that does not exist.

## D7 — Function types use arrow syntax, parameter-position only

**Requirement.** Higher-order functions need an explicit, representable signature
without introducing pointer syntax or a second call mechanism.

**Alternatives.** 1. `fn(T) -> U` types: extra keyword grammar, confusing at
parameter positions. 2. `(T) -> U`: reuses the existing `TypeExpr` and the `->`
token already used by function returns. 3. No function types (keep `Any`):
loses static checking and the generic higher-order use case.

**Decision.** Option 2. `(T)` remains grouping, `(A, B)` a tuple, `()` Unit and
`() -> U` a nullary function type. Closures passed to such parameters infer their
parameter types from the declared signature; explicit closure annotations are
checked against it.

**Evidence.** `semantic_reliability::function_typed_parameters_accept_closures_on_vm_and_native`,
application 10 on VM, native and C99.

## D8 — Map keys are canonical scalars; reject others at compile time

**Requirement.** Map equality, lookup and iteration must be total and reproducible.

**Finding.** Runtime maps stringify keys (`syle_display`), so Float keys depend on
formatting and NaN breaks reflexivity. The previous behavior failed at runtime.

**Decision.** Keys are limited to `String`, `Integer`, `Boolean` and `Character`
(`E0227`). `Set` stays generic because it uses value equality (`-0.0 == 0.0`).
Provide `Set`/encoding as alternatives for other key types.

**Evidence.** `semantic_reliability::map_keys_are_restricted_to_scalar_types_at_compile_time`.

## D9 — Reads go through references; writes do not

**Requirement.** `borrow` parameters should not force callers to clone for read-only
use (application ergonomics), while aliasing stays sound.

**Decision.** Field access, indexing, method calls and `for each` accept `&T`; the
checker dereferences for reading. Mutation still requires `mutably borrow`; the
assignment path resolves the root binding first. No implicit clone.

**Evidence.** `ownership_intelligence::borrowed_collections_are_iterable_indexable_and_length_aware`,
`field_mutation_through_a_live_shared_borrow_is_rejected`.

## D10 — The C99 runtime grows to match the VM, explicitly

**Requirement.** Backends must agree with the VM where they claim support (Phase 9).

**Decision.** Implement closures, `String` methods, map `get`/`insert`/`entries`,
`collections::sort`, `List.sort` and `List.reverse` in the C99 emitter with
VM-identical semantics, and verify applications 09/10 on C99 against the VM.
Case mapping in C99 rejects non-ASCII text explicitly rather than silently applying
byte-wise mapping, because full Unicode tables are out of scope. Concurrency, FFI,
Python host and filesystem stay unavailable with explicit errors.

**Evidence.** `c99_backend::c99_backend_executes_application_programs_with_vm_parity`.
