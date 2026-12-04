# Syle Language Specification (Edition 2026 — Reference v1.0.0)

> See [`docs/COMPATIBILITY.md`](COMPATIBILITY.md) for feature stability tiers and [`docs/SECURITY.md`](SECURITY.md) for capability and host-boundary guarantees.

## 1. Lexical Structure & Terminators
- Statements end with `.` or `;` (or close naturally at block boundaries `}` / `End.`).
- Numeric literals: decimal integers (`500`, `1_000`), hex (`0xFF`), binary (`0b1010`), floats (`99.50`, `1.5e-2`). A trailing `.` after digits (e.g. `500.` or `99.50.`) is lexed as a statement terminator when not followed by digits.
- Comments: `// line`, `# line`, and nested `/* block */`.

## 2. Unified Expression Styles

### Controlled English
```syle
Let price be 500.
Let quantity be 4.
Calculate total as price multiplied by quantity.
Yield total.
```

### Conventional & Mathematical
```syle
price = 500.
quantity = 4.
total = price * quantity.
Yield total.
```

### Explicit Type Annotations
```syle
Let count be an integer with value 10.
let rate: Float = 0.15.
Let mutable sum be 0.
Define constant PI as 3.14159.
```

## 3. Ambiguity Guard
Free-form ungrammatical English sentences (e.g., `Make the application better.`) are deterministically rejected with diagnostic `E0105`. Syle never guesses program intent via AI or heuristic fallbacks.

## 4. Operators & Precedence (Lowest to Highest)
1. Pipeline: `|>`
2. Logical OR: `||`, `or`
3. Logical AND: `&&`, `and`
4. Relational (non-chaining): `==`, `!=`, `<`, `<=`, `>`, `>=`, `equals`, `is equal to`, `is not equal to`, `is less than`, `is greater than`, `is at least`, `is at most`
5. Range: `..`, `..=`
6. Additive: `+`, `-`, `plus`, `minus`
7. Multiplicative: `*`, `/`, `%`, `times`, `multiplied by`, `divided by`, `modulo`
8. Power (right-associative): `**`, `^`, `to the power of`
9. Unary: `-`, `+`, `!`, `not`, `Borrow`, `Mutably borrow`, `&`, `&mut`, `Move`, `Clone`, `Await`
10. Postfix: `(...)`, `[...]`, `.field`, `.method(...)`, `?`, `as <Type>`

## 5. Control Flow & Functions
- Conditional expression: `if cond then expr else expr`
- Conditional block: `If cond then: ... Else: ... End.` or `if cond { ... } else { ... }`
- Loops:
  - `While cond do: ... End.` / `while cond { ... }`
  - `Repeat n times: ... End.`
  - `For each item in collection do: ... End.`
  - `For i from start to end [inclusive] do: ... End.`
- Functions:
  - `Define function name(a: Integer, b: Integer) returning Integer: ... End.`
  - `To name given a: Integer, b: Integer returning Integer: ... End.`
  - `fn name(a: Integer, b: Integer) -> Integer { ... }`
- Pattern Matching, Guards & Destructuring:
  - `Match expr: case Pat [if|when cond] => ... End.` / `match expr { Pat [if|when cond] => { ... } }`
  - Destructuring in bindings and loops: `Let (a, (b, c)) be tup.`, `Let Point { x, y } be pt.`, `For each (k, v) in map do: ... End.`
  - Exhaustiveness is checked statically (`E0222`); guarded match arms do not count toward exhaustiveness coverage.

## 6. Types, Records, Choices, Traits & Modules
- Built-in primitives: `Integer`, `Float`, `Boolean`, `Character`, `String`, `Unit` (`nothing`). Explicit `as <Type>` casts are checked statically (`E0202`).
- Composites & generics: `List<T>`, `Map<K, V>`, `Set<T>`, `Tuple`, `Option<T>`, `Result<T, E>`, `Task<T>`, `Channel<T>`.
- Function types: `(T) -> U`, `(A, B) -> R`, `() -> U`. They may appear in parameter
  positions, so higher-order functions are first-class:
  ```syla
  fn select<T>(borrow items: List<T>, keep: (T) -> Boolean) -> List<T> { ... }
  let evens = select([1, 2, 3, 4], |n| n % 2 == 0).
  ```
  A closure argument learns its parameter types from the declared function type
  (bidirectional inference); explicit annotations on closure parameters are also
  accepted and checked.
