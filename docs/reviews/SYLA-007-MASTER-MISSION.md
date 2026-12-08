# SYLA-007 — Absolute autonomous self-hosting and compiler independence

**Charter.** Advance SYLA from a Rust-hosted compiler toward genuine
self-hosting: a compiler written in SYLA that compiles its own source and
produces subsequent, independently executable compiler stages — built,
executed, and verified through evidence, with remaining limitations stated
accurately.

**Baseline.** Checkpoint `e59991c` on `syle-autonomous-correction`
(330 workspace tests, 15 crates, VM/native/C99/WASM backends).
Carried-forward classification: `SYLA_COMPREHENSIVE_COMPILER_MATURITY_PARTIALLY_VERIFIED`.

**Authorized scope.** `C:\Users\mohan\Downloads\syla` only. No pushes, merges,
releases or purchases. Local checkpoints only.

## What the mission required, and where it landed

| § | Requirement | Outcome |
| --- | --- | --- |
| 3 | Close and carry forward SYLA-006 | Classification preserved; limitations listed in the engineering report |
| 4 | Audit existing self-hosting components | `selfhost/*.syla` (2 769 lines) is a real lexer/parser/IR renderer, but emits IR *text* only: no code generator, no fixpoint. Recorded in the report |
| 5 | Design the bootstrap language subset | SYLA/0 documented in `docs/SELF_HOSTING.md` §3 |
| 6 | Implement missing language prerequisites | Records, record arenas, list-of-record, text builtins, method calls, trailing commas, ownership annotations, `pop`, `starts_with`/`ends_with` |
| 7 | Compiler-oriented stdlib | 15 builtins over text/file/args plus checked division/traps in the runtime |
| 8 | SYLA-written lexer | `lex`/`lex_string` in `compiler.syla` (tokens, positions, escapes, comments, errors) |
| 9 | SYLA-written parser | Recursive descent + precedence climbing; declarations, types, statements, record/list literals, real syntax diagnostics; 900-level nesting bound |
| 10 | Semantic analysis | Symbol tables, scoped declarations, type resolution, call/field/index/record checking, 25 `E2xxx` diagnostics |
| 11 | Lowering/IR | Arena AST (`Expr`/`Stmt` with typed annotations) lowered directly to C with deterministic ordering |
| 12 | Self-hosted code generation | C99 emission of records, makers, prototypes, functions, statements, expressions |
| 13 | Stage 0 → Stage 1 | `syla build --target native`; verified |
| 14 | Stage 1 → Stage 2 | Stage 1 compiles its own source to C; MSVC builds Stage 2; verified on the corpus |
| 15 | Stage 2 → Stage 3 | Byte-identical C (`890d56cd…`), identical binary; verified |
| 16 | Independence qualification | Stage 1/2 never invoke `syla`; only a host C compiler and `rt.c`. Documented dependencies |
| 17 | Conformance corpus | 15 programs (10 valid, 5 invalid), hand-derived expectations, 45/45 stage-case passes |
| 18 | Expand beyond initial subset | Not attempted beyond SYLA/0; closure path documented (not claimed) |
| 19 | Performance engineering | Measured per stage; C stages 16× faster than the Rust-mediated stage |
| 20 | Security and resources | 6 hostile-input classes executed (see report); nesting bound; division trap; explicit unreadable-input error |
| 21 | Bootstrap tooling | `scripts/bootstrap.sh` (stages, conformance, compare, hashes, bench, clean, info) |
| 22 | Carry forward architecture objectives | Unchanged SYLA-006 items preserved and re-listed; not falsely claimed |
| 23 | Permanent verification gates | All four gates run; counts recorded in the engineering report |
| 24 | Persistent records | This file, MISSION-STATE, DECISIONS, three TSVs, engineering report, `docs/SELF_HOSTING.md` |
| 25 | Completion classifications | `SYLA_SUBSET_SELF_HOSTING_VERIFIED`, `SYLA_BOOTSTRAP_REPEATABILITY_VERIFIED`; full-language self-hosting explicitly not claimed |
| 26 | Autonomous operating policy | Executed without per-increment founder approval |

## Non-goals honored

- No simulated bootstrap, no hardcoded ASTs, no source-specific templates.
- No claim of cross-platform bootstrap: only Windows + MSVC was executed.
- No claim of full-language self-hosting.
- No unrelated repository access, no history rewrite, no push.
