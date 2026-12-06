# Syle Evolution Baseline Record

> **Identity note (SYLA-IDENTITY-001):** this record predates the SYLA identity migration. Commands, crate names, environment variables and project file names quoted below are the historical `syle` spellings that were actually executed at the time. Current equivalents use `syla` — see `docs/IDENTITY_MIGRATION.md`.

**Date:** 2026-12-03  
**Workspace:** `C:\Users\mohan\Downloads\syla`  
**Verified Branch:** `syle-autonomous-correction` (cleanly branched from `e7c8b19`)  
**Verified Baseline Checks:**
- `cargo clippy --workspace --all-targets -- -D warnings`: `exit 0` (0 warnings)
- `cargo test --workspace --no-fail-fast`: `exit 0` — **116 passed, 0 failed, 0 ignored**

---

## 1. What Is Actually Implemented
- Deterministic lexer & multi-dialect parser (`English`, `Conventional`, `Mathematical`, composable statement-by-statement) lowering to a single `Program` AST (`E0105` ambiguity rejection, `E0107` precedence/depth > 64 guard, `E0110` explicit deferral of `Ask`).
- Static type system (`syle_types`) with primitives, `List`, `Map`, first-class `Set`, `Tuple`, `Option`, `Result`, `Task`, `Channel`, user `Record`/`Choice`, function values, and `Capability` enum (including isolated `PythonHost` and `Console`).
- NLL-capable move/borrow checker (`syle_safety`: `E0301`–`E0306`) covering partial field moves and `spawn` captures.
- Normalized Register/CFG IR (`syle_ir`) + optimizer (`syle_opt`) + multi-threaded VM (`syle_vm`).
- Handwritten direct WASM 1.0 binary emitter (`syle_codegen::wasm` verified via Node.js), Rust-source native emitter (`native.rs` via `rustc`), and ISO C99 emitter (`c99.rs`).
- Unified builtin registry (`syle_sema::lookup_builtin_function`), CLI/LSP `E0122` module confinement, hardened HTTP dev playground, SHA-256 `syle.lock`, and pure-`.syl` `selfhost/` frontend.

## 2. What Is Partially Implemented
- **`as` Casts (`ExprKind::Cast`)**: Parsed and lowered cleanly, **but `syle_sema` does not reject invalid source->target casts statically**.
- **Modules & Aliases (`Use module ... as alias.`)**: `alias` is stored in AST, **but CLI/LSP flattens imported modules without alias namespacing, private symbol boundaries, or cycle detection vs diamond deduplication**.
- **Generic `impl` Blocks**: Generic records/choices exist, **but `impl Box<T>` methods do not substitute type parameters cleanly**.
- **C99 & WASM Feature Parity**: Several list/text/result combinators exist in VM/Native **but are absent or partial in WASM/C99**; C99 runtime execution cannot run locally because no C compiler is on host `PATH`.

## 3. What Is Claimed But Not Proven
- Local C99 runtime execution (verified structurally locally; CI enforces Linux/macOS C execution via `SYLE_REQUIRE_CC=1`).
- Live `py::*` execution in this Windows environment (only Windows Store Python stub exists on `PATH`; capability gates and isolation are proven).
- Full end-to-end self-hosting (`selfhost/` is a frontend bootstrap prototype only, not self-compiling `syle_sema`/`syle_safety`/`syle_codegen`).

## 4. What Is Missing for an Advanced General-Purpose Language
1. **Traits / Interfaces & Bounded Polymorphism (`trait`, `impl Trait for Type`, `<T: Trait>`).**
2. **Static `Match` Exhaustiveness Checking, Guards, Tuple/Record Destructuring (`let (a, b) = ...`, `match` tuples/blocks).**
3. **Borrow-Safety Soundness Holes:** Indirect borrow alias tracking (`let r = Borrow local; let r2 = r; Return r2;` evading `E0306`), method signature borrow checking in `syle_safety`, and `ForEach` element slot typing.
4. **Real Module Scoping & Visibility:** Module aliases (`alias::sym`), `public`/`private` enforcement, circular import diagnostics (`E0123`), and duplicate top-level declaration diagnostics (`E0226`).
5. **Richer Stdlib Combinators & Safe Operations:** `List` bounds-safe `.get()`, `.first()`, `.last()`, `.slice()`, `.fold()`, `.any()`, `.all()`, `.find()`, `.enumerate()`, `.zip()`; `Option.ok_or()`, `.expect()`; `Result.ok()`, `.err()`, `.expect()`, `.context()`; pure-std `std::path` helpers and `text::split_once`.
6. **Shared Compiler Abstractions & Developer Experience:** Unifying CLI/LSP path confinement into `syle_diagnostics`, REPL multiline + `:type`/`:ir`, LSP `documentSymbol` + `references`.

## 5. Priority Resolution Order
1. Resolve static safety & semantic blockers first (`Cast` validation, borrow alias / indirect `Return` `E0306` escape fixes, exhaustiveness checking).
2. Add Traits/Interfaces + bounded generics + generic `impl` substitution cleanly in AST -> Sema -> IR.
3. Add Tuple/Record destructuring + match guards/blocks + rich collection & Result/Option combinators across VM, Native, WASM, and C99.
4. Upgrade module namespacing (`alias::`), `public`/`private` visibility, cycle detection (`E0123`), shared CLI/LSP path confinement, `std::path`, REPL, and LSP `documentSymbol` / `references`.
5. Update specs, grammar, examples, conformance, and verify everything end-to-end.
