# SYLA-GOD-001 — mission state

**Branch:** syle-autonomous-correction
**HEAD:** Phase E checkpoint (this commit); Phase D checkpoint 15738f0.
**Phase C status:** IMPLEMENTED_AND_VERIFIED for the acceptance criteria below.
**Phase D status:** IMPLEMENTED_AND_VERIFIED for the scope described below
(independent namespaces, qualified and aliased resolution, visibility,
cross-module generic instantiation), checkpoint 15738f0. Unsupported:
nested-module *definitions* inside one file, module re-exports, and
per-occurrence source spans.
**Phase E status (traits and methods):** IMPLEMENTED_AND_VERIFIED for the scope
below (checkpoint this commit); function values and closures are the next part
of Phase E and are not yet implemented.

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

## Phase E — traits, impls and method resolution

### Implemented in `selfhost/syla0/compiler.syla`
1. `trait Name { ... }` declarations with required methods (`fn m(self) -> T.`)
   and default methods (`fn m(self) -> T { ... }`). Trait methods are stored as
   function declarations with kind `trait`; they are never emitted as C.
2. `impl Trait for Type { ... }` for records and choices. Each method becomes a
   canonical function `<Type>__<method>` whose first parameter is the receiver;
   type and trait names are resolved after parsing, like every other
   declaration, so declaration order does not matter.
3. Method calls (`value.m(args)`) resolve in this order: an impl method of the
   receiver's concrete type, then a trait method through the receiver's generic
   bound, then the built-in List/Map/Set/Text/Bytes methods. Arguments are
   checked against the resolved signature; C emission calls the receiver-first
   function.
4. Default methods are cloned once per impl that does not override them, with
   `self` bound to the impl type, so a default body that calls other trait
   methods (`self.score()`) is checked and emitted for that concrete type.
5. Trait bounds: `<T: Trait>` on generic parameters and `where T: Trait`
   clauses (several traits with `+`). Bounds are resolved to canonical trait
   names and checked at instantiation; a type without an impl is rejected with
   `E0224` (unknown trait also `E0224`).
6. Impl validation: unknown trait or target type, a method the trait does not
   declare, a signature mismatch, a duplicate trait impl, and a missing
   required method are rejected with `E0223` / `E0226`.
7. A generic body that calls a method on a bare type parameter resolves the
   return type through the bound, so the declaration checks once; each concrete
   instance is re-checked (as in Phase C) and resolves the real impl.

### Verified corpus additions (Stage 0 expectations, independently derived)
- `trait_basic` — record impl, required method, default method that calls a
  required method. Expected `12`, `24`.
- `trait_choice` — choice impl whose methods use `match self`, default method
  calling two required methods. Expected `circle:6`, `square:12`.
- `trait_bound` — `<T: Scored>` and `where T: Scored`, method call on the type
  parameter. Expected `22`, `11`.
- `trait_missing` — `.errors` = `error[E0223]` (missing required method).
- `trait_bound_missing` — `.errors` = `error[E0224]` (bound not satisfied).

### Evidence (executed this session)
- Each valid case was first run with the Stage 0 reference
  (`./target/release/syla.exe run <file>`); the printed values above are that
  reference output, not the self-hosted compiler's output.
- The self-hosted compiler lowered every valid case to C; the host C compiler
  accepted it and the program printed exactly the reference values
  (`12/24`, `circle:6/square:12`, `22/11`).
- The two error cases are rejected with `E0223` and `E0224` respectively.
- `cargo check --workspace --locked` and
  `cargo clippy --workspace --all-targets --locked -- -D warnings`: exit 0.
- `scripts/bootstrap.sh all`: Stage 1 built; Stage 2 and Stage 3 C built by
  MSVC; `REPEATABLE: stage2.c == stage3.c`
  (`sha256 e033626f7a7e1693cdf945546edd1ac52cdce89c319d736948ed8cb0adc45930`,
  360294 bytes each).
- Stage 1/2/3 conformance: **52 passed, 0 failed, 52 total** on each stage.

### Phase E limitations (explicit, not silent)
- No generic traits and no generic impls (`impl Trait for Box<Integer>`,
  `impl<T> Trait for Box<T>`): the parser reports `E1008` for a type
  parameter list on a trait and for a generic impl target.
- A trait method's first parameter must be the receiver; `self` without a type
  means the impl type. Other parameters need types.
- Bounds constrain method calls only. Operators applied to a bare type
  parameter (`a + b`) remain unchecked until the body is instantiated; there is
  no operator-trait protocol yet.
- Method calls on a generic *record* instance (e.g. `Box<Integer>` methods) are
  not implemented; impls target concrete named records and choices.
- Function values and closures are not part of this checkpoint.

## Phase C/D/E — known divergences and limitations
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
1. Function values and closures (Phase E), with environment lifetimes.
3. Ownership and borrow checking in the self-hosted compiler (Phase F), including
   non-Copy values.
4. Capability enforcement (Phase G).
5. Foreign interoperability (Phase G).
6. Structured concurrency, async, reactive (Phase J).
7. Typed IR, optimisation, additional backends (Phase H/L).
8. Cross-platform bootstrap, reproduction of native artifacts (Phase Q).
