# SYLA-003 Engineering Report

> **Identity note (SYLA-IDENTITY-001):** this record predates the SYLA identity migration. Commands, crate names, environment variables and project file names quoted below are the historical `syle` spellings that were actually executed at the time. Current equivalents use `syla` — see `docs/IDENTITY_MIGRATION.md`.

## 1. Starting repository state

`C:\Users\mohan\Downloads\syla`, branch `syle-autonomous-correction`, clean tree at
`0a81041` (SYLA-002 close, `SYLA_APPLICATION_MATURITY_PARTIALLY_VERIFIED`). Baseline
reproduced at mission start: `cargo check --workspace --locked` exit 0, 147 workspace
tests passing, MSVC `cl` 19.44, Rust 1.100.1, Node v25.2.1 and uv CPython 3.14.10
reused from the host. Mission state, decisions and master mission were created before
any code change.

## 2. New and corrected language capabilities

- `(T) -> U` function types: parsed (`parse_type_expr_inner`), checked (call arity
  E0208, argument types), formatted, and executable on VM and native.
- Bidirectional lambda inference: closures passed to `(T) -> U` parameters adopt the
  declared parameter types (`check_expr_with_hint`), so `select(ledger, |txn| ...)`
  needs no annotations.
- Generic body annotations resolve the enclosing function's type parameters
  (`List<T>` inside a generic function).
- Map keys are restricted to `String`/`Integer`/`Boolean`/`Character` at compile
  time (`E0227`), including through annotations; `Set<Float>` remains allowed.
- Reads through references: `for each` and `items[i]` accept `&T`.
- C99 runtime additions: closures/function values, `String` methods (codepoint
  `len`, Unicode `trim`, `contains`, `starts_with`, `ends_with`, `repeat`,
  ASCII-only `upper`/`lower` with explicit rejection of non-ASCII), map
  `get`/`insert`/`entries`, `collections::sort`, `List.reverse`/`List.sort`
  (both non-mutating, matching the VM).
- Diagnostics: `E0202` now explains the shared/exclusive reference alternatives;
  C99 unsupported method/builtin failures name the operation.

## 3. Advanced Controlled English improvements

No new ambiguous forms were introduced. The new type syntax is symbolic and
unambiguous. The three surface styles (English, concise, hybrid) were extended to two
new substantial programs (`dual/invoice_hybrid.syl`, `dual/students_hybrid.syl`) with
byte-identical canonical IR verified by `syle emit ir` diffs.

## 4. Mathematical notation improvements

None were required; `(T) -> U` adds no operator or precedence change. Existing
arithmetic precedence is untouched and the optimizer differential tests cover it.

## 5. Context-resolution semantics

No contextual reference forms (pronouns such as "it") were added. Deterministic
resolution continues to rely on lexical scope, declarations and types; adding
probabilistic inference would violate the language philosophy and was deferred.

## 6. Ownership and borrowing changes

Two soundness defects were fixed and the ergonomic model was extended:

1. Field assignment through a bare identifier root (`p.x = 1.`) bypassed active borrow
   checks; it now resolves the root and rejects mutation while borrowed (`E0304`).
2. Writing through a `borrow` parameter (`fn poke(borrow p: Point) { p.x = 5. }`) was
   accepted; it is now `E0303`. `mutably borrow` writes remain allowed.
3. Reading through references (iteration, indexing) is permitted without cloning.

Already-correct behavior is now regression-tested: E0301, E0302, E0305, partial
moves, reinitialization after move, method receivers, reborrows and closures.

## 7. Resource-management guarantees and limitations

Deterministic cleanup on scope exit, early return, `?` propagation, loop exit and
task completion remains verified by existing tests. References cannot outlive their
scope (E0306). The language still does not claim Rust-equivalent memory safety:
there is no lifetime polymorphism, and no destructive-move analysis beyond the
documented NLL approximation.

## 8. Type-system improvements

Function types and lambda hints as above; trait bounds, generic substitution and
method resolution are unchanged and covered by existing tests. Higher-order helpers
can now be written generically with `(T) -> U` (application 10).

## 9. Effect and capability correctness

Capability checks apply inside closures and generic higher-order calls (probes:
`let f = |p| fs::read_file(p).` and `fn indirect<T>(f: (T) -> String, x: T)` both
produce E0401 without a `FileRead` declaration). No alternate call path was found
that bypasses a declaration.

## 10. Concurrency execution-model status

VM and native use real threads; message order and task-trap propagation verified.
WASM executes spawned bodies inline and is now an *explicit* deterministic
single-threaded profile: the compiler prints a warning on WASM builds containing
tasks, and the documentation no longer implies parallelism. C99 has no task runtime
and rejects those programs at runtime with a named builtin error.

## 11. Formatter comment-preservation results

