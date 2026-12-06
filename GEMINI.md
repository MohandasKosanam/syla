# GEMINI.md — SYLA Language & Toolchain Guide

This file provides guidance for working in the **SYLA** (`.syla`) workspace.

## Project Overview

SYLA is a deterministic, human-oriented programming language implemented in zero-external-dependency Rust (Rust Edition 2024). It unifies **Controlled English**, **mathematical notation**, **conventional syntax**, and **hybrid combinations** on top of a single static type system, ownership/borrow/lifetime checker, capability security model, common register/CFG Intermediate Representation (IR), optimizer, bytecode VM, WebAssembly backend, native machine-code compiler, and Language Server.

Core design invariants:
- **Deterministic & AI-independent compiler**: Lexing, parsing, semantic analysis, ownership verification, IR lowering, optimization, codegen, and execution never invoke AI models or network calls.
- **Ambiguity rejection**: Free-form ungrammatical English is deterministically rejected (`E0105`, `E0107`) rather than guessed.
- **Equivalent semantics across syntax styles**: Controlled English, conventional, mathematical, and hybrid forms lower to the exact same normalized IR.
- **AI Isolation Boundary**: `crates/syla_ai_bridge` sits strictly outside the compiler pipeline; any candidate code it generates must pass `syla_lexer -> syla_parser -> syla_sema -> syla_safety` like hand-written code.
- **Zero external Rust dependencies**: All workspace crates use only the Rust standard library (`std`).

## Workspace Crates

| Crate | Path | Responsibility |
| --- | --- | --- |
| `syla_diagnostics` | `crates/syla_diagnostics` | `SourceMap`, `Span`, `LineCol`, structured `Diagnostic`/`DiagnosticBag`, human & JSON rendering |
| `syla_lexer` | `crates/syla_lexer` | Deterministic scanner for English words, operators, literals (decimal, hex `0x`, binary `0b`, float), and spans (`E0001`–`E0011`) |
| `syla_ast` | `crates/syla_ast` | Formatting-independent AST (`Program`, `Stmt`, `Expr`, `TypeExpr`, `SyntaxStyle`, `OwnershipMode`) |
| `syla_parser` | `crates/syla_parser` | Controlled English + conventional + math + hybrid parser, ambiguity rejection (`E0101`–`E0108`), scoped extensions (`E0150`–`E0152`) |
| `syla_types` | `crates/syla_types` | Static `Type` system (`Integer`, `Float`, `Boolean`, `Character`, `String`, `Unit`, `List`, `Map`, `Set`, `Tuple`, `Option`, `Result`, `Task`, `Channel`, `Record`, `Choice`, references, functions), unification (`TypeCtx`), and `Capability` enum |
| `syla_sema` | `crates/syla_sema` | Static type inference, symbol resolution, method checking, and static capability verification (`E02xx`, `E0401`, `E0402`) |
| `syla_safety` | `crates/syla_safety` | Move tracking, shared/exclusive borrow checking (`Borrow` / `Mutably borrow`), loop-move checks, dangling reference rejection, and scope-exit cleanup (`E0301`–`E0306`) |
| `syla_ir` | `crates/syla_ir` | Normalized register/CFG IR (`IrModule`, `IrFunction`, `BasicBlock`, `IrInstr`, `Terminator`) with explicit `Drop` instructions |
| `syla_opt` | `crates/syla_opt` | Semantics-preserving passes (`OptLevel::None` / `Standard`): constant folding, algebraic identities, branch simplification, DCE, unreachable block pruning |
| `syla_stdlib` | `crates/syla_stdlib` | Runtime `Value`, `RuntimePolicy` sandbox, builtin modules (`math`, `text`, `collections`, `fs`, `json`, `time`, `sys`, `net`, `concurrency`) |
| `syla_vm` | `crates/syla_vm` | Deterministic multi-threaded register IR virtual machine (`execute`) and `.syla` `Test` runner (`run_tests`) |
| `syla_codegen` | `crates/syla_codegen` | Rust-source native emitter (`native` + `rustc`), portable ISO C99 emitter (`c`/`native-c`), direct WebAssembly `.wasm`/`.wat` emitter (`wasm`), and C ABI header generator (`emit_c_header`) |
| `syla_ai_bridge` | `crates/syla_ai_bridge` | Isolated optional prompt-to-source interface (`OfflineRuleTranslator`, `suggest_and_verify`) gated by the deterministic compiler |
| `syla_lsp` | `crates/syla_lsp` | Zero-dependency JSON-RPC 2.0 LSP server (`run_stdio`, `handle_message`) with `publishDiagnostics`, `hover`, `definition`, `formatting`, and `syla.toml` awareness |
| `syla_cli` | `crates/syla_cli` | Unified `syla` binary (`init`, `run`, `check`, `build`, `emit`, `fmt`, `test`, `lsp`, `repl`, `assist`) and pure-std `syla.toml` manifest support (`manifest.rs`) |

