# SYLA Language Semantics Reference

This document summarizes the static type rules, evaluation semantics, ownership checks, and known cross-backend edge cases enforced by the SYLA compiler (`crates/syla_sema`, `crates/syla_safety`, `crates/syla_ir`).

---

## 1. Static Type System (`syla_types`)

- **Primitives**: `Integer` (`i64`), `Float` (`f64`), `Boolean`, `Character` (Unicode scalar), `String`, `Unit`.
- **First-class Built-in Composites**: `List<T>`, `Map<K, V>`, `Set<T>` (`Type::Set`), `Tuple`, `Option<T>`, `Result<T, E>`, `Task<T>`, `Channel<T>`.
- **User-Defined Types, Traits & Casts**: `Record` (product type) and `Choice` (tagged sum type) both support generic type parameters, `impl` methods, and `trait` implementations (`impl Trait for Type` / `Implement Trait for Type`) with optional default method bodies and `<T: TraitA + TraitB>` / `where` bounds (`E0223` missing/mismatched trait method, `E0224` unsatisfied trait bound, `E0226` duplicate trait/impl). Built-in type names (`Set`, `List`, `Map`, `Option`, `Result`, `Task`, `Channel`, primitives) are reserved (`E0210`). Explicit `expr as TargetType` casts are statically verified for compatible numeric/text/unit conversions (`E0202`).
- **Destructuring & Match Exhaustiveness**: Recursive patterns (tuples, records, `Choice`/`Option`/`Result` variants, literals, wildcards) work across `match` arms, `Let` bindings, and `for`/`For each` loops. Unguarded `match` arms are statically checked for exhaustiveness (`E0222`), including nested variant/boolean/unit coverage; arms with `if`/`when` guards conservatively do not contribute to exhaustiveness.
- **Module Visibility, Isolation & Cycles**: Module-level declarations accept contextual `public`/`pub`/`private`/`priv` visibility (`E0225` rejects cross-module access to private items). Same-named symbols across aliased modules (`Use mod_a as a.`, `Use mod_b as b.`) are canonically disambiguated per `FileId`, while DFS cycle detection rejects circular imports with `E0123` while permitting diamond DAGs.
- **`Type::Any` Escape Hatch Notice**: Certain generic stdlib wrappers (`channel`, `join`, `Option::map` callback outputs in LSP signatures) unify permissively with `Type::Any` during inference; explicit type annotations are recommended for strict contracts.

---

## 2. Syntax Equivalence & Lowering Invariant

`syla_ast::SyntaxStyle` models three lexical/syntactic surface forms (`English`, `Conventional`, `Mathematical`) that programmers can mix statement-by-statement ("hybrid") inside one program:
- All forms lower into identical AST constructs and identical normalized Register/CFG IR (`syla_ir`).
- Ungrammatical English (`E0105`), chained relational comparisons (`1 < x < 10`, `E0107`), chained ranges (`1..5..10`, `E0107`), and parser nesting depth > 64 (`E0107`) are deterministically rejected rather than guessed.

---

## 3. Ownership, Moves & NLL Borrow Semantics (`syla_safety`)

- **Copy vs Move**: Primitives, shared references (`&T`), function values, and tuples/`Option`/`Result` composed solely of Copy types implement bitwise copy semantics. `String`, `List`, `Map`, `Set`, `Record`, `Choice`, `Task`, `Channel`, and `&mut T` use move ownership semantics.
- **Enforced Checks (`E0301`–`E0306`)**:
  - `E0301`: Use-after-move (including partial field moves out of non-Copy record fields).
  - `E0302`: Conflicting active shared (`&`) and exclusive (`&mut`) borrows, with Non-Lexical Lifetime (NLL) release at last borrow use.
  - `E0303`: Mutable borrow or mutation on an immutable binding.
  - `E0304`: Move or reassignment while a value is actively borrowed.
  - `E0305`: Moving an outer non-Copy binding or field inside a loop without restoring ownership on every continuing path (normal completion and `continue`). `break`/`return` states merge into the post-loop state; a move already in effect at entry is not a loop-carried move.
  - `E0306`: Returning a local reference or capturing a borrowed reference inside `spawn`.
- **Scope Boundary**: No generic lifetime parameters (`'a`) exist; references are verified per-variable/per-scope without cross-function lifetime polymorphism.

---

## 4. Numeric & Runtime Trap Semantics

