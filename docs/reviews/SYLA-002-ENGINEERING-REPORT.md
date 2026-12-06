# SYLA-002 Engineering Report — Autonomous Resumption

> **Identity note (SYLA-IDENTITY-001):** this record predates the SYLA identity migration. Commands, crate names, environment variables and project file names quoted below are the historical `syle` spellings that were actually executed at the time. Current equivalents use `syla` — see `docs/IDENTITY_MIGRATION.md`.

**Workspace:** `C:\Users\mohan\Downloads\syla`
**Branch:** `syle-autonomous-correction`
**Checkpoints:** `b25c247` (Phase 2), `bf8a159` (Phases 3/4/10/11), plus the documentation checkpoint that follows this report
**Date:** 2026-12-03
**Final status:** `SYLA_APPLICATION_MATURITY_PARTIALLY_VERIFIED`

---

## 1. Recovery

The previous agent stopped mid-Phase 2/3 with eight uncommitted files and a
`recovery_before_verify.patch` snapshot in the repository root. The work was
preserved, reviewed file by file, and reproduced before any edit:

- `cargo check --workspace --locked` passed on the recovered tree.
- `cargo clippy --workspace --all-targets --locked -- -D warnings` passed.
- `SYLE_REQUIRE_CC=1 cargo test --workspace --locked --no-fail-fast` passed with
  **125 tests, 0 skipped**, including live MSVC C99 execution and the Python bridge.

The reported "last native Unicode-conversion correction" was confirmed present and
correct (`char::from_u32` behind an explicit `0..=0x10FFFF` range check, avoiding
`u32::try_from` in generated Rust). Nothing was reset, cleaned or reverted; the
snapshot was moved to `docs/reviews/logs/syla002-pre-verify-snapshot.patch` and
committed as recovery evidence.

## 2. Defects found and fixed

The recovered implementation was not sufficient on its own. Verification exposed
four defects in it and four in the surrounding toolchain:

| # | Defect | Impact | Fix |
| - | --- | --- | --- |
| 1 | `syle_stdlib` `to_int(Float)` saturating-cast (NaN → 0, +inf → `i64::MAX`) while VM/native/WASM/C99 traps | Backend divergence on numeric conversion | Range/NaN guard identical to `eval_cast` |
| 2 | Native emitter produced `inf_f64` / `NaN_f64` for non-finite constants | Generated Rust failed to compile | Emit `f64::NAN`/`f64::INFINITY`/`f64::NEG_INFINITY` |
| 3 | C99 emitter produced `0.0 / 0.0` for NaN constants | MSVC rejected the program (C2124) | Emit `<math.h>` `NAN`/`INFINITY` |
| 4 | WASM `MakeTuple` never stored tuple arity | Every tuple compared equal to every other tuple; tuples printed as `()` | Store arity in the value's `aux` field |
| 5 | CLI `syle fmt` emitted `<expr>` for record literals, maps, ranges, lambdas, blocks, match, `?`, `await`, `spawn` | Formatted output was unparsable | Canonical formatting delegated to the LSP's precedence-aware formatter; conversion formatter completed |
| 6 | Formatter dropped parameter ownership modifiers | Silent semantic change (`borrow` → move) | `format_param` emits `own`/`borrow`/`mutably borrow` |
| 7 | Formatter silently deleted comments | Documentation and rationale lost | `syle fmt` refuses commented sources without `--strip-comments` |
| 8 | `sys::read_line` could not distinguish EOF from an empty line | Input loops could not terminate deterministically | Added `sys::read_line_opt` on all four backends |

The recovered Phase 2 changes themselves were kept and verified: wrapping integer
arithmetic, division/remainder traps, integer power traps, conversion validation,
structural equality, C99 set/map methods, character ordering, deterministic map
keys, match-guard scope drops, `E0226` duplicate-method rejection, `match ... with`
and context-specific `E0105` help.

## 3. Verification evidence

| Gate | Command | Result |
| --- | --- | --- |
| Check | `cargo check --workspace --locked` | exit 0 |
| Lints | `cargo clippy --workspace --all-targets --locked -- -D warnings` | exit 0, 0 warnings |
| Tests | `SYLE_REQUIRE_CC=1 cargo test --workspace --locked --no-fail-fast` | **147 passed, 0 failed, 0 ignored, 0 skipped** |
| Release | `cargo build --release --locked --bin syle` | exit 0 |
| Conformance suite | `syle test conformance/spec_suite.syl` | 12 passed, 0 failed |

Logs: `docs/reviews/logs/` (`syla002-phase2-3-test.log`, `syla002-phase2-full-test.log`,
`syla002-phase4-tooling-test.log`, `syla002-final-gate.log`).

### New test suites

- `crates/syle_cli/tests/semantic_edge_cases.rs` — 6 tests, independently derived
  expectations across VM, native, WASM and MSVC C99, including six trap programs.
- `crates/syle_cli/tests/console_io.rs` — 4 tests: EOF loop on four backends,
  capability denial (`E0403`), default-allow vs privileged-capability declaration,
  and `sys::read_line` compatibility.
- `crates/syle_cli/tests/applications.rs` — 10 tests over eight applications and
  three dual-form pairs.
- `crates/syle_cli/tests/formatter_roundtrip.rs` — 2 tests covering the whole
  example corpus (idempotence, identical IR, identical output) and comment refusal.

### Application qualification (independently calculated)

