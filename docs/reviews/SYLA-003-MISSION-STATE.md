# SYLA-003 Mission State

> **Identity note (SYLA-IDENTITY-001):** this record predates the SYLA identity migration. Commands, crate names, environment variables and project file names quoted below are the historical `syle` spellings that were actually executed at the time. Current equivalents use `syla` — see `docs/IDENTITY_MIGRATION.md`.

- **Workspace:** `C:\Users\mohan\Downloads\syla`
- **Branch:** `syle-autonomous-correction`
- **Base checkpoint:** `0a81041` (SYLA-002 close)
- **Current phase:** Complete; final report written (`SYLA-003-ENGINEERING-REPORT.md`).
- **Last verified commit:** recorded below after each checkpoint (see "Checkpoints").

## Verified baseline (reproduced at mission start)

- Working tree clean at `0a81041`; no pre-existing user changes.
- `cargo check --workspace --locked` exit 0.
- Rust 1.100.1 (MSVC), Node v25.2.1, MSVC cl 19.44, uv CPython 3.14.10, all reused.

## Completed work

### Phase 7 — Lossless source tooling (IMPLEMENTED_AND_VERIFIED)

- `syle_lexer::tokenize_with_comments` captures every comment with span, `own_line`
  and `prev_code_end`; `syle_parser::parse_with_comments` stores them in
  `Program.comments` (inert for semantics).
- `syle_lsp::formatter::format_program_preserving_comments` (and `_with_indent`)
  re-inserts comments using statement spans from a re-parse of the formatted layout.
- CLI `syle fmt`: comment preservation by default; `--style` conversion refuses
  commented input; `--strip-comments` remains the deliberate opt-out; output is
  re-parsed and comment-counted before publication; `--write` stages to
  `<file>.syl.fmt.tmp` then renames (copy fallback on Windows).
- LSP formatting preserves comments; analysis retains comment trivia.
- Evidence: `crates/syle_cli/tests/formatter_roundtrip.rs` (5 tests), LSP protocol
  test `formatting_preserves_comments_via_lsp_protocol`, conformance CLI test.

### Phase 2 — Ownership intelligence (IMPLEMENTED_AND_VERIFIED for the slice)

Two soundness defects corrected in `crates/syle_safety`:

1. `p.x = v` with a bare-identifier object bypassed every borrowed-root check, so a
   live shared borrow observed silent mutation. Fixed by resolving the bare root;
   now E0304.
2. `borrow` parameters could write through the shared reference
   (`fn poke(borrow p: Point) { p.x = 5. }`). Now E0303; `mutably borrow` writes are
   allowed and propagate to the caller.

Verified already-sound behavior (now regression-tested): conflicting shared/exclusive
borrows (E0302), read while exclusively borrowed (E0302), move while borrowed
(E0304), partial moves with sibling access, reinitialization after move, loop-carried
moves (E0305), method receivers `borrow self` / `mutably borrow self`, implicit
borrow-on-call without movement, reborrow of `&T` into `borrow` parameters, closure
captures, generic moves.

Evidence: `crates/syle_cli/tests/ownership_intelligence.rs` (11 tests, VM + native).

### Phase 1 — Independent semantic reliability (IMPLEMENTED_AND_VERIFIED)

- Map keys are restricted to scalar types at compile time (`E0227`), including
  through `Map<Float, String>` annotations, instead of failing at runtime.
- Equality/hash contracts verified independently: `-0.0` is the same set element as
  `0.0`, nested tuples/lists compare structurally and hash consistently, records and
  choices compare by name/variant/payload, map keys round-trip for all four scalar
  types.
- Optimizer equivalence: `run` vs `run --no-opt` produce identical output and trap
  messages for the whole example corpus and for effect-ordering programs.
- WASM task warning (`no threads … inline`) prevents sequential execution being
  presented as concurrency.
- Evidence: `crates/syle_cli/tests/semantic_reliability.rs` (9 tests).

### Phase 2 (continued) & Phase 4 — Reference reads, higher-order types

- `for each` and `items[i]` read through `&T`; body annotations resolve the enclosing
  function's type parameters (`List<T>` inside a generic function).
- Function types `(T) -> U` are parseable, typed, formattable and executable on VM
  and native; closures passed to function-typed parameters infer their parameter
  types from the declared signature.
- `E0202` reference/owned mismatches now explain both safe resolutions (`Clone` or a
  `borrow` parameter).
- Evidence: `ownership_intelligence::borrowed_collections_are_iterable_indexable_and_length_aware`,
  `reference_argument_mismatch_explains_safe_alternatives`,
  `semantic_reliability::function_typed_parameters_accept_closures_on_vm_and_native`.

### Phase 10 — Four new applications + hybrid forms (IMPLEMENTED_AND_VERIFIED)

- `09_rule_engine.syl`: severity-scored validation (approve/review/block, exposure).
- `10_data_pipeline.syl`: generic select/fold over `(T) -> Boolean` / `(T) -> Integer`,
  grouping, ranking.
- `11_expense_tracker/` (`main.syl` + `ledger.syl`): multi-module, `Result`,
  aggregation, `Option` largest expense.
- `12_sales_report.syl`: fixed-width report, truncating shares, ranked totals.
- Hybrid surface forms added for the invoice and students pairs; all three forms
  lower to byte-identical IR and identical output.
- Evidence: `crates/syle_cli/tests/applications.rs` (14 tests, VM + native).

## Final status

`SYLA_ADVANCED_SEMANTIC_MATURITY_PARTIALLY_VERIFIED`

Verified phases: 1, 4, 5, 7, 10, 11, 14. Partially verified: 2, 3, 6, 8, 9, 12.
Deferred: 13. Full gate: 178 tests, 0 failed, 0 ignored; Clippy `-D warnings`
clean; release binary built; C99 applications 09/10 match the VM.

## Pending / next

- Phase 1: independent equality/hash key contracts (Float NaN, -0.0, nested keys)
  and optimizer differential equivalence.
- Phase 6: WASM synchronous profile warning + documentation.
- Phase 10: four new applications.
- Phase 8/9/11/12: coherence, backend invariants, diagnostics, tooling review.
- Final report, conformance TSV, full gate, checkpoint commit.

## Blockers

None.

## Checkpoints

| Commit | Contents |
| --- | --- |
| `0a81041` | SYLA-002 close (base) |
| `0dd6cd7` | Lossless comments + ownership soundness (162 tests) |
| `74651ea` | Function types, reference reads, map keys, 4 apps, 3-form pairs (177 tests) |
| `af650ba` | C99 application parity, D7-D10, conformance rows, final report (178 tests) |