- `Integer` uses signed 64-bit integers (`i64`); `Float` uses IEEE 754 `f64`.
- **Total integer arithmetic:** `+`, `-`, `*` and integer `**` are defined modulo 2^64 (two's-complement wrapping). `2 ** 63` is therefore `-9223372036854775808` on every backend. This is a specified result, not an implementation accident.
- **Division and remainder:** `/` and `%` truncate toward zero (Rust/VM/WASM `i64.div_s` / `i64.rem_s`). A zero divisor traps. `i64::MIN / -1` traps with "signed integer division overflow" because the result is not representable; `i64::MIN % -1` is `0`.
- **Integer power:** `a ** b` uses O(log |b|) binary exponentiation with wrapping multiplication, so large exponents have defined results. A negative exponent traps: an `Integer` operation never silently produces a `Float`; convert the operands to `Float` instead.
- **Floating point:** `/` by `0.0` traps (consistent with integer division); `%` is `fmod`; `**` is IEEE `pow`.
- **Conversions:** `Float -> Integer` (`to_int`, `as Integer`) rejects NaN, infinities and values outside `[i64::MIN, i64::MAX)` with a runtime error rather than saturating. `Integer -> Character` (`as Character`) accepts only Unicode scalar values (`U+0000..=U+D7FF`, `U+E000..=U+10FFFF`); surrogates and out-of-range integers are rejected.
- Division/modulo by zero, the traps above, and failed `Assert` conditions fail at runtime across VM, Native (`rustc`), WASM and C99 with non-zero exit status.
- Non-finite `Float` constants (produced by constant folding) are emitted as `f64::NAN`/`f64::INFINITY` in generated Rust and as `<math.h>` `NAN`/`INFINITY` in generated C99, so they compile on MSVC and rustc alike.

## 5. Equality, Ordering & Collections

- Lists and tuples compare element-wise in order; nested composites compare structurally.
- Sets compare by cardinality plus membership: insertion order is irrelevant and duplicates are rejected at insertion time (`insert` returns `false`).
- Maps and records compare by key, independent of iteration or insertion order. Stringified map keys iterate in deterministic sorted order, so `keys()`, `values()` and `entries()` are reproducible across runs and backends.
- Choices compare by choice name, variant name and payload, so identical variant names from different choices are not equal.
- `Character` values compare by Unicode scalar value (`'A' < 'a'`); `String` values compare lexicographically by bytes.
- The same evaluation order applies on every backend: guards are evaluated left to right in source order, a failing guard discards its arm bindings (scope drops run) and falls through to the next arm, and short-circuit `and`/`or` never evaluate the right operand when the left determines the result.

## 6. Console Input

- `sys::read_line(prompt) -> String` reads one line, strips the trailing CR/LF, and returns `""` at end of input (compatibility behavior).
- `sys::read_line_opt(prompt) -> Option<String>` distinguishes end of input from an empty line: `None` at EOF, `Some(line)` otherwise, including a final line without a trailing newline.
- Both require the `Console` capability, which is allowed by default and may be denied (`--deny-capability Console`, `syla.toml`), producing `E0403`. No declaration or expression reads input implicitly.
- On WebAssembly the host import `env.syla_read_line(prompt_ptr, prompt_len, out_ptr, out_cap)` returns the byte count or a negative value at EOF; a program that never calls an input builtin does not import it.

## 7. Reference Reads, Map Keys & Formatting Invariants

- **Read-through references.** A `&T` may be read like a `T`: field access, list/map
  indexing, method calls and `for each` dereference the reference for reading.
  This lets helpers take `borrow` parameters while callers keep ownership.
- **No writes through shared borrows.** Assigning a field whose root has type
  `&T` is `E0303`. `&mut T` (from `mutably borrow`) may write, and the write is
  visible to the caller.
- **Borrowed roots are protected.** Field assignment, compound assignment and
  indexed assignment all resolve the root binding before checking active borrows
  (`E0304`). This closes the earlier hole where `p.x = 1.` bypassed the check that
  `let view = Borrow p.` had established.
- **Map key contract.** Keys are canonical scalars (`String`, `Integer`, `Boolean`,
  `Character`); other key types are `E0227` at compile time. Consequently map
  equality, lookup and iteration order are total and reproducible. Sets are not
  restricted: `Set<Float>` uses value equality, so `-0.0` and `0.0` are one element.
- **Formatting fidelity.** The lexer captures comments as side trivia; the formatter
  re-anchors them onto statement spans and never discards them. Formatting must
  preserve canonical IR, program output, ownership modes and punctuation, and must
  be idempotent; the CLI verifies this before writing.
- **Higher-order inference.** A closure passed to a `(T) -> U` parameter is checked
  against that signature, so `select(ledger, |txn| txn.amount > 100)` infers
  `txn: Txn` from the list argument instead of guessing.
