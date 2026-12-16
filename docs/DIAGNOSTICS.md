# SYLA Diagnostic Reference (`E0001`–`E0415`)

Every error produced by the SYLA compiler and toolchain has a stable diagnostic code, structured byte/line/column span, human-readable message, and machine-readable JSON representation (`--diagnostic-format json`).

---

## Lexical Errors (`E0001`–`E0011`)

| Code | Title | Cause |
| --- | --- | --- |
| `E0001` | Unterminated block comment | `/*` opened without a closing `*/`. |
| `E0002` | Invalid escape sequence | Unrecognized backslash escape in string literal. |
| `E0003` | Unterminated string literal | Double-quoted string missing closing `"`. |
| `E0004` | Invalid character escape | Invalid escape inside `'...'` char literal. |
| `E0005` | Empty or invalid character literal | Single quotes contained 0 or >1 characters. |
| `E0006` | Unterminated character literal | Missing closing `'`. |
| `E0007` | Invalid hexadecimal / binary literal | `0x` or `0b` prefix with no valid digits. |
| `E0008` | Integer literal overflow | Integer literal exceeds signed 64-bit bounds. |
| `E0009` | Invalid float exponent | Scientific notation `e`/`E` without exponent digits. |
| `E0010` | Invalid floating-point literal | Multi-dot number (`1.2.3`) or unparseable float. |
| `E0011` | Unexpected character | Unrecognized source character outside strings/comments. |

**Example (`E0010`):**
```syla
// Bad:
Let bad be 12.5.0.

// Good:
Let good be 12.5.
```

---

## Syntax, Module, Extension & Edition Errors (`E0101`–`E0160`)

| Code | Title | Cause |
| --- | --- | --- |
| `E0101` | Missing statement terminator | Statement missing `.` or `;`. |
| `E0102` | Invalid edition declaration | Malformed `Edition` year. |
| `E0103` | Invalid grammar extension directive | Missing extension name or version string. |
| `E0104` | Unexpected token / syntax error | Malformed declaration, block, or parameter list. |
| `E0105` | Unrecognized or ambiguous English phrase | Free-form ungrammatical English rejected rather than guessed. |
| `E0106` | Unclosed block | `End.` or `}` expected before EOF. |
| `E0107` | Ambiguous precedence / nesting exceeded | Chained comparisons (`a < b < c`), chained ranges (`1..5..10`), or nesting depth > 64. |
| `E0108` | Unexpected token in expression | Incomplete or invalid expression syntax. |
| `E0110` | Deferred `Ask` syntax unsupported | Experimental `Ask` statement is deferred from Edition 2026; use `Require capability Console.` + `sys::read_line(prompt)`. |
| `E0120` | Module / dependency load error | I/O error reading imported `.syla` file, ambiguous `.syla`/`.syl` duplicate module files, or dependency resolution failure. |
| `E0121` | Module not found | `Use module ...` path does not resolve locally, in `[paths].module_paths`, or in `[dependencies]`. |
| `E0122` | Module path escapes permitted root | `Use module ...` contains `..`/rooted segments or canonicalizes outside project/search/dependency roots (enforced in CLI and LSP). |
| `E0123` | Circular module dependency | Recursive `Use module ...` imports form a cycle across `.syla` files. |
| `E0150` | Invalid grammar extension syntax | Malformed `Extend grammar rule "..." => ...`. |
| `E0151` | Unknown grammar extension | Unregistered `Use extension "..."` bundle. |
| `E0152` | Ambiguous grammar extension | Rule collides with core keyword or duplicate rule. |
| `E0160` | Edition mismatch | `.syla` `Edition` differs from `syla.toml` `[package].edition`. |
| `W0001` | Deprecated `.syl` source extension | Explicit legacy `.syl` input or fallback module resolved; migrate file extension to `.syla`. |

**Examples (`E0105`, `E0107`, `E0160`):**
```syla
// Bad (E0105):
Make the total bigger cleanly.

// Good:
Calculate total as total + 1.

// Bad (E0107):
Let ok be 1 < x < 10.

// Good:
Let ok be 1 < x and x < 10.
```

---