- **Map keys are restricted to `String`, `Integer`, `Boolean` and `Character`**
  (`E0227`). Runtime map keys are canonical scalars; a `Float`, `List`, `Tuple`,
  record or choice key is rejected at compile time, including through an annotation
  such as `Map<Float, String>`. Use `Set` for other element types or encode the key
  as a `String`. (`Set<Float>` remains supported: `-0.0` and `0.0` are the same
  element because they compare equal.)
- Combinators & standard modules: `List` (`get`, `first`, `last`, `slice`, `fold`, `any`, `all`, `find`, `enumerate`, `zip`), `Option` (`ok_or`, `expect`), `Result` (`ok`, `err`, `expect`, `context`), `text::split_once`, and `std::path` (`join`, `basename`, `dirname`, `extension`, `normalize`).
- User-defined algebraic types & traits:
  - `Define record ... End.` / `record ...` / `struct ...`, `Define choice ... End.` / `choice ...` / `enum ...`, `impl [Trait for] Name { ... }` / `Implement [trait Trait for] Name with ... End.` (including methods on `Choice` types).
  - Traits & bounded generics: `trait Show { fn show(self) -> String. }` with optional default method bodies, `fn render<T: Show>(x: T)`, and `where T: A + B` clauses (`E0223`, `E0224`, `E0226`).
- Modules, Visibility & Aliases:
  - Contextual `public`/`pub` and `private`/`priv` modifiers on module declarations (`public fn`, `Define private function`, `public record`, `private constant`). Cross-module access to private items is rejected with `E0225`.
  - Qualified imports: `Use module helpers as h.` allows `h::fn_name(...)`, `h::Record { ... }`, `h::Choice::Variant(...)`, and type annotations `x: h::Record` while isolating identical names across distinct modules. Circular imports are rejected with `E0123`.
- Error propagation via `Result<T, E>` / `Option<T>` and `?`.

## 7. Ownership & Borrowing
- Primitives and shared references implement `Copy`; heap/composite values (`String`, `List`, `Map`, `Record`, `Choice`, `Channel`, `Task`, `&mut T`) use move semantics.
- Enforces: no use-after-move (`E0301`), exclusive mutable borrowing (`E0302`), mutability requirements and **no writes through a shared borrow** (`E0303`), no moves or field mutation while borrowed (`E0304`), loop-carried moves that are not reinitialized before the next iteration (`E0305`), and no dangling local reference returns (`E0306`).
- **Loop reinitialization.** `E0305` is control-flow-sensitive: a non-Copy value may be moved inside a loop when every continuing path (normal body completion and `continue`) reassigns it before the next iteration. `break` and `return` paths are not back edges, but their moved state merges into the state after the loop, so using a value moved on a `break` path is `E0301`. A move that is already in effect at loop entry is not a loop-carried move.
- **Implicit borrow at call sites.** Passing an owned value to a `borrow`/`mutably borrow`
  parameter borrows it for the call; the caller keeps ownership. Passing an existing
  `&T` to a `borrow` parameter reborrows it. There is no implicit clone and no
  implicit dereference of `&T` into `T`: call `Clone value` for an owned copy, or
  declare the parameter `borrow` (the `E0202` message states both options).
- **Reads through references.** Field access, indexing (`items[0]`), method calls and
  `for each` all read through a `&T`, so read-only helpers can take `borrow`
  parameters without forcing callers to `Clone`.
- **Writes through references** require `mutably borrow`; `fn poke(borrow p: Point) { p.x = 5. }` is rejected (`E0303`), while `mutably borrow` writes propagate to the caller.
- Borrows end at their last use (NLL), so `let view = Borrow items.` followed by no use of `view` does not block later mutation.
- **Execution model.** See [`EXECUTION_MODEL.md`](EXECUTION_MODEL.md). `spawn` creates a thread-backed `Task<T>`; `await` joins it; channels are unbounded FIFO queues. WebAssembly refuses concurrent programs unless the deterministic single-threaded profile is selected (`E0412`); C99 rejects concurrency at runtime.

## 8. Capability Security
External and host-interacting operations are governed statically and at runtime:
`Console` (default allowed, deniable), `FileRead`, `FileWrite`, `Network`, `SystemEnv`, `Process`, `PythonHost`, `Time`, `Concurrency`, `Ffi`.
Declare required capabilities explicitly with `Require capability FileRead, FileWrite.`. See [`docs/SECURITY.md`](SECURITY.md) for sandbox vs unsandboxed host boundaries (`PythonHost`, `Ffi`, `Process`).

