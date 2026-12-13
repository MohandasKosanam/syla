# SYLA Compiler & Toolchain Architecture

## Compilation Pipeline

```
  Source (.syla) + optional syla.toml (upward discovery)
       │
       ▼
  syla_lexer       ──▶ Token stream with exact byte spans
       │
       ▼
  syla_parser      ──▶ Formatting-independent AST (rejects ambiguity; expands scoped rules)
       │
       ├──▶ Local module resolution (`Use module ...` across base dir + `[paths].module_paths`, cycle detection `E0123`, shared `syla_diagnostics` root confinement `E0122`)
       ├──▶ Manifest edition check (`E0160` if `Edition` differs from `[package].edition`)
       │
       ▼
  syla_sema        ──▶ Static type inference, traits & bounded generics (`E0223`–`E0224`), exhaustive match (`E0222`), module visibility (`E0225`), capability checking (`E0401`/`E0402`)
       │               + `syla.toml` `[capabilities]` allow/deny policy validation (`E0401`/`E0403`)
       ▼
  syla_safety      ──▶ Ownership, move, borrow, and lifetime verification (`E0301`–`E0306`)
       │
       ├──────────────────────────────────────────────────────┐
       ▼                                                      ▼
  syla_ir          ──▶ Normalized Register/CFG IR         syla_lsp
       │               with explicit `Drop` instructions  (JSON-RPC 2.0 over stdio:
       ▼                                                   publishDiagnostics, hover,
  syla_opt         ──▶ Semantics-preserving optimization   definition, formatting)
       │               (folding, algebraic IDs, DCE, CFG prune)
       │
       ├──▶ syla_vm       (Deterministic multi-threaded VM & `Test` runner)
       ├──▶ syla_codegen  (Native Rust-source emitter + `rustc` invocation, `RUST_MIN_STACK=256 MB`)
       ├──▶ syla_codegen  (Portable ISO C99 emitter + optional host `cc`/`clang`/`gcc`/`cl`)
       ├──▶ syla_codegen  (Direct x86-64 PE32+/ELF64/COFF emitter, verified core subset)
       ├──▶ syla_vm       (Validated `.sylabc` bytecode writer and bytecode VM)
       ├──▶ syla_codegen  (Direct WebAssembly 1.0 `.wasm` binary & `.wat` text emitter)
       └──▶ syla_codegen  (C ABI `.h` header for external FFI interoperability)
```

## Project Manifest (`syla.toml`) & CLI Integration (`syla_cli`)

Project discovery and configuration are implemented without external dependencies in `crates/syla_cli/src/manifest.rs` and wired into `crates/syla_cli/src/pipeline.rs` and `crates/syla_cli/src/main.rs`:

- **Scaffolding (`syla init <name>`)**: Generates `syla.toml`, `src/main.syla`, `tests/basic_test.syla`, and `.gitignore`.
- **Upward Manifest Discovery (`SylaManifest::discover`)**: `syla run`, `syla check`, `syla build`, and `syla test` walk upward from the target file or current working directory to locate `syla.toml`. Standalone `.syla` files outside a manifest project preserve default compiler behavior.
- **Manifest Schema**:
  - `[package]`: `name`, `version`, `edition` (currently `"2026"`, verified against `Edition <year>.` with `E0160`), and `entry` (default `"src/main.syla"`).
  - `[paths]`: `module_paths` (also accepts `paths` / `search_paths`, default `["src"]`) searched when resolving `Use module ...` imports.
  - `[capabilities]`: Static and runtime sandbox enforcement via `allow` (optional allowlist — capabilities outside `allow` fail statically with `E0401`) and `deny` (explicit denylist overriding `allow` with `E0403`), applied onto `RuntimePolicy` during `syla run` and `syla test`.

## Language Server (`crates/syla_lsp`)

`crates/syla_lsp` provides a zero-external-dependency Language Server Protocol (LSP) server exposed both via `syla lsp` (Content-Length framed JSON-RPC 2.0 over stdio via `run_stdio()`) and a testable pure message handler (`handle_message(&mut LspServerState, &str) -> Vec<String>`):