## Semantic & Static Type Errors (`E0201`–`E0227`)

| Code | Title | Cause |
| --- | --- | --- |
| `E0201` | Undefined variable / symbol path | Identifier or path has no visible declaration. |
| `E0202` | Type mismatch / incompatible types | Mismatched operand, binding, return, cast, or generic element type. |
| `E0205` | Cannot reassign immutable variable | Attempt to assign to a `Let x` (non-`mutable`) binding. |
| `E0206` | Cannot reassign constant | Attempt to assign to a `Constant` / `const` binding. |
| `E0208` | Wrong number of arguments | Call arity mismatches function or method parameter count. |
| `E0209` | Uncallable expression | Attempt to invoke a non-function value. |
| `E0210` | Unknown type | Unrecognized type annotation or `impl` target type. |
| `E0211` | Unknown field / method | Accessed nonexistent field, tuple index, or method. |
| `E0212` | Cannot index into type | Indexing applied to a type other than `List`/`Map`/`String`. |
| `E0213` | `Return` outside of function | `Return` used at module top level. |
| `E0214` | Expression is not iterable | Non-collection passed to `For each`. |
| `E0215` | Loop control outside loop | `Break` or `Continue` outside any loop body. |
| `E0216` | Unknown choice variant | Referenced variant does not exist on the `Choice` type. |
| `E0217` | Missing record field | Record literal omitted a declared field. |
| `E0218` | Empty `match` expression | `Match` block contains zero arms. |
| `E0219` | Invalid `?` propagation target | `?` used outside `Option`/`Result`-returning function or on non-`Option`/`Result`. |
| `E0220` | Invalid `await` target | `Await` applied to non-`Task<T>` expression. |
| `E0221` | Pattern arity mismatch | Variant pattern binding count does not match variant payload. |
| `E0222` | Non-exhaustive `match` expression | `Match` arms do not cover all variants or lack a catch-all `_` arm. |
| `E0223` | Invalid trait implementation | `impl Trait for Type` omits required methods, has mismatched signatures, or defines unknown trait methods. |
| `E0224` | Trait bound not satisfied | Type argument passed to a generic function or type does not implement the required trait bound. |
| `E0225` | Private module item is inaccessible | Item marked `private` / `priv` accessed outside its defining module. |
| `E0226` | Duplicate declaration | Duplicate trait, type, function, or trait implementation declaration in scope. |
| `E0227` | Unsupported map key type | `Map<K, V>` or a map literal uses a key type other than `String`, `Integer`, `Boolean` or `Character` (for example `Float`, a tuple, a record); map keys are canonical scalars at runtime. |
| `E0232` | Cannot duplicate a foreign handle | `Clone` applied to a `Handle` or to a container/record that contains one. A handle identifies exactly one foreign resource and must be consumed once. |

**Example (`E0205`):**
```syla
// Bad:
Let count be 1.
Set count to 2.

// Good:
Let mutable count be 1.
Set count to 2.
```

---

## Ownership, Borrow & Lifetime Errors (`E0301`–`E0308`)

| Code | Title | Cause |
| --- | --- | --- |
| `E0301` | Use of moved value / field | Variable or record field read/moved after ownership transfer. |
| `E0302` | Conflicting borrow | Mutable borrow/mutation while shared or exclusive borrow is active. |
| `E0303` | Mutability required | Attempt to `Mutably borrow` or mutate an immutable binding. |
| `E0304` | Move while borrowed | Attempt to move/consume or reassign a currently borrowed value. |
| `E0305` | Loop move is not restored | A non-Copy variable or field is moved inside a loop and not reinitialized on every continuing path (`continue` or normal body completion) before the next iteration. A move already in effect at loop entry is not reported. |
| `E0306` | Dangling reference escape | Returning a local reference or capturing a reference in `spawn`. |
| `E0307` | Foreign handle crosses into `spawn` | A `Handle` (or a type containing one) is captured by `spawn`. Foreign libraries have not declared their resources thread-safe, so a handle must stay on its owning task. |
| `E0308` | Reactive signal crosses into `spawn` | A `Signal<T>` is captured by `spawn`. Reactive evaluation and invalidation are serialized on the owning VM, so cross-task use has no deterministic propagation order. |

