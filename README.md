# SYLA (`.syla`) — v1.0.0-rc.2 (Edition 2026)

**Human Expression. Machine Precision.**

- **Repository**: [github.com/MohandasKosanam/syla](https://github.com/MohandasKosanam/syla)
- **Live Browser WASM Playground**: [mohandaskosanam.github.io/syla](https://mohandaskosanam.github.io/syla/)

SYLA is a general-purpose, deterministic, **zero-external-Cargo-dependency** programming language toolchain implemented in Rust (Rust standard library only). It unifies three core statement dialects (**Controlled English**, **mathematical notation**, and **conventional syntax**) — composable statement-by-statement in **hybrid** programs — on top of a single static type system, move/borrow checker with NLL expiry, capability authorization model, Common Register/CFG IR, deterministic VM, handwritten WebAssembly 1.0 binary backend, Rust-emitted native compiler backend (requires `rustc`), portable ISO C99 emitter (`native-c` requires host `cc`/`clang`/`gcc`/`cl`), and Language Server Protocol (`syla lsp`).

---

## Quick Start

### Install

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
`syle-*` archives and historical `v1.0.0` Syle assets are rejected; there is no
fallback to them. Normal VM, bytecode, WASM and C-emission use needs no Rust
toolchain; the optional Rust `native` backend needs `rustc`, and `native-c`
needs a host C compiler.

**Build from source (Rust toolchain, zero external crates):**
```bash
git clone https://github.com/MohandasKosanam/syla.git
cd syla
git checkout syle-autonomous-correction
cargo build --release --locked --bin syla
./target/release/syla --version      # SYLA 1.0.0-rc.2 (Edition 2026)
```

Local archive installation is also supported for release qualification:
```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File scripts/install.ps1 -ArchivePath dist/release/syla-v1.0.0-rc.2-x86_64-pc-windows-msvc.zip
```
```bash
SYLA_ARCHIVE=dist/release/syla-v1.0.0-rc.2-<target>.tar.gz sh scripts/install.sh
```

The browser playground runs the real compiler compiled to WebAssembly. Its
profile is single-threaded: bundled example modules compile in a confined
in-memory project, while arbitrary local modules and host operations are
refused explicitly (`E0121`, `E0416`).

### Run, Check, Test & Compile

```bash
# Scaffold a project (`syla.toml`, `src/main.syla`, `tests/basic_test.syla`)
syla init my_app

# Execute on the deterministic SYLA VM
syla run examples/01_four_styles.syla

# Static check with human or JSON diagnostics
syla check examples/03_types_records_choices.syla --diagnostic-format json

# Compile to WebAssembly (.wasm directly), portable ISO C99 (.c), or native binary (via host C compiler / rustc)
syla build examples/01_four_styles.syla --target wasm -o app.wasm
syla build examples/01_four_styles.syla --target c -o app.c
syla build examples/01_four_styles.syla --target native-c -o app_c.exe   # requires cc/clang/gcc/cl
syla build examples/01_four_styles.syla --target native -o app.exe       # lowers to Rust via rustc
syla build examples/01_four_styles.syla --target x64 -o app_x64.exe      # direct x86-64 PE32+/ELF64 (core subset)
syla build examples/01_four_styles.syla --target bytecode -o app.sylabc   # validated bytecode for `syla run`

# Run .syla language tests, launch the browser WASM playground, or benchmark
syla test conformance/spec_suite.syla
syla playground --port 7878
syla bench benchmarks --iterations 5
```

---

## Three Dialects, Composable Hybrid Syntax

The AST models three surface dialects (`English`, `Conventional`, `Mathematical`), which can be freely mixed statement-by-statement ("hybrid") and all lower to the exact same SYLA Common IR (`syla emit ir`):

| Controlled English | Mathematical | Conventional | Hybrid |
| --- | --- | --- | --- |
| `Let width be 12.`<br>`Let height be 8.`<br>`Calculate area as width multiplied by height.`<br>`Yield area.` | `width = 12.`<br>`height = 8.`<br>`area = width * height.`<br>`Yield area.` | `let width = 12;`<br>`let height = 8;`<br>`let area = width * height;`<br>`Output area;` | `Let width be 12.`<br>`height = 8.`<br>`Calculate area as width * height.`<br>`Yield area.` |

Free-form ungrammatical English prose is deterministically rejected (`E0105`, `E0107`) rather than guessed.

---

## Capability Security & Lockfiles

External operations require both static declarations (`Require capability ...`) and runtime sandbox permission (`syla.toml` `[capabilities]`):

```syla
Edition 2026.
Require capability FileRead.

Let res be fs::read_file("config.json").
Match res:
    case Ok(body) => Yield body.
    case Err(msg) => Yield "Read error: " + msg.
End.
```

Local `[dependencies]` declared in `syla.toml` support deterministic SHA-256 integrity lockfiles (`syla pkg lock` -> `syla.lock`) and compile-time transitive capability audits (`syla pkg audit`). See [`docs/SECURITY.md`](docs/SECURITY.md) for capability and host-boundary guarantees and [`docs/COMPATIBILITY.md`](docs/COMPATIBILITY.md) for edition stability tiers.

---

## Multi-Backend Benchmarks (`docs/BENCHMARKS.md`)

Measured via `syla bench benchmarks --iterations 5` (process-per-run wall time for native/WASM targets vs in-process VM):

| Benchmark | VM (ms) | Native `-O0` (ms) | Native `-O2` (ms) | WASM Node (ms) | Output Parity |
| --- | ---: | ---: | ---: | ---: | --- |
| `fib_recursive` | 106.115 | 299.474 | 165.948 | 137.031 | `46368` |
| `json_pipeline` | 0.747 | 71.558 | 47.254 | 104.760 | `4950` |
| `prime_sieve` | 2.032 | 80.972 | 47.467 | 101.753 | `303` |
| `selfhost_lex_parse` | 1.348 | 91.567 | 55.887 | 102.355 | `11450` |

Checkpoint numbers, verified 2026-12-13 on this machine; they are point-in-time measurements, not guarantees.

---

## Concurrency, Async and Reactive Computing

SYLA runs one deterministic language on every backend. Concurrency is explicit:

```syla
Edition 2026.

async fn worker(q: Channel<Integer>) -> Integer {
    Let v be (await q.recv_async()).unwrap().
    return v * 2.
}

async fn feeder(q: Channel<Integer>) -> Integer {
    (await q.send_async(21)).unwrap().
    return 1.
}

Let q: Channel<Integer> = Channel::bounded(1).
Let exec be FutureExecutor::new().
Let pw be exec.spawn(worker(Clone q)).
Let pf be exec.spawn(feeder(q)).
Let pair be exec.block_on(async::join(pw, pf)).
Yield pair.0.   // prints 42
```

`await` is allowed only inside `async fn` or an `async { ... }` block; use
`async::block_on` or a `FutureExecutor` at top level. Channels are moved unless
you use `Clone q`.

- `TaskScope` joins child tasks before exit; a child failure cancels siblings.
- `Future<T>` with `FutureExecutor`, `Waker`, suspension and resumption
  (cooperative, single-threaded by default; C99 uses OS threads under
  `--execution-profile single-threaded` only where the profile allows).
- Generic `Signal<T>` reactive values recompute automatically when a dependency
  changes; the runtime detects cycles and disposes signals.
- Backend coverage is verified by executable tests on the VM, native and C99
  backends, and on WASM under Node with the documented single-threaded profile.
  The direct x64 backend rejects async constructs with an explicit error.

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
- [Live Browser WASM Playground (GitHub Pages)](https://mohandaskosanam.github.io/syla/) / [Source](playground/index.html)
- [VS Code Extension](editors/vscode/)
- [Conformance Suite](conformance/spec_suite.syla)
- [Application Qualification Suite](examples/apps/) — 22 applications + dual English/concise pairs
- [Interoperability Architecture](docs/INTEROPERABILITY.md) — C ABI, Python, WebAssembly/JavaScript, packages
- [Backend Support Matrix](docs/BACKENDS.md)

---

## License

Dual-licensed under [MIT OR Apache-2.0](LICENSE).

---

## Known Limitations

These limits are enforced in the toolchain today. Anything outside a backend's verified subset fails with an explicit diagnostic; the toolchain never emits a placeholder binary that pretends to work.

1. **Direct x64 backend.** Integer, Boolean, Character, string literals and direct calls only. Float, heap values (lists, maps, records, choices), closures and async constructs are rejected with an explicit error. Use the VM, C99, native or WASM backends for the full language.
2. **SYLA/0 self-hosted compiler.** Generic traits and generic impls are rejected (`E1008`), some complex patterns are rejected (`E2005`), and async/reactive constructs are outside the SYLA/0 profile. The bootstrap runtime keeps program values in a documented arena; runtime-internal scratch buffers are freed on every path, including error paths. The allocation ceiling counts live bytes.
3. **C99 and native backends.** Heap values are allocated but not freed by generated code. Long-running programs with an unbounded allocation history grow memory until exit. See `docs/BACKENDS.md` for the exact matrix.
4. **CI and releases.** Workspace CI runs on Ubuntu, Windows and macOS with self-host bootstrap jobs on Ubuntu and macOS. SYLA `1.0.0-rc.2` is a published development-preview prerelease, not a stable release. The independent E2E qualification is partially verified and continues; see `docs/reviews/SYLA-E2E-001-*`.
5. **Compiler resource use.** The native backend reserves a 256 MB `rustc` stack because very large generated Rust programs overflow the default stack. See `docs/BENCHMARKS.md`.
