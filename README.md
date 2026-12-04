# SYLA (`.syla`) — v1.0.0 (Edition 2026)

**Human expression. Computational precision.**

- **Repository**: [github.com/MohandasKosanam/syle-a](https://github.com/MohandasKosanam/syle-a)
- **Live Browser WASM Playground**: [mohandaskosanam.github.io/syle-a](https://mohandaskosanam.github.io/syle-a/)

Syle is a general-purpose, deterministic, **zero-external-Cargo-dependency** programming language toolchain implemented in Rust (Rust standard library only). It unifies three core statement dialects (**Controlled English**, **mathematical notation**, and **conventional syntax**) — composable statement-by-statement in **hybrid** programs — on top of a single static type system, move/borrow checker with NLL expiry, capability authorization model, Common Register/CFG IR, deterministic VM, handwritten WebAssembly 1.0 binary backend, Rust-emitted native compiler backend (requires `rustc`), portable ISO C99 emitter (`native-c` requires host `cc`/`clang`/`gcc`/`cl`), and Language Server Protocol (`syle lsp`).

---

## Quick Start

### Install (One-Line)

**Linux / macOS:**
```bash
curl -fsSL https://raw.githubusercontent.com/MohandasKosanam/syle-a/main/scripts/install.sh | sh
```

**Windows (PowerShell):**
```powershell
irm https://raw.githubusercontent.com/MohandasKosanam/syle-a/main/scripts/install.ps1 | iex
```

**Or build from source (Rust toolchain, zero external crates):**
```bash
cargo build --release --bin syle
./target/release/syle --version
```

### Run, Check, Test & Compile

```bash
# Scaffold a project (`syle.toml`, `src/main.syla`, `tests/basic_test.syla`)
syle init my_app

# Execute on the deterministic Syle VM
syle run examples/01_four_styles.syla

# Static check with human or JSON diagnostics
syle check examples/03_types_records_choices.syla --diagnostic-format json

# Compile to WebAssembly (.wasm directly), portable ISO C99 (.c), or native binary (via host C compiler / rustc)
syle build examples/01_four_styles.syla --target wasm -o app.wasm
syle build examples/01_four_styles.syla --target c -o app.c
syle build examples/01_four_styles.syla --target native-c -o app_c.exe   # requires cc/clang/gcc/cl
syle build examples/01_four_styles.syla --target native -o app.exe       # lowers to Rust via rustc

# Run .syla language tests, launch interactive multiline REPL or browser WASM playground, or benchmark
syle test conformance/spec_suite.syla
syle repl
syle playground --port 7878
syle bench benchmarks --iterations 5
```

---

## Three Dialects, Composable Hybrid Syntax

The AST models three surface dialects (`English`, `Conventional`, `Mathematical`), which can be freely mixed statement-by-statement ("hybrid") and all lower to the exact same Syle Common IR (`syle emit ir`):

| Controlled English | Mathematical | Conventional | Hybrid |
| --- | --- | --- | --- |
| `Let width be 12.`<br>`Let height be 8.`<br>`Calculate area as width multiplied by height.`<br>`Yield area.` | `width = 12.`<br>`height = 8.`<br>`area = width * height.`<br>`Yield area.` | `let width = 12;`<br>`let height = 8;`<br>`let area = width * height;`<br>`Output area;` | `Let width be 12.`<br>`height = 8.`<br>`Calculate area as width * height.`<br>`Yield area.` |

Free-form ungrammatical English prose is deterministically rejected (`E0105`, `E0107`) rather than guessed.

---

## Capability Security & Lockfiles

External operations require both static declarations (`Require capability ...`) and runtime sandbox permission (`syle.toml` `[capabilities]`):

```syla
Edition 2026.
Require capability FileRead.

Let res be fs::read_file("config.json").
Match res:
    case Ok(body) => Yield body.
    case Err(msg) => Yield "Read error: " + msg.
End.
```

Local `[dependencies]` declared in `syle.toml` support deterministic SHA-256 integrity lockfiles (`syle pkg lock` -> `syle.lock`) and compile-time transitive capability audits (`syle pkg audit`). See [`docs/SECURITY.md`](docs/SECURITY.md) for capability and host-boundary guarantees and [`docs/COMPATIBILITY.md`](docs/COMPATIBILITY.md) for edition stability tiers.

---

## Multi-Backend Benchmarks (`docs/BENCHMARKS.md`)

Measured via `syle bench benchmarks --iterations 5` (process-per-run wall time for native/WASM targets vs in-process VM):

| Benchmark | VM (ms) | Native `-O0` (ms) | Native `-O2` (ms) | WASM Node (ms) | Output Parity |
| --- | ---: | ---: | ---: | ---: | --- |
| `fib_recursive` | 106.115 | 299.474 | 165.948 | 137.031 | `46368` |
| `json_pipeline` | 0.747 | 71.558 | 47.254 | 104.760 | `4950` |
| `prime_sieve` | 2.032 | 80.972 | 47.467 | 101.753 | `303` |
| `selfhost_lex_parse` | 1.348 | 91.567 | 55.887 | 102.355 | `11450` |

---

## Documentation & Ecosystem

- [Getting Started Tutorial](docs/TUTORIAL.md)
- [Language Specification](docs/LANGUAGE_SPEC.md)
- [Semantics Reference](docs/SEMANTICS.md)
- [Security Architecture & Boundaries](docs/SECURITY.md)
- [Compatibility & Stability Policy](docs/COMPATIBILITY.md)
- [Formal Grammar (EBNF)](docs/GRAMMAR.ebnf)
- [Diagnostic Code Reference (`E0001`–`E0415`)](docs/DIAGNOSTICS.md)
- [Compiler Architecture & Bootstrap Status](docs/ARCHITECTURE.md)
- [Benchmarks](docs/BENCHMARKS.md)
- [Live Browser WASM Playground (GitHub Pages)](https://mohandaskosanam.github.io/syle-a/) / [Source](playground/index.html)
- [VS Code Extension](editors/vscode/)
- [Conformance Suite](conformance/spec_suite.syla)
- [Application Qualification Suite](examples/apps/) — 22 applications + dual English/concise pairs
- [Interoperability Architecture](docs/INTEROPERABILITY.md) — C ABI, Python, WebAssembly/JavaScript, packages
- [Backend Support Matrix](docs/BACKENDS.md)

---

## License

Dual-licensed under [MIT OR Apache-2.0](LICENSE).