**Example (`E0301` & `E0305`):**
```syla
// Bad (E0301):
Let items be [1, 2, 3].
consume(items).
Yield items.

// Good:
Let items be [1, 2, 3].
consume(Clone items).
Yield items.

// Bad (E0305): `items` is moved and never restored before the loop repeats.
For i from 1 to 3 inclusive do:
    let batch = items.
    Yield len(batch).
End.

// Good (E0305 discharged): ownership is restored on the continuing path.
Let mutable items be [1, 2, 3].
For i from 1 to 3 inclusive do:
    items = step(items).
End.
```

---

## Capability Security & Sandbox Errors (`E0401`–`E0403`)

| Code | Title | Cause |
| --- | --- | --- |
| `E0401` | Missing required capability | Calling `fs::*`, `net::*`, `sys::*`, `py::*`, `time::*`, `Channel::new`, or `Extern "C"` without required `Require capability ...` (`FileRead`, `FileWrite`, `Network`, `SystemEnv`, `Process`, `PythonHost`, `Time`, `Concurrency`, `Ffi`, or `Console`) or outside `syla.toml` `[capabilities].allow`. |
| `E0402` | Unknown security capability | Unrecognized capability name in `Require capability ...` or `syla.toml`. |
| `E0403` | Capability denied by sandbox / audit | Capability blocked by `syla.toml` `[capabilities].deny`, `--deny-capability`, or a transitive `[dependencies]` capability policy violation. |
| `E0412` | Unsupported WebAssembly execution profile | A program using `spawn`, `await` or channels is built for `wasm`/`wat` without `--execution-profile single-threaded`, or with `--execution-profile concurrent`, which WebAssembly cannot provide. |
| `E0413` | Unsupported foreign ABI | A foreign declaration names an ABI other than `C` (for example `Extern "stdcall" ...`), which has no defined contract. Only the `C` ABI is supported. |
| `E0414` | Unsupported foreign ABI type | A foreign parameter or return type has no defined C representation (`List`, `Map`, `Set`, `Option`, `Result`, `Record`, `Choice`, `Character`, `Task`, `Channel`, ...). Supported: `Integer`, `Float`, `Boolean`, `Text`/`String`, and `Unit` as a return type. Previously such a signature was silently lowered to an integer word. |
| `E0415` | Unconfined foreign library path | A foreign declaration names an empty library path, a bare library name (which would be resolved through the host loader search order), or a path containing a `..` component. Use an absolute path or an explicit `./`-relative path. |
| `E0416` | Host operation unavailable in the browser playground | The browser WebAssembly profile cannot execute C `Extern` foreign functions or `std::py` Python host calls. Use the `syla` CLI or `syla playground` server for those programs; no WASM artifact is emitted. |

**Example (`E0401`):**
```syla
// Bad:
Let txt be fs::read_file("data.txt").

// Good:
Require capability FileRead.
Let txt be fs::read_file("data.txt").
```

## Internal Compiler Errors (`E0900`)

| Code | Title | Cause |
| --- | --- | --- |
| `E0900` | Internal compiler error | The Common IR produced by lowering and optimization failed structural verification. Always a compiler defect, never a program error. |

Structural verification runs after every successful compilation, before any
backend consumes the module (`crates/syla_ir/src/verify.rs`). It checks that the
module has functions, that `main` is a valid index, that function and block ids are
unique, that every branch and jump targets a block of the same function, that
every register operand lies inside the declared frame, that the frame can hold the
declared parameters and captures, and that symbolic names used by calls, records,
variants, fields, closures and spawns are not empty.

Each violation is reported with the function name and the offending block or
register. The module is then abandoned: no backend, formatter or exported artifact
is produced from a module that failed verification, so one backend can never
silently accept what another would trap on.

**Example (`E0900`):**
```
error[E0900]: Internal compiler error
  = lowered IR is malformed: fn `main`: bb0: register r7 is outside the declared frame of 5 registers
  = note: This is a compiler defect, not a problem with your program. Please report
          it with the program and the compiler version (`syla --version`).
```
