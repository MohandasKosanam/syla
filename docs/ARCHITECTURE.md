# Syle Compiler & Toolchain Architecture

## Compilation Pipeline

```
  Source (.syl) + optional syle.toml (upward discovery)
       │
       ▼
  syle_lexer       ──▶ Token stream with exact byte spans
       │
       ▼
  syle_parser      ──▶ Formatting-independent AST (rejects ambiguity; expands scoped rules)
       │
       ├──▶ Local module resolution (`Use module ...` across base dir + `[paths].module_paths`)
       ├──▶ Manifest edition check (`E0160` if `Edition` differs from `[package].edition`)
       │
       ▼
  syle_sema        ──▶ Static type inference, symbol resolution, capability checking (`E0401`/`E0402`)
       │               + `syle.toml` `[capabilities]` allow/deny policy validation (`E0401`/`E0403`)
       ▼
  syle_safety      ──▶ Ownership, move, borrow, and lifetime verification (`E0301`–`E0306`)
       │
       ├──────────────────────────────────────────────────────┐
       ▼                                                      ▼
  syle_ir          ──▶ Normalized Register/CFG IR         syle_lsp
       │               with explicit `Drop` instructions  (JSON-RPC 2.0 over stdio:
       ▼                                                   publishDiagnostics, hover,
  syle_opt         ──▶ Semantics-preserving optimization   definition, formatting)
       │               (folding, algebraic IDs, DCE, CFG prune)
       │
       ├──▶ syle_vm       (Deterministic multi-threaded VM & `Test` runner)
       ├──▶ syle_codegen  (Native machine-code binary via Rust emitter + rustc)
       ├──▶ syle_codegen  (WebAssembly 1.0 `.wasm` binary & `.wat` text format)
       └──▶ syle_codegen  (C ABI `.h` header for external FFI interoperability)
```

## Project Manifest (`syle.toml`) & CLI Integration (`syle_cli`)

Project discovery and configuration are implemented without external dependencies in `crates/syle_cli/src/manifest.rs` and wired into `crates/syle_cli/src/pipeline.rs` and `crates/syle_cli/src/main.rs`:

- **Scaffolding (`syle init <name>`)**: Generates `syle.toml`, `src/main.syl`, `tests/basic_test.syl`, and `.gitignore`.
- **Upward Manifest Discovery (`SyleManifest::discover`)**: `syle run`, `syle check`, `syle build`, and `syle test` walk upward from the target file or current working directory to locate `syle.toml`. Standalone `.syl` files outside a manifest project preserve default compiler behavior.
- **Manifest Schema**:
  - `[package]`: `name`, `version`, `edition` (currently `"2026"`, verified against `Edition <year>.` with `E0160`), and `entry` (default `"src/main.syl"`).
  - `[paths]`: `module_paths` (also accepts `paths` / `search_paths`, default `["src"]`) searched when resolving `Use module ...` imports.
  - `[capabilities]`: Static and runtime sandbox enforcement via `allow` (optional allowlist — capabilities outside `allow` fail statically with `E0401`) and `deny` (explicit denylist overriding `allow` with `E0403`), applied onto `RuntimePolicy` during `syle run` and `syle test`.

## Language Server (`crates/syle_lsp`)

`crates/syle_lsp` provides a zero-external-dependency Language Server Protocol (LSP) server exposed both via `syle lsp` (Content-Length framed JSON-RPC 2.0 over stdio via `run_stdio()`) and a testable pure message handler (`handle_message(&mut LspServerState, &str) -> Vec<String>`):

- **Internal Modules**:
  - `json`: Zero-dependency JSON parser and serializer (`JsonValue`, `parse_json`).
  - `position`: 0-based UTF-16 `LspPosition` / `LspRange`, `LineIndex`, `apply_content_changes` (full and incremental edits), and `file://` URI path normalization.
  - `analysis`: Runs `syle_lexer`, `syle_parser`, local module resolution across open editor buffers, disk, and `syle.toml` `module_paths`, `syle_sema`, `syle_safety`, and `syle.toml` capability/edition enforcement. Builds `SymbolIndex` for `textDocument/hover` (inferred static type, mutability, ownership semantics, required capabilities) and `textDocument/definition` (local & imported symbols).
  - `formatter`: Canonical precedence-preserving AST formatter supporting `textDocument/formatting`.
