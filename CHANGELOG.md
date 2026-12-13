# Changelog

All notable releases of the **SYLA** programming language and toolchain (`.syla`) are documented in this file.

Sections written before SYLA-IDENTITY-001 quote the historical `Syle` identity and
`syle` commands they were actually released with; they are kept verbatim as
historical record. Current commands use `syla`.

## [Unreleased] — SYLA-GOD-001 milestones M1–M6
- **M4 — advanced runtime.** Cooperative async: `async fn`, `async { ... }`,
  `await`, `Future<T>`, `FutureExecutor`, `Waker`, suspension/resumption.
  Typed channels with bounded backpressure, asynchronous send/receive,
  `TaskScope` with structured joins and cancellation, generic `Signal<T>`
  reactive values with automatic dependency tracking, recomputation, cycle
  rejection and disposal. C99 backend uses OS threads; WASM uses the documented
  single-threaded profile. The direct x64 backend rejects async IR with an
  explicit error.
- **M5 — direct native and bytecode.** x86-64 PE32+ executable, ELF64 and COFF
  emission for a verified core subset, a validated `.sylabc` bytecode format
  with a bytecode VM, and self-hosted WAT/WASM/bytecode generation.
- **M6 — tooling.** Transitive incremental cache, LSP completion/definition/
  references/rename, fuzz and security hardening, multi-OS bootstrap CI.
- **M1–M3.** O(1) VM dispatch and hash map, verified CFG IR optimizer and
  IR-driven C99 emitter, controlled-English operators and loops, `Try`, generic
  `Map`/`Set`, `Test` blocks, and self-hosting parity work.
- **Native backend fix.** `rustc` overflowed its stack while optimizing the
  3.95 MB Rust source generated from the self-hosted compiler; the backend now
  reserves a 256 MB stack (`RUST_MIN_STACK`) for the `rustc` child. Stage 1 now
  builds and the full bootstrap chain reaches a C fixpoint.
- **P1-01 memory lifecycle.** The SYLA/0 (self-hosted) runtime now tracks live
  bytes per allocation: list growth arrays, map rehash buckets and file-read
  scratch buffers are freed on every path, including error paths. The
  `SYLA_MAX_ALLOC_BYTES` ceiling bounds the live working set, not the
  allocation history, and `syla_peak_alloc_bytes()` reports the high-water
  mark. Program values keep the documented bootstrap-arena lifetime. The
  production C99 backend still allocates without freeing (see `README.md`
  Known Limitations); its reference-counted deep release is the next step.
- **Stage 3 Float investigation.** An earlier "output mismatch: float" report
  was an interrupted verification run, not a defect: 20 of 20 repeat Stage 3
  float compiles are byte-identical to the recorded corpus output, and Stage 2
  matches Stage 3 on every run.

## [Unreleased] — SYLA identity migration (SYLA-IDENTITY-001, 2026-12-06)
- Renamed the project to **SYLA** (`SYLA Programming Language`, tagline
  *Human Expression. Machine Precision.*) across the compiler, runtime, CLI,
  tooling, documentation and build infrastructure. No language semantics changed.
- Renamed the executable to `syla` (`target/release/syla.exe`), all 15 workspace
  crates to the `syla_*` prefix, internal types to `Syla*`, runtime and generated
  code helpers to `syla_*`, and the WASM host ABI to `env.syla_*`.
- Renamed environment variables to `SYLA_*`, project files to `syla.toml` and
  `syla.lock`, the VS Code language id to `syla` (scope `source.syla`) and the LSP
  server to `syla-lsp`.
- Added read-only legacy compatibility with deprecation warnings for `SYLE_CC`,
  `SYLE_REQUIRE_CC`, `SYLE_TIMINGS`, `syle.toml` and `syle.lock`; the canonical
  names always take precedence. The `syle` command itself is not retained.
- Added `crates/syla_cli/tests/identity.rs` and the migration records under
  `docs/reviews/SYLA-IDENTITY-001-*` plus `docs/IDENTITY_MIGRATION.md`.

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