## Diagnostic Code Taxonomy

- `E0001`–`E0011`: Lexical errors (unterminated comments/strings/chars, invalid escapes, numeric literal errors/overflows, unexpected characters)
- `E0101`–`E0110`: Syntax/parser errors (`E0101` missing `.`/`;` terminator, `E0105` unrecognized/ambiguous English statement, `E0107` ambiguous chained comparisons/ranges or nesting depth > 64, `E0110` deferred `Ask` syntax rejected)
- `E0120`–`E0122`: Local module loading/resolution errors and path-confinement escape rejection (`E0122`)
- `E0150`–`E0152`: Scoped grammar extension syntax, unknown extension, and keyword/duplicate collision errors
- `E0160`: Manifest edition mismatch between `.syla` `Edition` declaration and `syla.toml` `[package].edition`
- `E0201`–`E0221`: Semantic & type errors (undefined variables, type mismatches, immutability, unknown fields/methods, pattern/arity errors)
- `E0301`–`E0306`: Ownership, borrow, and lifetime safety (`E0301` use-after-move, `E0302` borrow conflict, `E0303` mutability required, `E0304` move while borrowed, `E0305` move inside loop, `E0306` dangling local reference return)
- `E0401`–`E0403`: Capability security (`E0401` missing required capability declaration, `E0402` invalid capability name, `E0403` runtime sandbox denial)

## Capability Security Model

Capabilities govern external and host operations statically (`Require capability ...`) and dynamically (`RuntimePolicy` / CLI `--deny-capability=...` / `syla.toml` policy):
`Console` (default allowed, deniable), `FileRead`, `FileWrite`, `Network`, `SystemEnv`, `Process`, `PythonHost`, `Time`, `Concurrency`, `Ffi`.

## Build, Test, and Verification Commands

```bash
# Run the full workspace test suite
cargo test --workspace

# Build the release CLI binary
cargo build --release --bin syla

# Run examples or conformance tests via the CLI
cargo run --bin syla -- run examples/01_four_styles.syla
cargo run --bin syla -- test conformance/spec_suite.syla
cargo run --bin syla -- check examples/03_types_records_choices.syla --diagnostic-format json
cargo run --bin syla -- build examples/01_four_styles.syla --target native -o app.exe
cargo run --bin syla -- build examples/01_four_styles.syla --target wasm -o app.wasm
```

## Testing Architecture

- `conformance/spec_suite.syla`: Native `.syla` language conformance suite executed by `syla test` and `syla_vm::run_tests`.
- `crates/syla_cli/tests/`: End-to-end integration tests, differential backend parity checks (`syla_vm` vs native binary vs `.wasm` in Node.js), adversarial compile-fail/compile-pass tests, project manifest/CLI tests, and LSP JSON-RPC stdio transcript tests.
- Differential WASM verification uses Node.js (`node`) providing the four `env` host imports: `syla_yield_i64`, `syla_yield_f64`, `syla_yield_bool`, and `syla_yield_str`.
