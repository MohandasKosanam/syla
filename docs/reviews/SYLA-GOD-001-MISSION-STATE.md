# SYLA-GOD-001 — mission state

**Branch:** syle-autonomous-correction
**HEAD:** Phase D checkpoint (this commit); Phase C checkpoint b9d4740.
**Phase C status:** IMPLEMENTED_AND_VERIFIED for the acceptance criteria below.
**Phase D status:** IMPLEMENTED_AND_VERIFIED for the scope described below
(independent namespaces, qualified and aliased resolution, visibility,
cross-module generic instantiation). Unsupported: nested-module *definitions*
inside one file, module re-exports, and per-occurrence source spans.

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

## Phase D — semantic module namespaces

### Implemented in `selfhost/syla0/compiler.syla`
1. Token origin: every token carries the module identity of the file it came from
   (`Tok.origin`, `P.origin`, `porigin`). Module identity is the relative module path
   with `/` mapped to `_` (`modid_of`), so `sub/util` is module `sub_util`.
2. Canonical declaration names: the entry file keeps plain names; every imported module
   prefixes its declarations (`mod__name`, `qualify_name`). Two modules may therefore
   declare the same function, record or choice name without colliding. Generic
   instances keep the prefix (`mod__name__Integer`).
3. Declaration records carry `mod` and `vis` (`FnDef`, `RecDef`, `ChoiceDef`).
4. Import graph: the loader records module identities, import edges (`import_from` /
   `import_to`) and `as` aliases (`alias_from` / `alias_to`).
5. Name resolution (`resolve_base`) walks, in order: qualified prefixes (module path,
   alias, then nested type prefix), the current module, then the public declarations of
   the modules the current module imports. It returns the canonical name, or reports
   `E0201` (ambiguous imported name) / `E0203` (module has no such item) /
   `E0225` (private item of another module).
6. `rec_index`, `choice_index`, `fn_index` resolve through `resolve_base`, so all
   existing lookup sites gain namespace resolution without special cases.
7. `resolve_defs` / `resolve_type_str` / `resolve_stmts` resolve every declared type
   name (function signatures, record fields, choice payloads, `let` annotations) once,
   after parsing, so forward references inside a module are legal and generic arguments
   are resolved recursively.
8. Parser support: `private` / `public` modifiers before `fn`, `Define record` and
   `Define choice`; qualified type names (`mod::Type`, `mod::Generic<Integer>`);
   qualified record literals (`mod::Point { ... }`); qualified and aliased choice
   constructors (`mod::Shade::Dark(9)`) in expressions and patterns.
9. References are canonicalised into the AST during checking (`chk_call`, record
   literals, nullary variants, patterns), so code generation emits C identifiers such
   as `syla_fn_mod__value` and `syla_mk_mod__Point`.

### Verified corpus additions (Stage 0 expectations, independently derived)
- `module_alias` → helper modules `module_ns_a`, `module_ns_b`; alias `A::`/`B::`,
  unqualified import of `twice`. Expected `4`, `10`.
- `module_types` → helper `module_types_lib`: cross-module record literal, generic
  record with annotation (`mod::Box<Integer>`), cross-module choice constructor and
  cross-module qualified pattern. Expected `7`, `7`, `9`.
- `module_private` → `.errors` = `error[E0225]`.
- `module_ambiguous` → `.errors` = `error[E0201]`.
- Helper modules carry empty `.expected` files, so conformance executes them and
  compares their (empty) output.

### Evidence (executed this session)
- Compiler check: `syla check selfhost/syla0/compiler.syla` → OK.
- `scripts/bootstrap.sh all` → Stage 1 built, Stage 2/3 C built by MSVC;
  `REPEATABLE: stage2.c == stage3.c`
  (`sha256 8e12b3fdd9859b1a1d7b19af66f433883b950e721e75b869186fbb734a526a9c`,
  327956 bytes each).
- Stage 1 conformance: **47 passed, 0 failed, 47 total**.
- Stage 2 conformance: **47 passed, 0 failed, 47 total**.
- Stage 3 conformance: **47 passed, 0 failed, 47 total**.
- Stage 1 executable hash `053e3d5c…ae13ce`; Stage 2/3 C identical; Stage 2 and
  Stage 3 executables differ (`f6a7d029…3d14eb` vs `607371ef…0a69c1`), which is the
  known MSVC link-metadata non-determinism documented in Phase Q.

## Phase C/D — known divergences and limitations
- A generic body that applies an operator to a bare type parameter is not constrained
  (no trait system yet; Phase E).
- A generic function whose type parameter appears only in a type annotation that the
  call cannot see is rejected with `E2061`; Stage 0 accepts it. Failing loudly is
  deliberate (no-placeholder policy).
- Declarations must precede top-level statements in the SYLA/0 subset (Stage 0 allows
  a looser order); the bootstrap source already follows this.
- Module scope: modules are files. A file may not contain nested module definitions,
  and a module cannot re-export another module. `private` and `public` are the only
  visibility modifiers; the default is public.
- Diagnostics still report the end-of-file position (spans are not tracked past
  parsing); the module loader reports `E0120`–`E0124` against the importing file.
- Ownership/borrowing erased in the C target. Map is `String -> Integer`; Set is limited.

## Next objectives (dependency order)
1. Traits and method resolution (Phase E) — trait declarations, impls, receiver
   typing, bounds on generic parameters.
2. Function values and closures (Phase E), with environment lifetimes.
3. Ownership and borrow checking in the self-hosted compiler (Phase F), including
   non-Copy values.
4. Capability enforcement (Phase G).
5. Foreign interoperability (Phase G).
6. Structured concurrency, async, reactive (Phase J).
7. Typed IR, optimisation, additional backends (Phase H/L).
8. Cross-platform bootstrap, reproduction of native artifacts (Phase Q).