- **Internal Modules**:
  - `json`: Zero-dependency JSON parser and serializer (`JsonValue`, `parse_json`).
  - `position`: 0-based UTF-16 `LspPosition` / `LspRange`, `LineIndex`, `apply_content_changes` (full and incremental edits), and `file://` URI path normalization.
  - `analysis`: Runs `syla_lexer`, `syla_parser`, local module resolution across open editor buffers, disk, and `syla.toml` `module_paths`, `syla_sema`, `syla_safety`, and `syla.toml` capability/edition enforcement. Builds `SymbolIndex` for `textDocument/hover` (inferred static type, mutability, ownership semantics, required capabilities) and `textDocument/definition` (local & imported symbols).
  - `formatter`: Canonical precedence-preserving AST formatter supporting `textDocument/formatting`.
- **Supported Protocol Methods**:
  - Lifecycle & document sync: `initialize`, `initialized`, `shutdown`, `exit`, `textDocument/didOpen`, `textDocument/didChange`, `textDocument/didClose`.
  - Language features: `textDocument/publishDiagnostics`, `textDocument/hover`, `textDocument/definition`, `textDocument/references`, `textDocument/documentSymbol`, `textDocument/formatting`, `textDocument/completion`, `textDocument/codeAction`, `textDocument/rename`.
- **Interactive REPL (`syla repl`)**: Supports multiline brace and `End.` block accumulation plus `:type <expr>`, `:ir [stmt]`, `:caps`, `:clear`, `:help`, and `:quit` commands.

## Developer Ecosystem (`syla doc`, `syla graph`, `editors/vscode/`)

- `syla doc <path>`: Parses `.syla` modules and `syla.toml`, extracting leading `///`/`//` doc comments, `Record`/`Choice` definitions, typed signatures, and capability declarations/inferences into Markdown.
- `syla graph <file.syla>`: Recursively resolves local `Use module` imports and capability usage into a Mermaid `flowchart LR` dependency diagram.
- `editors/vscode/`: Zero-dependency VS Code extension with TextMate syntax highlighting (`syntaxes/syla.tmLanguage.json`), language configuration, and stdio JSON-RPC client for `syla lsp`.

## Self-Hosting Frontend Bootstrap (`selfhost/`)

SYLA includes a pure-`.syla` modular **compiler frontend** under `selfhost/` using explicit `FileRead` and `SystemEnv` capabilities (compiled by the Rust toolchain as Stage 0):

- `selfhost/token.syla`: Token types and case-insensitive keyword classification.
- `selfhost/lexer.syla`: Deterministic scanner supporting comments, strings/escapes, chars, hex (`0x`), binary (`0b`), floats, multi-char operators, and statement periods.
- `selfhost/ast.syla`: Arena/index-backed AST definitions (`AstExpr`, `AstStmt`, `AstRecordDef`, `AstChoiceDef`, `AstProgram`).
- `selfhost/parser.syla`: Recursive-descent and precedence-climbing parser supporting Controlled English, mathematical expressions, conventional syntax, functions, `if`/`else`, `Record`/`Choice`/`Match`, and deterministic ambiguity rejection (`E0105`).
- `selfhost/ir.syla`: Normalized Register/CFG IR generator emitting `; capabilities: [...]`, `fn ... [regs=...]`, `bb*`, IR instructions, and scope-exit `Drop`s.
- `selfhost/main.syla`: CLI entrypoint reading a target `.syla` file via `sys::args()` + `fs::read_file()` and emitting canonical SYLA Common IR to stdout across both `syla run` (VM) and `syla build --target native`.

## Self-Hosted Compiler (`selfhost/syla0/compiler.syla`)

`selfhost/syla0/compiler.syla` is the self-hosted compiler used by
`scripts/bootstrap.sh`. It contains its own lexer, parser, semantic checker,
ownership and capability analysis, typed CFG IR, optimizer and backends
(C99, WAT/WASM, bytecode), plus a SYLA/0 corpus of 81 cases (positive programs
and negative diagnostics).

Bootstrap chain and verified result (2026-12-13):