- **Supported Protocol Methods**:
  - Lifecycle & document sync: `initialize`, `initialized`, `shutdown`, `exit`, `textDocument/didOpen`, `textDocument/didChange`, `textDocument/didClose`.
  - Language features: `textDocument/publishDiagnostics`, `textDocument/hover`, `textDocument/definition`, `textDocument/formatting`, `textDocument/completion`, `textDocument/codeAction`, `textDocument/rename`.

## Developer Ecosystem (`syle doc`, `syle graph`, `editors/vscode/`)

- `syle doc <path>`: Parses `.syl` modules and `syle.toml`, extracting leading `///`/`//` doc comments, `Record`/`Choice` definitions, typed signatures, and capability declarations/inferences into Markdown.
- `syle graph <file.syl>`: Recursively resolves local `Use module` imports and capability usage into a Mermaid `flowchart LR` dependency diagram.
- `editors/vscode/`: Zero-dependency VS Code extension with TextMate syntax highlighting (`syntaxes/syle.tmLanguage.json`), language configuration, and stdio JSON-RPC client for `syle lsp`.

## Self-Hosting Bootstrap (`selfhost/`)

Syle includes a pure-`.syl` modular compiler frontend under `selfhost/` using explicit `FileRead` and `SystemEnv` capabilities:

- `selfhost/token.syl`: Token types and case-insensitive keyword classification.
- `selfhost/lexer.syl`: Deterministic scanner supporting comments, strings/escapes, chars, hex (`0x`), binary (`0b`), floats, multi-char operators, and statement periods.
- `selfhost/ast.syl`: Arena/index-backed AST definitions (`AstExpr`, `AstStmt`, `AstRecordDef`, `AstChoiceDef`, `AstProgram`).
- `selfhost/parser.syl`: Recursive-descent and precedence-climbing parser supporting Controlled English, mathematical expressions, conventional syntax, functions, `if`/`else`, `Record`/`Choice`/`Match`, and deterministic ambiguity rejection (`E0105`).
- `selfhost/ir.syl`: Normalized Register/CFG IR generator emitting `; capabilities: [...]`, `fn ... [regs=...]`, `bb*`, IR instructions, and scope-exit `Drop`s.
- `selfhost/main.syl`: CLI entrypoint reading a target `.syl` file via `sys::args()` + `fs::read_file()` and emitting canonical Syle Common IR to stdout across both `syle run` (VM) and `syle build --target native`.

## Live Interoperability & Package Lockfiles (Stage 4A)

- **Zero-Dependency Dynamic C-ABI FFI (`syle_stdlib::ffi`, `syle_codegen/src/native.rs`)**: Both `syle_vm` and native binaries resolve shared libraries at runtime using raw OS loaders (`LoadLibraryA`/`GetProcAddress`/`FreeLibrary` via `kernel32` on Windows; `dlopen`/`dlsym`/`dlclose` on Unix), enforcing `Capability::Ffi` statically and dynamically.
- **Capability-Gated Python Bridge (`std::py`)**: `py::eval_json` and `py::call` communicate over deterministic stdio JSON subprocess invocation, gated by `Capability::Process`.
- **Package Dependencies & Transitive Audits (`crates/syle_cli/src/pkg.rs`)**: Resolves local `[dependencies]` from `syle.toml`, generates deterministic SHA-256 `syle.lock` lockfiles (`syle pkg lock`), verifies lockfile integrity, and audits transitive capabilities (`syle pkg audit` and compile-time `E0403` diagnostics).

## Browser WASM Playground & Benchmarks (Stage 4B)

- **Interactive Browser WASM Playground (`playground/`, `crates/syle_cli/src/playground.rs`)**: Served via `syle playground` (`std::net::TcpListener` HTTP/1.1) and exportable via `--export-static <dir>`. `POST /api/compile` returns diagnostics, Common IR, Mermaid capability graph, generated Rust source, formatted Syle source, and base64-encoded `.wasm`, executed client-side via browser `WebAssembly.instantiate`.
- **Comparative Benchmark Suite (`benchmarks/`, `crates/syle_cli/src/bench.rs`, `docs/BENCHMARKS.md`)**: `syle bench` measures execution latency and checks output parity across `syle_vm`, Native `-O0`, Native `-O2`, and WebAssembly (Node.js).

## AI Independence Boundary

`syle_ai_bridge` is strictly optional and sits outside the compiler pipeline. Any candidate source produced by an optional translator enters at the top of the pipeline (`syle_lexer`) and must satisfy all deterministic grammar, type, ownership, and capability checks.
