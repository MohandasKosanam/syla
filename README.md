# SYLA — development branch note

**Human Expression. Machine Precision.**

This `main` branch predates the SYLA identity correction and still contains the
historical Syle sources and documentation below. The canonical project is
**SYLA** (`.syla` sources, `syla` CLI, https://github.com/MohandasKosanam/syla);
active development is on the `syle-autonomous-correction` branch.

## Installation

SYLA `1.0.0-rc.2` (Edition 2026) is published as a **development-preview
prerelease**:
[github.com/MohandasKosanam/syla/releases/tag/v1.0.0-rc.2](https://github.com/MohandasKosanam/syla/releases/tag/v1.0.0-rc.2).

**Windows (PowerShell 5.1 or newer):**
```powershell
irm https://raw.githubusercontent.com/MohandasKosanam/syla/main/scripts/install.ps1 | iex
```

**Linux / macOS:**
```sh
curl -fsSL https://raw.githubusercontent.com/MohandasKosanam/syla/main/scripts/install.sh | sh
```

The installers download a canonical `syla-v1.0.0-rc.2-<target>` archive and its
SHA-256 sidecar, verify the checksum, and require the executable to report
`SYLA 1.0.0-rc.2 (Edition 2026)` before installing. Windows installs `syla.exe`
to `%LOCALAPPDATA%\syla\bin` and adds it to the user PATH. Linux and macOS
install `syla` to `~/.local/bin` and add it to PATH in `~/.profile`. Legacy
`syle-*` archives and the historical `v1.0.0` Syle release are rejected; there
is no fallback to them. Normal VM, bytecode, WASM and C-emission use needs no
Rust toolchain; the optional Rust `native` backend needs `rustc`, and
`native-c` needs a host C compiler.

Build the current SYLA compiler from the development branch:
```bash
git clone https://github.com/MohandasKosanam/syla.git
cd syla
git checkout syle-autonomous-correction
cargo build --release --locked --bin syla
./target/release/syla --version
```

---

## Historical branch documentation (pre-SYLA)

Syle was a general-purpose, deterministic, zero-external-dependency compiled programming language implemented in Rust. It unified **Controlled English**, **mathematical notation**, **conventional syntax**, and **hybrid combinations** on top of a single static type system, non-lexical ownership/borrow checker, capability security sandbox, Common Register/CFG IR, deterministic VM, WebAssembly 1.0 backend, native Rust/executable backend, portable ISO C99 backend, and Language Server Protocol (`syle lsp`).

### Run, Check, Test & Compile

```bash
# Scaffold a project (`syle.toml`, `src/main.syl`, `tests/basic_test.syl`)
syle init my_app

# Execute on the deterministic Syle VM
syle run examples/01_four_styles.syl

# Static check with human or JSON diagnostics
syle check examples/03_types_records_choices.syl --diagnostic-format json

# Compile to WebAssembly (.wasm), portable ISO C99 (.c), or native binary
syle build examples/01_four_styles.syl --target wasm -o app.wasm
syle build examples/01_four_styles.syl --target c -o app.c
syle build examples/01_four_styles.syl --target native-c -o app_c.exe
syle build examples/01_four_styles.syl --target native -o app.exe

# Run .syl language tests, launch interactive browser WASM playground, or benchmark
syle test conformance/spec_suite.syl
syle playground --port 7878
syle bench benchmarks --iterations 5
```

---

## Four Equivalent Syntax Styles

All four representations lower to the exact same Syle Common IR (`syle emit ir`):

| Controlled English | Mathematical | Conventional | Hybrid |
| --- | --- | --- | --- |
| `Let width be 12.`<br>`Let height be 8.`<br>`Calculate area as width multiplied by height.`<br>`Yield area.` | `width = 12.`<br>`height = 8.`<br>`area = width * height.`<br>`Yield area.` | `let width = 12;`<br>`let height = 8;`<br>`let area = width * height;`<br>`Output area;` | `Let width be 12.`<br>`height = 8.`<br>`Calculate area as width * height.`<br>`Yield area.` |

Free-form ungrammatical English prose is deterministically rejected (`E0105`, `E0107`) rather than guessed.

---

## Capability Security & Lockfiles

External operations require both static declarations (`Require capability ...`) and runtime sandbox permission (`syle.toml` `[capabilities]`):

```syl
Edition 2026.
Require capability FileRead.

Let res be fs::read_file("config.json").
Match res:
    case Ok(body) => Yield body.
    case Err(msg) => Yield "Read error: " + msg.
End.
```

Local `[dependencies]` declared in `syle.toml` support deterministic SHA-256 lockfiles (`syle pkg lock` -> `syle.lock`) and compile-time transitive capability audits (`syle pkg audit`).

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
- [Formal Grammar (EBNF)](docs/GRAMMAR.ebnf)
- [Diagnostic Code Reference (`E0001`–`E0403`)](docs/DIAGNOSTICS.md)
- [Compiler Architecture & Self-Hosting](docs/ARCHITECTURE.md)
- [Benchmarks](docs/BENCHMARKS.md)
- [Live Browser WASM Playground (GitHub Pages)](https://mohandaskosanam.github.io/syle-a/) / [Source](playground/index.html)
- [VS Code Extension](editors/vscode/)
- [Conformance Suite](conformance/spec_suite.syl)

---

## License

Dual-licensed under [MIT OR Apache-2.0](LICENSE).