## 9. Scoped Grammar Extensions
- Built-in domain extensions: `Use extension "finance" version "1.0".`, `Use extension "physics" version "1.0".`
- Custom scoped rules: `Extend grammar rule "double <x>" => x * 2.` (validated against core keyword and duplicate rule collisions `E0152`).

## 10. Dynamic C-ABI FFI, Python Bridge & Packages
- External C-ABI declarations (strictly gated by `Require capability Ffi.` and `[capabilities]` in `syle.toml`):
  - Conventional: `Extern "C" from "libname" fn add_i64(a: Integer, b: Integer) -> Integer.`
  - Controlled English: `Use foreign C function add_i64 from "libname" given a as Integer, b as Integer returning Integer.`
  - Supported C-ABI scalar/string types: `Integer` (`i64`), `Float` (`f64`), `Boolean` (`bool`), `Text`/`String` (`*const c_char`), `Unit` (`()`).
- Python JSON bridge (`std::py`, strictly gated by `Require capability PythonHost.` — full unsandboxed child host Python interpreter boundary):
  - `py::eval_json(code, input_json) -> Result<String, String>`
  - `py::call(module, func, args_json) -> Result<String, String>`
- Package management (`syle.toml` `[dependencies]` + `syle.lock`):
  - Local path dependencies (`[dependencies] name = { path = "../dep", version = "0.1.0" }`).
  - `syle pkg lock` writes deterministic SHA-256 `syle.lock`; `syle pkg audit` and compiler checks enforce transitive capability bounds against root `syle.toml`.

## 11. Numeric, Conversion & Equality Semantics (normative)

These rules are identical on the VM, the Rust-mediated native backend, the C99
backend and the WebAssembly backend, and are covered by
`crates/syle_cli/tests/semantic_edge_cases.rs`.

