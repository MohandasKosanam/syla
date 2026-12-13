# SYLA Benchmark Records

Measured on Windows `x86_64-pc-windows-msvc`, Rust `1.100.1`, MSVC
`19.44.35230`, Node.js `v25.2.1`.

## Multi-Backend Program Benchmarks

Iterations per backend: `5` | Targets: `syla_vm`, Native (`-O0`), Native (`-O2`), WebAssembly (`node`)

| Benchmark | VM (ms) | Native -O0 (ms) | Native -O2 (ms) | WASM Node (ms) | Output Parity |
| --- | ---: | ---: | ---: | ---: | --- |
| `fib_recursive` | 106.115 | 299.474 | 165.948 | 137.031 | `46368` |
| `json_pipeline` | 0.747 | 71.558 | 47.254 | 104.760 | `4950` |
| `prime_sieve` | 2.032 | 80.972 | 47.467 | 101.753 | `303` |
| `selfhost_lex_parse` | 1.348 | 91.567 | 55.887 | 102.355 | `11450` |

Process-per-run wall time covers process start-up for native and WASM; VM times
are in-process.

## Incremental Build Cache (2026-12-13)

Program: `selfhost/syla0/compiler.syla` (15,124 lines) inside a project with
`syla.toml`, built with `syla build src/main.syla --target c -o out.c` using the
release compiler. Cache directory: `.syla-cache`.

| Run | Wall time | Result |
| --- | ---: | --- |
| Cache disabled (`SYLA_NO_INCREMENTAL=1`) | 0.755 s | artifact written |
| Cache empty (cold) | 1.295 s | artifact written, cache entry stored |
| Cache hit (warm) | 0.213 s | artifact copied from cache (`cached` in the message) |

All three artifacts were byte-identical
(`sha256 51652bb9086c34939d220335cd51da1e5d37f6a42fb47e8bb1b85749e60a2379`), so
a cache hit does not change the output. The warm build is about **6.1×** faster
than the cold build and avoids lexing, parsing, semantic analysis and code
generation.

Cache entries are keyed by the compiler fingerprint, source content and
transitive module dependencies, target, optimization level and execution
profile. `syla cache info` reports entry count and total bytes;
`syla cache clear` removes them.

## Self-Hosted Compiler Timings

From `bash scripts/bootstrap.sh all` on 2026-12-13:

| Stage | Work | Time |
| --- | --- | ---: |
| Stage 0 → Stage 1 | `syla build --target native` (generated 3.95 MB Rust, `rustc` at `opt-level=2`) | 1,088,462 ms |
| Stage 1 → Stage 2 | C99 generation | 47,338 ms |
| Stage 2 C → binary | host C compiler | 7,391 ms |
| Stage 2 → Stage 3 | C99 generation | 9,891 ms |

Stage 1 output: 27,664,896 bytes. Generated C: 3,409,799 bytes,
`sha256 a05adb458242fb036235d702d5585dd96e07f7373018ba3899b091931d307c0e`,
identical for Stage 2, Stage 3 and the isolated Stage 4.

Most of the Stage 1 time is `rustc` optimizing one large module. The backend now
sets `RUST_MIN_STACK=268435456` for the `rustc` child, because the default stack
overflows on this input (see `docs/BACKENDS.md`).

## Bootstrap Bench After P1-01 Runtime Change (2026-12-13)

`bash scripts/bootstrap.sh bench` measures the Stage 2 and Stage 3 executables
(with the P1-01 tracked allocator in `selfhost/syla0/rt.c`) compiling the corpus
`compiler_shaped.syla` input and the full `compiler.syla`:

| Run | Wall time |
| --- | ---: |
| Stage 2 compile run 1 (`compiler_shaped.syla`) | 17,501 ms |
| Stage 2 compile run 2 | 16,667 ms |
| Stage 2 compile run 3 | 16,031 ms |
| Stage 2 self-compile (`compiler.syla`) | 15,947 ms |
| Stage 3 self-compile (`compiler.syla`) | 16,168 ms |

The generated C is unchanged (`stage2.c == stage3.c`,
`sha256 a05adb458242fb036235d702d5585dd96e07f7373018ba3899b091931d307c0e`), and
all three stages pass 81 of 81 corpus conformance cases with the new runtime.
