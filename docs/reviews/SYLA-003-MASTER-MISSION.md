# SYLA-003 Master Mission — God Mode Phase 3

> **Identity note (SYLA-IDENTITY-001):** this record predates the SYLA identity migration. Commands, crate names, environment variables and project file names quoted below are the historical `syle` spellings that were actually executed at the time. Current equivalents use `syla` — see `docs/IDENTITY_MIGRATION.md`.

Complete, self-contained statement of the SYLA-003 mission so a future agent can
resume from the repository alone.

## Identity and authority

- Authorized workspace: `C:\Users\mohan\Downloads\syla` only.
- Project: SYLA (`syle` compiler, `.syl` sources).
- Autonomous engineering authority: inspect, design, implement, correct, refactor,
  test, document, checkpoint locally. No founder approval for routine decisions.
- Never: access other language projects, destroy user work, rewrite history
  destructively, expose credentials, push, publish, buy, or install unneeded
  software. Local commits and local verification only.

## Philosophy

Human Expression. Machine Precision. Controlled English, mathematical notation,
conventional syntax and hybrids share one deterministic typed IR. No AI model may
determine the semantics of valid source. Executable English grammar stays English;
Unicode application data stays fully supported.

## Objectives (all phases)

1. **Phase 0 — Recovery.** Verify workspace, branch, HEAD, staged/untracked work,
   reproduce the baseline, discover MSVC/SDK/Python/Node, maintain persistent state.
2. **Phase 1 — Independent semantic reliability.** Integer wrapping, division and
   remainder traps, signed boundaries, exponentiation, conversions, NaN, infinity,
   negative zero, Unicode scalars, equality, ordering, hashing, containers,
   evaluation order, error propagation, optimizer equivalence. Independent
   expectations, not only backend agreement. Hash/equality key contracts.
3. **Phase 2 — Ownership intelligence.** Define owned/copy/move/borrow/mutable
   borrow/reborrow/lifetimes/aliasing/partial move/reinitialization/cleanup. Safe
   automatic borrowing and reborrowing where the parameter type determines it;
   never silently move, clone, allocate, extend lifetimes or create conflicting
   borrows. Control-flow ownership across branches, loops, guards, returns, `?`,
   closures, generics. Resource cleanup across backends. Positive and negative
   tests, including realistic applications.
4. **Phase 3 — Context-aware Controlled English.** Consistency of binding,
   mutation, functions, comparisons, arithmetic, conditions, loops, matching,
   transformations, ownership, I/O. Deterministic contextual resolution from
   grammar, scope, declarations, types and signatures. No pronouns or probabilistic
   reference. Mathematical notation only with formal lexing, precedence, typing,
   diagnostics and IR lowering. Layout independence without ambiguous boundaries.
5. **Phase 4 — Type and abstraction maturity.** Traits, impls, generics, bounds,
   default methods, method resolution, inference, matching, destructuring,
   Option/Result. Reject unresolved inference; meaningful diagnostics. Higher-order
   operations with correct ownership and closure captures.
6. **Phase 5 — Effects and capability security.** Declarations express requirements,
   never grants. Verify enforcement through direct/indirect calls, closures,
   generics, modules, dependencies, all backends, playground. Fix bypasses. Console
   I/O maturity keeping `sys::read_line_opt` EOF semantics and `sys::read_line`
   compatibility.
7. **Phase 6 — Execution model.** Sequential, structured concurrency, event-driven
   only when sound. Resolve WASM synchronous `spawn` honestly: implement concurrency,
   define an explicit synchronous profile, or reject at compile time. No timing-based
   assertions; bounded deterministic concurrency tests.
8. **Phase 7 — Lossless source tooling (mandatory).** Comment-preserving formatter:
   line, block, documentation, between declarations, inside expressions, inside
   nested blocks; literal contents, ownership modifiers, punctuation. Parse-format-
   parse equivalence, IR equivalence, idempotence, comment content and placement,
   compilation, runtime equivalence. Malformed input must never overwrite source.
   Style conversion must preserve meaning and comments or refuse.
9. **Phase 8 — Standard library coherence.** Canonical signature, ownership, errors,
   capabilities, backend support, platform limits and conformance tests per public
   operation. Share normative metadata where practical. Distinguish bytes, scalars
   and graphemes.
10. **Phase 9 — Backend architecture.** Typed IR is the semantic source of truth. VM,
    generated Rust, C99 and WASM verified; unsupported operations rejected
    explicitly. Systematic container-layout invariants for WASM; defined behavior and
    portability review for C99. Direct native codegen only with measured need.
11. **Phase 10 — Application qualification.** At least four new substantial
    applications/libraries exercising new capabilities, with realistic input,
    independently calculated expectations, valid and invalid cases, error handling,
    ownership behavior, module structure, capabilities and verified execution. Two
    substantial computations in English/concise/hybrid with IR and runtime
    comparison. Revisit programs previously restructured around ownership limits.
12. **Phase 11 — Deterministic diagnostics.** Syntax ambiguity, undefined names,
    statement boundaries, conversions, inference failures, trait conflicts,
    ownership and lifetime violations, capability denial, unsupported backend
    operations, imports, runtime errors. Stable codes; ownership explanations
    (created, moved, borrowed, alternatives); human and JSON aligned; no false fixes.
13. **Phase 12 — Developer toolchain.** CLI, REPL, formatter, LSP, docs generator,
    semantic inspection, test runner, manifests, lockfiles, playground share one
    semantic truth. LSP correctness for generics, trait methods, ownership, modules,
    contextual keywords, diagnostics, completion, definition, rename, references,
    formatting, verified through protocol tests. Playground limits enforced.
14. **Phase 13 — Self-hosting and specification independence.** Bounded, genuine
    compiler-component improvement verified against the production compiler. Never
    claim self-hosting without a compiler buildable from language source producing
    the next working stage.
15. **Phase 14 — Complexity control.** Every abstraction justified by benefit,
    correctness, security, maintainability, test cost, backend cost, compatibility,
    usability. Dependencies allowed when they reduce risk; pins and offline builds
    preserved.

## Verification gates

```
cargo check --workspace --locked
cargo clippy --workspace --all-targets --locked -- -D warnings
SYLE_REQUIRE_CC=1 cargo test --workspace --locked --no-fail-fast
cargo build --release --locked --bin syle
syle test conformance/spec_suite.syl
```

Plus: live C compiler, Python interop, WASM execution, ownership positive/negative,
capability enforcement, formatter round trips and comment preservation, LSP protocol,
backend differential execution, optimizer equivalence, malformed input, resource
limits, offline builds.

## Checkpoint policy

Implement a vertical slice → focused regression tests → targeted verification →
fix → full verification → inspect diff → update specs → update decision log →
update mission state → local commit → continue. Record blockers precisely; never
mark incomplete work complete.

## Final report

Requires the 24 numbered sections (starting repository state, capabilities,
Controlled English, notation, context resolution, ownership, resource guarantees,
types, effects, concurrency, formatter, stdlib, backends, applications, tooling,
self-hosting, complexity, commands and outcomes, dependencies, checkpoints,
remaining limitations, compatibility changes, deferred objectives, next action) and
one status token: `SYLA_ADVANCED_SEMANTIC_MATURITY_VERIFIED`,
`SYLA_ADVANCED_SEMANTIC_MATURITY_PARTIALLY_VERIFIED` or
`SYLA_ADVANCED_SEMANTIC_MATURITY_BLOCKED`.
