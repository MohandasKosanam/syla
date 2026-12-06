# SYLA-006 — Performance baseline (2026-12-05)

> **Identity note (SYLA-IDENTITY-001):** this record predates the SYLA identity migration. Commands, crate names, environment variables and project file names quoted below are the historical `syle` spellings that were actually executed at the time. Current equivalents use `syla` — see `docs/IDENTITY_MIGRATION.md`.

First reproducible baseline recorded **before** any optimization work, so later
changes can be compared against real numbers instead of impressions. Host:
Windows, Git Bash, release compiler (`cargo build --release --locked --bin syla`).

Reproduce with the commands below; every number is from the release binary
`target/release/syla.exe` (5,927,424 bytes).

## 1. Compiler startup and end-to-end pipeline

Measured with wall-clock timestamps around N sequential process invocations
(process creation included). Timing noise on this host is roughly ±5 ms.

| Workload | Command | Iterations | Mean |
| --- | --- | ---: | ---: |
| Compiler startup (`--version`) | `syla --version` | 20 | 102.88 ms |
| Frontend + IR check, 08 | `syla check examples/08_self_hosting_mini_eval.syla` | 10 | 53.07 ms |
| Frontend + IR check, 04 | `syla check examples/04_ownership_and_borrowing.syla` | 10 | 56.28 ms |
| VM run, 08 | `syla run examples/08_self_hosting_mini_eval.syla` | 10 | 53.82 ms |
| VM run, 02 | `syla run examples/02_control_flow_and_functions.syla` | 10 | 56.67 ms |

Observation: startup dominates short runs. `check` and `run` are within noise of
startup, so end-to-end numbers mostly measure process + frontend setup. Phase
breakdown requires compiler instrumentation (see §4).

## 2. Existing multi-backend execution benchmark

`syla bench examples/08_self_hosting_mini_eval.syla -n 5`:

| Backend | Time (ms) | Output parity |
| --- | ---: | --- |
| VM | 0.061 | `60 \| 2000` |
| Native `-O0` | 179.983 | same |
| Native `-O2` | 131.175 | same |
| WASM under Node | 96.879 | same |

Native and WASM figures include per-iteration code generation / process startup
in this harness; the VM figure is in-process execution only. They are therefore
**not** directly comparable as execution speed. This is a harness limitation to
fix before claiming backend speedups.

## 3. Artifact sizes (example 08)

| Artifact | Bytes |
| --- | ---: |
| WASM module | 13,697 |
| C99 executable (MSVC) | 228,864 |
| Native Rust-generated executable | 782,848 |
| Native PDB (debug symbols) | 1,970,176 |
| Compiler binary | 5,927,424 |

## 4. Gaps to close before optimization claims

1. **Phase instrumentation.** Lexing, parsing, semantic analysis, ownership
   analysis, IR lowering, optimization and code generation are not timed
   separately. An opt-in timing report must be added to the pipeline first.
2. **Separated build vs execution time** in `syla bench` (native/WASM currently
   include compilation).
3. **Memory usage** is not measured; no allocator instrumentation exists.
4. **C99 execution** is absent from `syla bench`.

Until these are addressed, no speedup may be claimed. The numbers above are the
baseline to compare against.

## 5. Reproduction script

```sh
S=./target/release/syla.exe
run_n() { label=$1; n=$2; shift 2; t0=$(date +%s%N); i=0;
  while [ $i -lt $n ]; do "$@" >/dev/null 2>&1; i=$((i+1)); done;
  t1=$(date +%s%N); awk -v d=$((t1-t0)) -v n=$n -v l="$label" \
    'BEGIN{printf "%s: %.2f ms/run\n", l, d/n/1000000}'; }
run_n startup 20 "$S" --version
run_n check_08 10 "$S" check examples/08_self_hosting_mini_eval.syla
run_n run_08 10 "$S" run examples/08_self_hosting_mini_eval.syla
"$S" bench examples/08_self_hosting_mini_eval.syla -n 5
```

## 6. Phase instrumentation (added 2026-12-05)