| Application | Independent expected result |
| --- | --- |
| Interactive calculator | `add 3 4 = 7`; division by zero, unknown operator, non-integer, arity errors reported |
| Invoice/discount | subtotal 11292c, discount 1129c, tax 813c, total 10976c |
| Student results | averages 86/74/54, 2 of 3 pass, top Ada 86 |
| CSV processing | 4 rows, 0 rejected, 14 units, revenue 3150, north 7, top line north×4 = 1000 |
| JSON configuration | valid config, missing port, out-of-range port, invalid JSON, invalid worker count, defaults applied |
| Multi-module inventory | stock 6/2/0/4, unknown SKU reported, reorder flags correct |
| Generic collections | parcels 165/120/1, shipments 650/600/1, combined 815 |
| Filesystem automation | write → exists → 4 lines → read back → remove, capability-gated |
| Dual pairs (invoice/students/text stats) | identical canonical IR and identical VM/native output in English and concise forms |

## 4. Objective status

| Objective | Status | Notes |
| --- | --- | --- |
| A. Deep semantic correctness | Verified | Numeric, conversion, equality, guard, collection, optimizer and evaluation-order rules specified and tested on four backends |
| B. Human-expression programming | Verified | Three dual-form pairs share canonical IR byte-for-byte; ambiguous prose still rejected (`E0105`/`E0107`/`E0110`) |
| C. Interactive programming | Verified | Explicit, capability-gated EOF-aware input; validated numbers; redirection; no implicit reads |
| D. Ownership and safety | Partially verified | Move/borrow/partial-move/loop/return checks regression-covered; applications exposed the lack of borrow-by-parameter ergonomics |
| E. Standard library | Verified (documented scope) | Text/Unicode, collections, math, conversions, Option/Result, JSON, paths, fs, time, console documented with capabilities |
| F. Backend maturity | Verified for existing backends | VM, native, C99 (live MSVC) and WASM execute generated programs; direct native codegen deferred with reasoning |
| G. Interoperability | Verified | C ABI FFI executed on VM and native; CPython 3.14.10 bridge executed; capabilities enforced |
| H. Concurrency | Partially verified | VM and native use real threads; WASM runs `spawn` inline (documented); C99 rejects the operation |
| I. Real application qualification | Verified | Eight applications plus three dual-form pairs, executed on VM and native |
| J. Developer tooling | Partially verified | CLI/LSP/playground/REPL covered; formatter idempotent and semantics-preserving; comment preservation deferred and now fails closed |
| K. Self-hosting preparation | Partially verified | `selfhost/` frontend parity across VM/native/rust-compiler verified; no fixpoint claimed |

## 5. Limitations and deferred work

1. **Comment-preserving formatting.** The AST and lexer carry no comment trivia, so
   `syle fmt` refuses commented sources rather than deleting comments. A real fix
   requires comment tokens in the lexer and trivia in the AST; that is a language
   frontend change, not a formatter patch.
2. **Direct native code generation.** Cranelift or a hand-written x86-64 emitter was
   evaluated and not implemented: the existing verified native (generated Rust) and
   C99 paths already execute real programs, and replacing them without a measured
   correctness or capability gain would risk the working toolchain. Requirements
   and the decision are recorded in `docs/BACKENDS.md`.
3. **Borrow-by-parameter ergonomics.** `Borrow x` produces `&T`, which does not unify
   with a by-value parameter; functions must be written to take ownership or callers
   must `Clone`. The application suite documents workarounds; a proper fix is
   parameter-type borrowing with automatic deref on field access.
4. **Concurrency breadth.** WebAssembly has no threads: `spawn` executes inline so
   results stay deterministic, and C99 exits with an explicit unsupported-builtin
   error. True concurrency is verified on the VM and native backends only.
5. **Self-hosting.** `selfhost_stage2_fixpoint_parity` verifies that the natively
   compiled Syle selfhost frontend is deterministic across runs and that its IR
   signature (capabilities, function names/params, non-empty block bodies) matches
   `syle emit ir` for every `selfhost/*.syl` file. Despite the test name, this is
   *signature parity and determinism*, not a compiler-generation fixpoint (a
   compiler binary producing an identical compiler binary); that is not claimed.
6. **Borrowed references across backends** remain local/NLL-scoped; generic lifetime
   parameters are still out of scope for Edition 2026.

## 6. Reproducing the result

```bash
git checkout syle-autonomous-correction

cargo check --workspace --locked
cargo clippy --workspace --all-targets --locked -- -D warnings
SYLE_REQUIRE_CC=1 cargo test --workspace --locked --no-fail-fast
cargo build --release --locked --bin syle

./target/release/syle test conformance/spec_suite.syl
./target/release/syle run examples/apps/02_invoice_discount.syl
printf '4\n6\nnope\n' | ./target/release/syle run examples/apps/01_interactive_calculator.syl
```

`SYLE_REQUIRE_CC=1` turns a missing C compiler from a skip into a failure, so the
C99 execution rows cannot silently disappear.

## 7. Final status

`SYLA_APPLICATION_MATURITY_PARTIALLY_VERIFIED`

The application-facing surface — numeric and collection semantics, console I/O,
ownership checks, eight real applications in two surface forms, four executing
backends and the formatter — is verified by executed programs with independently
derived expectations. The partially verified and deferred items above are language
or toolchain features whose absence is documented, tested as failing explicitly, and
not presented as complete.
