# Syle Multi-Backend Benchmark Suite

Iterations per backend: `5` | Targets: `syle_vm`, Native (`-O0`), Native (`-O2`), WebAssembly (`node`)

| Benchmark | VM (ms) | Native -O0 (ms) | Native -O2 (ms) | WASM Node (ms) | Output Parity |
| --- | ---: | ---: | ---: | ---: | --- |
| `fib_recursive` | 106.115 | 299.474 | 165.948 | 137.031 | `46368` |
| `json_pipeline` | 0.747 | 71.558 | 47.254 | 104.760 | `4950` |
| `prime_sieve` | 2.032 | 80.972 | 47.467 | 101.753 | `303` |
| `selfhost_lex_parse` | 1.348 | 91.567 | 55.887 | 102.355 | `11450` |