The pipeline now records a `PhaseTimings` value on every compilation
(`crates/syla_cli/src/timing.rs`, field `CompilationUnit::timings`). Measurement
is always on — two clock reads per phase boundary — and reporting is opt-in via
`SYLA_TIMINGS=1`, so an instrumented run is the same binary and the same code
path as a normal run.

Phases: `lex`, `parse`, `modules` (dependency resolution + local module loading +
manifest edition check), `sema`, `safety` (ownership/borrow verification),
`lower` (AST → IR), `optimize` (IR passes), plus `overhead` (setup the phases do
not cover) and `total`.

```
$ SYLA_TIMINGS=1 syla check examples/08_self_hosting_mini_eval.syla
[timings] check lex=0.108ms parse=0.331ms modules=0.246ms sema=0.877ms safety=0.305ms lower=0.165ms optimize=0.125ms overhead=0.032ms total=2.188ms
```

### 6.1 Baseline phase distribution (release compiler, 4 benchmarks)

`syla bench benchmarks -n 5 --timings`, optimized (`OptLevel::Standard`) build:

| Benchmark | lex | parse | modules | sema | safety | lower | optimize | overhead | total |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| `fib_recursive` | 0.022 | 0.044 | 0.236 | 0.219 | 0.025 | 0.024 | 0.107 | 0.006 | 0.684 |
| `json_pipeline` | 0.076 | 0.081 | 0.375 | 0.336 | 0.065 | 0.041 | 0.083 | 0.007 | 1.063 |
| `prime_sieve` | 0.048 | 0.107 | 0.150 | 0.149 | 0.095 | 0.026 | 0.088 | 0.005 | 0.667 |
| `selfhost_lex_parse` | 0.105 | 0.104 | 0.196 | 0.229 | 0.083 | 0.036 | 0.114 | 0.008 | 0.876 |
| **total (4)** | 0.251 | 0.336 | 0.957 | 0.933 | 0.268 | 0.127 | 0.393 | 0.025 | 3.289 |

Reading: for these single-file programs the frontend is sub-millisecond and
**process startup dominates** (102.9 ms measured in §1). Within the frontend,
`modules` and `sema` are the largest phases; `lower` and `optimize` are small.
This is the number to improve if frontend work is ever justified by evidence:
there is no observable speedup available in `lex`/`parse` at this scale.

## 7. Separated build vs execution (new harness, 2026-12-05)

`syla bench` now measures artifact build time and artifact execution time
separately, adds ISO C99 to the comparison, and records generated artifact sizes.
Build time is one measurement including the backend toolchain (`rustc`, host C
compiler). Run time is the mean of `N` executions of the produced artifact; the
VM figure is in-process execution of the IR module, so it excludes process
startup while native/C99/WASM figures include it.

`syla bench benchmarks -n 5`:

| Benchmark | VM run | Native -O0 | Native -O2 | C99 -O2 | WASM node | Parity |
| --- | ---: | ---: | ---: | ---: | ---: | --- |
| `fib_recursive` | 154.525 | 677.795 | 407.068 | 278.387 | 148.043 | `46368` |
| `json_pipeline` | 0.873 | 300.632 | 158.850 | N/A | 116.613 | `4950` |
| `prime_sieve` | 2.757 | 346.045 | 113.199 | 79.113 | 124.738 | `303` |
| `selfhost_lex_parse` | 1.516 | 426.051 | 222.051 | N/A | 118.614 | `11450` |

| Benchmark | VM IR (opt) | Native -O0 build | Native -O2 build | C99 -O2 build | WASM emit | wasm bytes | c99 exe | native exe |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| `fib_recursive` | 1.780 | 1593.585 | 3255.753 | 1878.219 | 1.431 | 11893 | 214528 | 212480 |
| `json_pipeline` | 1.837 | 1964.336 | 6569.561 | 3183.167 | 1.065 | 12283 | 229888 | 622080 |
| `prime_sieve` | 1.574 | 1938.266 | 6913.064 | 3001.195 | 1.218 | 12404 | 229888 | 634880 |
| `selfhost_lex_parse` | 1.641 | 1900.389 | 6731.517 | 3201.960 | 1.591 | 13369 | 230912 | 639488 |

