# SYLA-007 — engineering report

**Mission:** absolute autonomous self-hosting and compiler independence.
**Checkpoint:** from `e59991c` (branch `syle-autonomous-correction`).
**Result:** `SYLA_SUBSET_SELF_HOSTING_VERIFIED` + `SYLA_BOOTSTRAP_REPEATABILITY_VERIFIED`.
Full-language self-hosting is **not** claimed.

## 1. Baseline audit (§4)

`selfhost/` existed before this mission and was **not** a self-hosting chain:
`token.syla`, `lexer.syla`, `parser.syla`, `ast.syla`, `ir.syla`, `main.syla`
(2 769 lines) read SYLA source and printed a textual IR dump. There was no code
generator, no executable artifact, and `main.syla` could not compile itself
(no lowering, no diagnostic contract, no runtime). Nothing in the repository
could produce a compiler from SYLA source. The mission therefore started from
"front end in SYLA, no backend" and had to build the backend, the runtime and
the compiler-in-SYLA before any stage could exist.

## 2. What was built

| Artifact | Size | Purpose |
| --- | --- | --- |
| `selfhost/syla0/compiler.syla` | 2 400 lines, 72 907 B | The SYLA-written SYLA/0 compiler: lexer, parser, sema/type checker, C99 code generator, driver |
| `selfhost/syla0/rt.h` | 135 lines | Host boundary declarations |
| `selfhost/syla0/rt.c` | 520 lines | Arena allocator, strings, three list kinds, text ops, file/args, output, checked division, traps |
| `selfhost/syla0/corpus/` | 15 programs + expectations | Conformance corpus (10 valid, 5 invalid) with hand-derived output/diagnostics |
| `scripts/bootstrap.sh` | ~330 lines | Stage driver: `stage0/1/2/3/all/conformance/compare/hashes/bench/info/clean`, MSVC or POSIX `cc` detection, SHA-256, TSV emission |
| `crates/syla_cli/tests/bootstrap_selfhost.rs` | 5 tests | Permanent regression suite for the self-hosted compiler |
| `docs/SELF_HOSTING.md` | — | Architecture, subset, reproduction, limitations |
| 6 mission records + 3 TSVs | — | Evidence and decisions |

`crates/syla_cli/src/main.rs` gained one structural change: the CLI now runs its
command on a thread with a 128 MiB stack (`COMMAND_STACK_BYTES`). Compilation is
recursive over the AST, and the debug build overran the default main-thread stack
on `compiler.syla`. This also hardens the release builds against deeply nested
programs.

## 3. Verification actually executed

All commands below were run on this machine, sequentially, on the final tree.

| Gate | Command | Result |
| --- | --- | --- |
| Check | `cargo check --workspace --locked` | pass, `Finished dev profile`, exit 0 |
| Lint | `cargo clippy --workspace --all-targets --locked -- -D warnings` | pass, no diagnostics, exit 0 |
| Tests | `SYLA_REQUIRE_CC=1 cargo test --workspace --locked --no-fail-fast` | **335 passed, 0 failed**, 66 test binaries, exit 0 |
| Release | `cargo build --release --locked --bin syla` | pass, binary runs (`SYLA 1.0.0 (Edition 2026)`) |
| Chain | `bash scripts/bootstrap.sh all` | Stage 1/2/3 built; **fixpoint** `890d56cd…` (125 819 B) |
| Conformance | `bash scripts/bootstrap.sh conformance stage{1,2,3}` | **15/15 pass at each stage** (45/45 stage-case) |

Test baseline was 330; the mission adds 5 (`bootstrap_selfhost.rs`) for 335.
No test was weakened, skipped or deleted; the five new tests are additive guards.

### Evidence classes

- Built: Stage 1 (3 356 160 B, Rust-mediated native), Stage 2 and Stage 3
  (222 208 B, MSVC `/O2`).
- Executed: Stages 1-3 compiled and ran their own output on the corpus.
- Conformant: program output and exit status compared against hand-derived
  expectations, not against another implementation's output.
- Self-compiling: Stage 1 and Stage 2 compiled `compiler.syla` itself.
- Fixpoint: Stage 2 and Stage 3 emitted byte-identical C.

### Limits of the evidence

- Only Windows 11 + MSVC 19.44 was executed. The POSIX `cc` path in
  `scripts/bootstrap.sh` is implemented but **has not been run** — this machine
  has no `cc`, `gcc` or `clang`. No claim of cross-platform bootstrap is made.
- Binary-level reproducibility is not claimed (MSVC link timestamp).
- The corpus is 15 programs; it covers the subset's constructs but is not a
  specification test suite.

## 4. Defects found and fixed during bring-up

1. `.` ambiguity — field access vs statement terminator (fixed with a
   same-line-and-identifier rule).
2. Trailing commas in list/record literals rejected by the parser.
3. Keyword matching consumed string literals (`"-"` parsed as unary minus) —
   fixed by restricting `p_is` to identifier/operator kinds.
4. `end` could not be used as a record field name.
5. Missing `Clone` / `Mutably borrow` / `borrow` prefixes in the type parser.
6. Column tracking drifted after string literals (diagnostics pointed one column
   off).
7. Division by zero reached undefined C behaviour — now `syla_div`/`syla_mod`
   trap with `runtime error: integer division by zero` and exit 1.
8. An unreadable or non-UTF-8 input silently compiled to an empty program — now
   `error[E0003]` and exit 1.
9. 5 000-level expression nesting overflowed the stack with no diagnostic — now
   `error[E2058]` at 900 levels.
10. The CLI's default main-thread stack overflowed compiling the compiler source
    in a debug build — the command thread now reserves 128 MiB.

## 5. Gaps and limitations (carried forward, not hidden)

Language scope (SYLA/0, `docs/SELF_HOSTING.md` §3): no modules, generics,
traits, closures, choice types/`match`, floating point, `Character`, `Map`/`Set`,
structured concurrency, capability *enforcement* in the self-hosted compiler, or
FFI. Programs are single files.

Compiler scope: no optimizer in the C backend (the host C compiler optimises);
`pop()` is typed `T` rather than `Option<T>`; ownership/borrow annotations are
parsed and erased, so programs compiled by the self-hosted compiler are type
checked but not aliasing checked.

Runtime scope: monotonic arena, nothing freed before exit.

Performance: the Rust-mediated Stage 1 remains ~11× slower than the C stage
(13.7 s vs 1.2 s self-compile), so bootstrap iteration should use Stage 2.

Carried forward from SYLA-006, unchanged: single `Handle` type identity,
borrowed handles, automatic handle cleanup, fine-grained incremental compilation,
VM-only reactive `Integer` signals, `await` as thread join. None of these was in
this mission's executable scope and none is claimed as resolved.

## 6. What "self-hosting" means here (§16)

Stage 1 and Stage 2 compile SYLA source to a runnable program **without invoking
the Rust compiler or any previously built SYLA compiler**. What remains is the
declared toolchain dependency: a host C compiler and `rt.c`. This is bootstrap by
construction, not simulated self-hosting; it is also not full independence from a
C toolchain, which §9 of `docs/SELF_HOSTING.md` lists as future work.

## 7. Next mission

Ordered closure path in `docs/SELF_HOSTING.md` §9. First blocking item: choice
types + `match`, needed for the compiler to express `Result`/`Option` natively
instead of the current erased-`Option` convention.