- `Integer` arithmetic (`+`, `-`, `*`, `**`) wraps modulo 2^64 (two's-complement).
  Wrapping is a specified result: `2 ** 63` is `-9223372036854775808`.
- `/` and `%` truncate toward zero; a zero divisor traps. `i64::MIN / -1` traps
  (result not representable); `i64::MIN % -1` is `0`.
- Integer `**` with a negative exponent traps; convert operands to `Float` to use
  fractional exponents. Exponentiation is O(log |b|) with wrapping multiplication.
- `Float` `/` by `0.0` traps; `Float` `%` is `fmod`; `Float` `**` is IEEE `pow`.
- `Float -> Integer` conversions (`to_int`, `as Integer`) reject NaN, infinities and
  values outside the `i64` range instead of saturating.
- `Integer -> Character` accepts only Unicode scalar values; surrogates
  (`U+D800..=U+DFFF`) and values above `U+10FFFF` are rejected.
- Structural equality is defined for lists and tuples (ordered), sets (cardinality
  plus membership), maps and records (by key, order-independent) and choices
  (choice name, variant name and payload). Characters order by scalar value.
- Match guards are evaluated left to right; a failing guard runs the arm's scope
  cleanup and falls through to the next arm.

## 12. Console Input

```syla
Require capability Console.
Use module std::sys.
Use module std::text.

Let mutable done be false.
While not done do:
    Let maybe be sys::read_line_opt("value: ").
    Match maybe:
        case Some(line) =>
            Match text::parse_int(line):
                case Ok(n) => Yield n * 2.
                case Err(msg) => Yield "invalid: " + msg.
            End.
        case None =>
            Set done to true.
    End.
End.
```

- `sys::read_line(prompt) -> String` strips the trailing CR/LF and returns `""` at
  end of input (compatibility behavior).
- `sys::read_line_opt(prompt) -> Option<String>` returns `None` at end of input and
  `Some(line)` otherwise, so redirected or piped input can be consumed until EOF.
  A final line without a trailing newline is still returned.
- Both require the `Console` capability (allowed by default, deniable). No
  declaration, operator or cast reads input implicitly, and parsing never grants
  a capability. Host I/O failures surface as runtime errors rather than empty
  strings.
- Redirection works unchanged: `printf '4\n6\n' | syle run program.syla`, and a
  `syle.toml` `[capabilities]` policy or `--deny-capability Console` produces
  `E0403` before any byte is read.

## 13. Function Values & Higher-Order Calls

- A function type is written `(T) -> U`, `(A, B) -> R` or `() -> U`. It is a
  distinct type from a tuple: `(Integer)` is `Integer`, `(Integer, Integer)` is a
  tuple, and only a following `->` makes it a function type.
- A value of function type may be called with `f(args...)`. Arity is checked
  statically (`E0208`) and argument types are checked against the signature.
- Closures (`|x| expr`) are function values. When a closure is passed to a
  parameter whose declared type is a function type, its parameters take the
  declared types (bidirectional inference), so generic higher-order functions need
  no annotations at the call site. An explicit annotation on a closure parameter is
  checked against the declared type.
- Function values are `Copy`. They may be stored in lists, passed to functions and
  returned, subject to the same capability rules as direct calls: calling a closure
  whose body performs a host operation requires the corresponding capability.
- Function types, closures and higher-order calls execute on all four backends.
  The C99 backend implements closures in its emitted runtime and, like WASM,
  rejects operations it cannot represent with an explicit diagnostic instead of
  miscompiling them. String `upper`/`lower` in C99 are limited to ASCII and
  fail explicitly on other text; every other string method follows UTF-8 rules.

## 14. Execution Profiles

- **VM and native** execute `spawn` bodies on real threads; `await` joins a task
  and `Channel` provides typed message passing.
- **WebAssembly** defines an explicit *deterministic single-threaded profile*. A
  `spawn` body executes inline before the task value is created, so the result is
  deterministic but not parallel. The compiler prints a warning on stderr whenever
  a WASM build contains tasks, so sequential execution is never presented as
  concurrency. Programs that depend on concurrent progress must run on the VM or
  native backend.
- **C99** has no task or channel runtime: such a program exits non-zero with
  `Unsupported builtin in C99 backend` instead of emulating concurrency.

### Channel element types

`Channel<T>` is generic and the element type is semantically meaningful:

- `channel()`, `Channel::new()` and `Channel::bounded(n)` are generic in `T`.
  Each call site gets its own element type variable, fixed by the first
  `send`/`try_send`/`send_result`, by an explicit annotation
  (`let ch: Channel<Integer> = ...`), by a declared parameter type, or by a
  declared return type.
- Once fixed, every send is checked against that element type (`E0202`) and
  `recv`, `recv_result` and `try_recv` yield that type (or `Result<...>` of it).
  A channel declared to carry `Integer` rejects a `String` payload; no implicit
  conversion exists.
- A freshly constructed channel that nothing constrains stays polymorphic, like
  an empty collection. It can flow to any `Channel<T>` declaration, and every
  send through that declaration is then checked against `T`.
- Runtime representations are type-erased. The static check is the guarantee;
  no runtime tag is added, because no dynamic boundary can observe a wrong
  payload through a checked program.
- `Channel<Any>` remains available as an explicit opt-out for heterogeneous
  payloads; it must be written deliberately.

### WebAssembly host exports

A compiled module exports `memory`, `_start`, and typed wrappers for every
**top-level function whose parameters and return value are all scalars**
(`Integer` → `i64`, `Float` → `f64`, `Boolean` → `i32`, `Unit` as a return
only). Each wrapper converts host values into the module's boxed values and
converts the result back, so a host receives the value it expects, not an
internal cell pointer. Functions taking or returning text, records, choices or
collections are not exported; they are callable only from SYLA code. `_start`
must be invoked once before calling exports, because it establishes the runtime
state the allocator uses.

## 15. Source Tooling: Lossless Formatting

- The frontend records every comment (`#`, `//`, `///`, `/* ... */`, including
  nested block comments) with its source span and whether it begins its own line.
  Comments are inert for type checking, ownership analysis, IR and execution.
- `syle fmt` re-emits the canonical layout and re-inserts each comment verbatim: an
  own-line comment is placed before the construct that follows it, at that
  construct's indentation; a trailing comment stays on the line of the statement it
  followed. Comments inside a single expression are placed adjacent to the
  enclosing statement; their text, order and meaning are preserved.
- Formatting is idempotent and semantics-preserving: canonical IR and program
  output are unchanged. The CLI re-parses the formatted text and refuses to publish
  output that does not parse or that lost comments.
- `--strip-comments` is the only way comments are dropped, and it is explicit.
  `--style` conversion (English/conventional rewriting) refuses commented sources
  because that rewrite does not preserve comment association.
- `--write` stages the validated result in `<file>.syla.fmt.tmp` and publishes it
  only after validation; a failed format never modifies the original file.