Totals: frontend (`VM IR (opt)`) is 1.6–1.8 ms; the backend toolchain costs
1.6–6.9 s. **Compilation time is ~99.9% backend toolchain, so frontend
micro-optimization cannot move end-to-end build time.** Any future build-time
claim must be made against these numbers.

### 7.1 C99 gaps found by the harness

Two benchmarks cannot run on C99 because the backend explicitly refuses the
construct (recorded as `N/A` with the backend's own message, never as a number):

- `json_pipeline`: `Unsupported builtin in C99 backend: json::stringify`
- `selfhost_lex_parse`: `Unsupported builtin in C99 backend: text::lines`

`fib_recursive` and `prime_sieve` do run on C99 and are the fastest backend on
`prime_sieve` (79.1 ms vs 113.2 ms native `-O2`), which is why the gaps are worth
closing rather than hiding.

### 7.2 Finding: native function-call overhead dominates recursive code

`fib_recursive` runs 154.5 ms on the VM (in-process) but 407.1 ms as a native
`-O2` process. Subtracting the ~103 ms startup baseline, native execution is
~304 ms against the VM's 154.5 ms: the native backend is *slower than the
interpreter* on call-heavy code. The cause is visible in the generated Rust:
every SYLA call goes through `syla_dispatch("<name>", Vec<SylaVal>)`, which
allocates a `Vec` per call and resolves the callee by string comparison. This is
a measured, attributable cost — the target for the next optimization increment.

## 8. Status of the §4 gaps

| Gap | Status |
| --- | --- |
| Phase instrumentation | **Closed.** `SYLA_TIMINGS`, always recorded, table above. |
| Build vs execution separated in `syla bench` | **Closed.** Two tables; method stated in the report header. |
| C99 absent from the harness | **Closed.** C99 column plus explicit limitation notes. |
| Memory usage not measured | **Open.** Needs allocator instrumentation; no number is claimed. |

## 9. Native call/frame optimization (2026-12-05, measured before/after)

§7 was recorded without a warm-up; the first execution of a freshly written
executable costs 3–4× its steady-state time on this host (OS/AV first touch), so
those numbers measure startup and first-touch, not execution. `syla bench` now
performs one untimed warm-up run per process-based backend (`--warmup`, default
1) and states it in the report header. **§9 supersedes §7.**

### 9.1 What changed

In `crates/syla_codegen/src/native.rs`:

1. Generated functions take `args: &[SylaVal]`; a call site passes a borrowed
   temporary array. Previously each call built a `Vec` for the arguments.
2. The register file is `[SylaVal; N] = [const { SylaVal::Unit }; N]` with `N`
   fixed at code-generation time, instead of a heap `vec![SylaVal::Unit; N]`.
   Functions with more than 512 registers keep the `Vec`.
3. A named call to a function of the same module is a direct Rust call, not
   `syla_dispatch("<name>", …)` with a string match. The dispatcher remains for
   closures, methods, spawn and non-module names.

### 9.2 Measurement

`benchmarks/fib_recursive.syla`, `-n 10`, `--warmup 1`, two runs each, same host,
same compiler binary path, output `46368` on every backend:

| State | VM | Native -O0 | Native -O2 | C99 -O2 |
| --- | ---: | ---: | ---: | ---: |
| Before (run 1 / run 2) | 149.1 / 155.1 | 360.4 / 346.0 | 169.3 / 187.6 | 59.5 / 64.1 |
| After (run 1 / run 2) | 152.3 / 156.7 | 212.0 / 203.0 | 121.0 / 122.9 | 58.5 / 61.6 |

| Backend | Mean before | Mean after | Change |
| --- | ---: | ---: | --- |
| Native `-O0` | 353.2 ms | 207.5 ms | **1.70×** (−41%) |
| Native `-O2` | 178.5 ms | 122.0 ms | **1.46×** (−32%) |
| VM (control) | 152.1 ms | 154.5 ms | unchanged, within noise |
| C99 `-O2` (control) | 61.8 ms | 60.1 ms | unchanged, within noise |

The two control backends are unaffected, which is what the claim requires: the
change is confined to native code generation.
