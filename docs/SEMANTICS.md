# Syle Language Semantics Reference

This document summarizes the static type rules, evaluation semantics, ownership checks, and known cross-backend edge cases enforced by the Syle compiler (`crates/syle_sema`, `crates/syle_safety`, `crates/syle_ir`).

---

## 1. Static Type System (`syle_types`)

- **Primitives**: `Integer` (`i64`), `Float` (`f64`), `Boolean`, `Character` (Unicode scalar), `String`, `Unit`.
- **First-class Built-in Composites**: `List<T>`, `Map<K, V>`, `Set<T>` (`Type::Set`), `Tuple`, `Option<T>`, `Result<T, E>`, `Task<T>`, `Channel<T>`.
- **User-Defined Types, Traits & Casts**: `Record` (product type) and `Choice` (tagged sum type) both support generic type parameters, `impl` methods, and `trait` implementations (`impl Trait for Type` / `Implement Trait for Type`) with optional default method bodies and `<T: TraitA + TraitB>` / `where` bounds (`E0223` missing/mismatched trait method, `E0224` unsatisfied trait bound, `E0226` duplicate trait/impl). Built-in type names (`Set`, `List`, `Map`, `Option`, `Result`, `Task`, `Channel`, primitives) are reserved (`E0210`). Explicit `expr as TargetType` casts are statically verified for compatible numeric/text/unit conversions (`E0202`).
- **Destructuring & Match Exhaustiveness**: Recursive patterns (tuples, records, `Choice`/`Option`/`Result` variants, literals, wildcards) work across `match` arms, `Let` bindings, and `for`/`For each` loops. Unguarded `match` arms are statically checked for exhaustiveness (`E0222`), including nested variant/boolean/unit coverage; arms with `if`/`when` guards conservatively do not contribute to exhaustiveness.
- **Module Visibility, Isolation & Cycles**: Module-level declarations accept contextual `public`/`pub`/`private`/`priv` visibility (`E0225` rejects cross-module access to private items). Same-named symbols across aliased modules (`Use mod_a as a.`, `Use mod_b as b.`) are canonically disambiguated per `FileId`, while DFS cycle detection rejects circular imports with `E0123` while permitting diamond DAGs.
- **`Type::Any` Escape Hatch Notice**: Certain generic stdlib wrappers (`channel`, `join`, `Option::map` callback outputs in LSP signatures) unify permissively with `Type::Any` during inference; explicit type annotations are recommended for strict contracts.

---

## 2. Syntax Equivalence & Lowering Invariant

`syle_ast::SyntaxStyle` models three lexical/syntactic surface forms (`English`, `Conventional`, `Mathematical`) that programmers can mix statement-by-statement ("hybrid") inside one program:
- All forms lower into identical AST constructs and identical normalized Register/CFG IR (`syle_ir`).
- Ungrammatical English (`E0105`), chained relational comparisons (`1 < x < 10`, `E0107`), chained ranges (`1..5..10`, `E0107`), and parser nesting depth > 64 (`E0107`) are deterministically rejected rather than guessed.

---

## 3. Ownership, Moves & NLL Borrow Semantics (`syle_safety`)

- **Copy vs Move**: Primitives, shared references (`&T`), function values, and tuples/`Option`/`Result` composed solely of Copy types implement bitwise copy semantics. `String`, `List`, `Map`, `Set`, `Record`, `Choice`, `Task`, `Channel`, and `&mut T` use move ownership semantics.
- **Enforced Checks (`E0301`–`E0306`)**:
  - `E0301`: Use-after-move (including partial field moves out of non-Copy record fields).
  - `E0302`: Conflicting active shared (`&`) and exclusive (`&mut`) borrows, with Non-Lexical Lifetime (NLL) release at last borrow use.
  - `E0303`: Mutable borrow or mutation on an immutable binding.
  - `E0304`: Move or reassignment while a value is actively borrowed.
  - `E0305`: Moving an outer non-Copy binding or field across loop iterations.
  - `E0306`: Returning a local reference or capturing a borrowed reference inside `spawn`.
- **Scope Boundary**: No generic lifetime parameters (`'a`) exist; references are verified per-variable/per-scope without cross-function lifetime polymorphism.

---

## 4. Numeric & Runtime Trap Semantics

- `Integer` uses signed 64-bit integers (`i64`); `Float` uses IEEE 754 `f64`.
- Division (`/`) and modulo (`%`) on `Integer` use truncating signed division toward zero matching Rust/VM/WASM `i64.div_s` / `i64.rem_s`.
- Division/modulo by zero and failed `Assert` conditions trap/fail at runtime across VM, Native (`rustc`), WASM, and C99.
- **Overflow Caveat**: VM uses checked/wrapping semantics cleanly (`overflowing`/`wrapping` on Rust release); generated C99 inherits ISO C signed integer overflow UB if an external C compiler optimizes signed `int64_t` overflow without `-fwrapv`.
