# SYLA-GOD-001 — mission state

**Branch:** syle-autonomous-correction
**HEAD:** 740a1c8 (local, not pushed); Phase C work is committed separately in a local checkpoint.
**Phase C status:** IMPLEMENTED_AND_VERIFIED for the acceptance criteria below.

## Phase B (verified, checkpoint 740a1c8)
Tuple destructuring (`let_pat`, `for_pat`, `pat_tuple` in `match`) and `Map.entries`.

## Phase C — user-defined generics

### Implemented in `selfhost/syla0/compiler.syla`
1. `<T>` type parameters on functions, records and choices (`FnDef.tparams` /
   `orig_tparams` / `targs`, `RecDef.tparams`, `ChoiceDef.tparams`).
2. Type-argument inference (`match_type_list`), substitution (`subst_type`) and
   canonical mangling (`mangle_type`, `name__Mangled`).
3. Deterministic monomorphisation: records and choices become concrete definitions
   (`ensure_concrete_rec`, `ensure_concrete_choice`); functions become one instance per
   concrete type-argument tuple, deduplicated by name.
4. Instance bodies are cloned and substituted (`clone_stmt_list`), so no AST node is
   shared between two concrete instantiations.
5. Candidates are discovered lazily: `chk_call` creates an instance when it first sees a
   concrete call, and `check_prog` then checks every function appended after the
   declaration pass (`chk_fn_body` loop). Checking an instance creates its nested
   instances. The loop ends when no unchecked function remains, so nested generic calls
   are fully specialised. The instance cap (`E2060`, 5000) stops runaway growth.
6. A call whose type arguments still mention a type parameter is not instantiated; it is
   resolved when the enclosing generic is instantiated.
7. Generic record literals (`Box { item: 4 }`) and choice variants (`Maybe2::Held(7)`)
   use the expected type, else infer type arguments from field/payload values.
8. Diagnostics: `E2058` (record arity), `E2059` (choice arity), `E2060` (instance
   growth), `E2061` (cannot infer type arguments; no silent `Integer` default),
   `E2062` (function type-argument count).

### Defects fixed on the way (each has a corpus regression)
- `mangle_type` compared characters with `>=`/`<=` on `String`; replaced by a character
  set test (`text::contains`). This was one self-host failure.
- `p_is_field_dot` accepted reserved words, so `{ found = i. break. }` parsed as the
  field `i.break`; `ptext_next` + `is_reserved` now reject them. This was the other
  self-host failure.
- `clone_stmt` called `add_stmt(Clone p, ...)`, which appended to a throwaway copy and
  returned an out-of-range id; it now mutates the real state.

### Evidence
- Source written: `selfhost/syla0/compiler.syla` (+~900 lines vs `740a1c8`).
- Compiler check: `syla check selfhost/syla0/compiler.syla` → OK.
- Artifact generated: Stage 1 (`syla build ... --target native`), Stage 2/3 C.
- Artifact validated: host C compiler (MSVC via `scripts/bootstrap.sh`) accepted
  `stage2.c` and `stage3.c`; conformance compiles and runs every corpus case.
- Program executed + independent expectations: `scripts/bootstrap.sh conformance stage2`
  → **38 passed, 0 failed, 38 total** (23 output comparisons against Stage 0 VM
  `.expected` files, 9 rejection cases, 6 without expectation).
- Bootstrap repeatability: `stage2.c == stage3.c`
  (`sha256 eb55dc1479627cb81bed89ab1895abc26c549721813d5467d201d6aa907d736e`).
- New corpus cases: `inline_block`, `record_dots`, `generic_fn`, `generic_record`,
  `generic_choice`, `generic_multi`, `generic_nested`, `bad_generic_arity`.

### Known divergences / limitations
- A generic body that applies an operator to a bare type parameter is not constrained
  (no trait system yet).
- A generic function whose type parameter appears only in a type annotation that the
  call cannot see is rejected with `E2061`; the Stage 0 compiler accepts it and picks a
  default. Failing loudly is deliberate (no-placeholder policy).
- Declarations must precede top-level statements in the SYLA/0 subset (Stage 0 allows
  a looser order); the bootstrap source already follows this.
- Ownership/borrowing erased in the C target. Map is `String -> Integer`; Set is limited.
- Semantic diagnostics still report the end-of-file position (spans are not tracked past
  parsing).

## Next objectives (dependency order)
1. Module namespaces (aliases, nested modules, visibility) in the self-hosted compiler.
2. Traits and method resolution.
3. Closures and higher-order functions.
4. Ownership and borrow checking in the self-hosted compiler.
5. Capability enforcement.
6. Foreign interoperability.
7. Structured concurrency, async, reactive.
8. Typed IR, optimisation, additional backends.
9. Performance, tooling, security, production qualification.
