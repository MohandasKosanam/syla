# Changelog

All notable releases of the **Syle** programming language and toolchain (`.syla`) are documented in this file.

## [1.0.0] — 2026-12-03 (Edition 2026 Freeze)
- Frozen **Syle Edition 2026** syntax, semantics, and capability model.
- Added full **Stage-2 self-hosting fixpoint** (`selfhost/` compiles `token.syla`, `lexer.syla`, `ast.syla`, `parser.syla`, `ir.syla`, and `main.syla` matching Rust `syle emit ir`).
- Added portable zero-dependency **ISO C99 native backend** (`syle build --target c`, `syle build --target native-c`, `syle emit c`).
- Added parser nesting depth guard (`E0107`) verified against 2,400+ deterministic mutated/Unicode/truncated fuzz cases (`fuzz_robustness.rs`) with zero panics or stack overflows.
- Added formal grammar (`docs/GRAMMAR.ebnf`), complete diagnostic reference (`docs/DIAGNOSTICS.md`), GitHub Actions CI/CD + release + Pages workflows (`.github/workflows/`), static playground export (`dist/playground`), VS Code bundler, and cross-platform installers (`scripts/install.sh`, `scripts/install.ps1`).

## [0.4.0] — Live Interoperability, Packages & Browser WASM Playground
- Live zero-dependency dynamic C-ABI FFI (`LoadLibraryA`/`GetProcAddress`/`FreeLibrary` on Windows; `dlopen`/`dlsym`/`dlclose` on Unix) across VM and native codegen.
- Capability-gated Python stdio JSON bridge (`std::py`: `py::eval_json`, `py::call`).
- Local package `[dependencies]` in `syle.toml`, deterministic SHA-256 `syle.lock` (`syle pkg lock`), and transitive capability auditing (`syle pkg audit`).
- Pure-std browser WASM playground (`syle playground`, `--export-static`) and multi-backend benchmark suite (`syle bench`, `docs/BENCHMARKS.md`).

## [0.3.0] — Self-Hosting Bootstrap & Developer Ecosystem
- Pure-`.syla` compiler frontend (`selfhost/`) targeting Syle Common IR.
- LSP upgrades: `textDocument/completion`, `textDocument/codeAction`, `textDocument/rename`, `syle doc`, `syle graph`, and VS Code extension (`editors/vscode/`).

## [0.2.0] — Production-Hardened Compiler & `syle.toml` Manifests
- Full native and WebAssembly 1.0 parity across closures, `Choice` matching, `?` propagation, `Set`/`Map`/`List`/`Text` methods, and concurrency.
- Non-lexical lifetimes (NLL), partial record field moves, and `syle init` / `syle.toml` capability allow/deny enforcement.

## [0.1.0] — Initial Deterministic Syle Toolchain
- Lexer, unified multi-style parser (`E0105`/`E0107`), type checker, ownership verifier, Common IR, optimizer, VM, initial backends, AI isolation bridge, and LSP.
