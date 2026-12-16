# SYLA-E2E-001 — Performance and Stress Report

Status: **NOT_TESTED** for the rc.2 candidate in this segment.

No new timings were measured and no benchmark numbers are claimed here. The
repository retains historical measurements from earlier checkpoints
(`docs/BENCHMARKS.md`, mission state records: O(1) VM dispatch/hash map, warm
incremental cache speedup on the self-hosting compiler, native backend stack
requirement). Those are historical evidence, not measurements of the current
candidate.

Required before performance can be marked verified (section 30):

- record host CPU/RAM, OS version, Rust/C compiler versions and flags;
- measure compiler startup, parse/typecheck/IR for representative small and
  large `.syla` files, VM/native/C99/WASM/bytecode compile and run, cold vs
  warm cache, repeated compilation, and self-host bootstrap stages with
  multiple runs where practical;
- bound stress workloads appropriate for the laptop and report peak/final
  memory separately from compile time.