- Stage 0 (Rust `syla`) compiles `compiler.syla` to a native binary through
  generated Rust (`--target native`).
- Stage 1 (27,664,896 bytes) compiles its own source to C99.
- Stage 2 and Stage 3 both compile the source to byte-identical C
  (`3,409,799` bytes, `sha256 a05adb45...`); a Stage 4 built from that C also
  reproduces the same C.
- Conformance is 81/81 on Stage 1, Stage 2 and Stage 3.

The Rust compiler remains the trusted bootstrap and differential reference. It
is not delegated to from any later stage.

> **Architectural boundary**: SYLA/0 does not yet implement generic traits and
generic implementations (rejected as `E1008`), async/reactive programs, or the
direct x64 target; those are Rust-compiler features with explicit diagnostics in
SYLA/0, never silent approximations.

## Execution and Runtime Model

- `syla_vm` executes verified IR with a register/CFG interpreter, a bounded
task scheduler, channels, structured task scopes and reactive signals.
- Async: `async fn`, `async { ... }`, `await`, `Future<T>`, `FutureExecutor`,
  `Waker`, explicit suspension and resumption.
- Reactive: generic `Signal<T>` values track derived dependencies and recompute
  on change; the runtime detects cycles and disposes signals.
- The C99 runtime emits threads where the program needs real overlap; the WASM
  runtime runs concurrency inline under the explicit single-threaded profile;
  the x64 backend refuses `Spawn`/`Await` explicitly.

## Live Interoperability & Package Lockfiles (Stage 4A)

- **Zero-Dependency Dynamic C-ABI FFI (`syla_stdlib::ffi`, `syla_codegen/src/native.rs`)**: Both `syla_vm` and generated Rust native binaries resolve shared libraries at runtime using raw OS loaders (`LoadLibraryA`/`GetProcAddress`/`FreeLibrary` via `kernel32` on Windows; `dlopen`/`dlsym`/`dlclose` on Unix), enforcing `Capability::Ffi` statically and dynamically.
- **Capability-Gated Python Bridge (`std::py`)**: `py::eval_json` and `py::call` communicate over stdio JSON child-process invocation and are strictly gated by `Capability::PythonHost` (distinct from `Process`) as an explicit unsandboxed host-code boundary.
- **Package Dependencies & Integrity Lockfiles (`crates/syla_cli/src/pkg.rs`)**: Resolves local `[dependencies]` from `syla.toml`, generates deterministic SHA-256 `syla.lock` integrity lockfiles (`syla pkg lock`), and audits transitive capabilities (`syla pkg audit` and compile-time `E0403` diagnostics). Local `Use module` resolution enforces canonical root confinement (`E0122`) identically across both `syla_cli` and `syla_lsp`, while `syla_sema::lookup_builtin_function` provides the single authoritative built-in signature table shared across sema, LSP, and CLI tools.

## Browser WASM Playground & Benchmarks (Stage 4B)

- **Interactive Browser WASM Playground (`playground/`, `crates/syla_cli/src/playground.rs`)**: Served via `syla playground` (`std::net::TcpListener` HTTP/1.1, loopback-only by default unless `--allow-remote`) and exportable via `--export-static <dir>`. Enforces 64 KiB header / 256 KiB body limits (`431`/`413`), 16-request concurrency bounds (`503`), 5-second socket/compile timeouts (`504`), loopback-only CORS, and `E0122` module confinement. Client-side WebAssembly execution wires the 4 `env.syla_yield_*` imports and optional 5th `env.syla_read_line` import when `sys::read_line` is used.
- **Comparative Benchmark Suite (`benchmarks/`, `crates/syla_cli/src/bench.rs`, `docs/BENCHMARKS.md`)**: `syla bench` measures execution latency and checks output parity across `syla_vm`, Native `-O0`, Native `-O2`, and WebAssembly (Node.js).

## AI Independence Boundary

`syla_ai_bridge` is strictly optional and sits outside the compiler pipeline. Any candidate source produced by an optional translator enters at the top of the pipeline (`syla_lexer`) and must satisfy all deterministic grammar, type, ownership, and capability checks.