Comments are captured by the lexer as side trivia, attached to statement spans and
re-emitted by the formatter; formatting is idempotent, preserves canonical IR and
program output, and the CLI refuses `--style` conversion on commented input.
`--strip-comments` is the explicit opt-out. `--write` stages a `.tmp` file and only
publishes after re-parse and comment-count validation. LSP formatting preserves
comments (protocol-level test).

## 12. Standard-library improvements

Map key restriction plus deterministic sorted iteration; `String` methods now have
C99 implementations with documented ASCII-only limits for case mapping.

## 13. Backend execution results

- VM: all suites pass.
- Native (Rust-mediated): all suites pass.
- C99: worked/method/builtin dispatch extended; applications 09 and 10 now compile
  **and run** with output byte-identical to the VM
  (`c99_backend_executes_application_programs_with_vm_parity`).
- WASM: structural emission and trap tests pass; execution of host-import programs
  still requires a host shim (documented boundary).
- No direct machine-code backend was added (D6 unchanged).

## 14. Real application qualification

Four new applications (`09_rule_engine.syl`, `10_data_pipeline.syl`,
`11_expense_tracker/` with `main.syl` + `ledger.syl`, `12_sales_report.syl`) with
independently computed expected output, VM + native verification and C99 parity for
09/10. Hybrid forms for the invoice and students programs lower to byte-identical IR.

## 15. Developer tooling improvements

Diagnostics for reference/owned mismatches now suggest the two safe resolutions; C99
failures name the method or builtin; formatter CLI safety and LSP comment
preservation were verified.

## 16. Self-hosting status

No new compiler component was implemented in the language and no compiler-generation
fixpoint was attempted. Existing generated-compiler components remain unchanged and
must not be described as self-hosting.

## 17. Architecture complexity assessment

Approach: smallest sound changes; no new dependencies; one new syntax form; runtime
additions confined to the existing C99 emitter. Maintainability: the C runtime grows
but stays centralized; the function-type form reuses the existing `TypeExpr`. Risks:
C99 runtime now duplicates some semantics from the VM (string/map/list behavior);
tests pin those behaviors to the VM.

## 18. Exact verification commands and outcomes

```
cargo check --workspace --locked                     # exit 0
SYLE_REQUIRE_CC=1 cargo clippy --workspace --all-targets --locked -- -D warnings   # exit 0
SYLE_REQUIRE_CC=1 cargo test --workspace --locked --no-fail-fast                  # exit 0
cargo build --release --locked --bin syle             # exit 0
```

`SYLE_REQUIRE_CC=1` forces the C99 rows to run instead of being skipped.
Final suite: **178 passed, 0 failed, 0 ignored**. Logs:
`docs/reviews/logs/syla003-final-clippy.log`, `-final-tests.log`, `-final-release.log`
and the checkpoint logs in the same directory. Earlier checkpoint: 162 → 177 → 178
tests as suites were added.

## 19. Dependency changes

None. The workspace lockfile is unchanged; builds remain offline-capable after the
initial fetch.

## 20. Local checkpoints

- `0dd6cd7` — lossless comments and ownership soundness (162 tests).
- `74651ea` — function types, reference reads, map keys, four applications
  (177 tests).
- final commit — C99 runtime parity for applications 09/10 and documentation
  (178 tests).

## 21. Remaining safety limitations

- No lifetime polymorphism; references are scope-verified.
- `E0305` rejects `x = f(x)` moves inside loops (Rust permits reinitialization).
- C99 `upper`/`lower` are ASCII-only and fail explicitly otherwise.
- WASM has no true thread concurrency; its inline profile is deterministic.
- C99 lacks FFI, Python host, filesystem and concurrency.
- The runtime still does not claim memory safety equal to Rust.

## 22. Compatibility changes

- `Map<Float, V>` (and other non-scalar keys) is now a compile-time error
  (`E0227`); such programs previously failed at runtime.
- C99 application 10 previously failed with "Unsupported method"; it now runs.
- No existing valid program changed meaning; the full suite passes.

## 23. Deferred objectives

- Direct native machine-code backend (deferred, as in SYLA-002).
- Genuine compiler-generation fixpoint / full self-hosting.
- Shared stdlib metadata between compiler, LSP, VM and backends.
- LSP hover/completion specifics for function types.
- Move-then-reinitialize inside loops.
- Unicode case mapping in C99.

## 24. Precise next engineering action

Implement move-then-reinitialize dataflow in `syle_safety` (a variable moved inside a
loop and reassigned before any use should not be E0305), with tests mirroring Rust's
`x = f(x)` loop pattern, then re-run the full gate.

---

# Overall completion status

`SYLA_ADVANCED_SEMANTIC_MATURITY_PARTIALLY_VERIFIED`

Justification: phases 1, 4, 5, 7, 10, 11 and 14 are implemented and verified with
positive and negative tests; ownership, stdlib, backends and toolchain are verified
for the described slices with explicit documented limitations; self-hosting remains
deferred.
