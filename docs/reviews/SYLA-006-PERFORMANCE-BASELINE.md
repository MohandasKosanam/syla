# SYLA-006 — Performance baseline (2026-12-05)

First reproducible baseline recorded **before** any optimization work, so later
changes can be compared against real numbers instead of impressions. Host:
Windows, Git Bash, release compiler (`cargo build --release --locked --bin syle`).

Reproduce with the commands below; every number is from the release binary
`target/release/syle.exe` (5,927,424 bytes).

## 1. Compiler startup and end-to-end pipeline

Measured with wall-clock timestamps around N sequential process invocations
(process creation included). Timing noise on this host is roughly ±5 ms.

| Workload | Command | Iterations | Mean |
| --- | --- | ---: | ---: |
| Compiler startup (`--version`) | `syle --version` | 20 | 102.88 ms |
| Frontend + IR check, 08 | `syle check examples/08_self_hosting_mini_eval.syla` | 10 | 53.07 ms |
| Frontend + IR check, 04 | `syle check examples/04_ownership_and_borrowing.syla` | 10 | 56.28 ms |
| VM run, 08 | `syle run examples/08_self_hosting_mini_eval.syla` | 10 | 53.82 ms |
| VM run, 02 | `syle run examples/02_control_flow_and_functions.syla` | 10 | 56.67 ms |

Observation: startup dominates short runs. `check` and `run` are within noise of
startup, so end-to-end numbers mostly measure process + frontend setup. Phase
breakdown requires compiler instrumentation (see §4).

## 2. Existing multi-backend execution benchmark

`syle bench examples/08_self_hosting_mini_eval.syla -n 5`:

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
2. **Separated build vs execution time** in `syle bench` (native/WASM currently
   include compilation).
3. **Memory usage** is not measured; no allocator instrumentation exists.
4. **C99 execution** is absent from `syle bench`.

Until these are addressed, no speedup may be claimed. The numbers above are the
baseline to compare against.

## 5. Reproduction script

```sh
S=./target/release/syle.exe
run_n() { label=$1; n=$2; shift 2; t0=$(date +%s%N); i=0;
  while [ $i -lt $n ]; do "$@" >/dev/null 2>&1; i=$((i+1)); done;
  t1=$(date +%s%N); awk -v d=$((t1-t0)) -v n=$n -v l="$label" \
    'BEGIN{printf "%s: %.2f ms/run\n", l, d/n/1000000}'; }
run_n startup 20 "$S" --version
run_n check_08 10 "$S" check examples/08_self_hosting_mini_eval.syla
run_n run_08 10 "$S" run examples/08_self_hosting_mini_eval.syla
"$S" bench examples/08_self_hosting_mini_eval.syla -n 5
```
