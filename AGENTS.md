# SYLA — repository engineering instructions

These instructions are binding for every change in this repository, including
autonomous SYLA missions. They encode the permanent engineering acceptance policy
adopted after SYLA-006 (2026-12-05).

## Language and layout

- Canonical source extension: `.syla` (`Edition 2026`).
- Workspace crates: `syle_lexer`, `syle_parser`, `syle_ast`, `syle_sema`,
  `syle_types`, `syle_ir`, `syle_opt`, `syle_codegen` (VM-independent backends:
  `native`, `c99`, `wasm`/`wasm_rt`), `syle_vm`, `syle_stdlib`, `syle_cli`,
  `syle_lsp`, `syle_diagnostics`, `syle_safety`, `syle_ai_bridge`.
- Mission records live in `docs/reviews/SYLA-*-MISSION-STATE.md` and
  `docs/reviews/SYLA-*-ENGINEERING-REPORT.md`.

## Verification gates

```
cargo check --workspace --locked
cargo clippy --workspace --all-targets --locked -- -D warnings
SYLE_REQUIRE_CC=1 cargo test --workspace --locked --no-fail-fast
cargo build --release --locked --bin syle
```

`SYLE_REQUIRE_CC=1` makes a missing host C compiler a hard failure rather than a
skip, so C99 execution is genuinely exercised. Do not weaken, skip or delete a
test to make a gate pass.

Never push to a remote without explicit authorization.

## Permanent no-placeholder policy

A feature may **not** be described as implemented or verified while its required
behaviour contains any of:

- stub implementations;
- constant placeholder results;
- empty function bodies;
- unconditional default values;
- ignored semantic inputs;
- simulated functionality;
- missing ownership behaviour;
- missing error handling;
- unsupported operations presented as supported;
- unverified backend-specific approximations.

Scaffolding is allowed only while it is explicitly labelled experimental or
incomplete. Never silently ship placeholder functionality.

An unsupported backend capability must fail explicitly (documented `Err` value or
trap with a clear message), never return a fabricated success value. Example: on
`wasm32` there is no file host import, so `fs::read_bytes`/`fs::write_bytes`
return an explicit `Err("binary file operations are not supported on the wasm32
backend")`.

## Evidence levels

Every engineering report must distinguish these levels; one is never proof of
another:

1. source code written;
2. compiler check passed (`cargo check`);
3. backend artifact generated (`.wasm`, `.exe`, `.c`);
4. backend artifact validated (wasm validator / C compiler accepted it);
5. program executed;
6. expected semantic behaviour verified (independent expectations);
7. cross-backend conformance verified (actual outputs compared);
8. independent regression qualification completed (tests that fail on a stub).

Existing tests passing is not evidence for a newly introduced feature. Never
claim four-backend parity unless all four were executed and compared. Record
exact test counts, not approximations.

## Classification vocabulary

Use exactly one of: `IMPLEMENTED_AND_VERIFIED`, `IMPLEMENTED_PARTIALLY_VERIFIED`,
`EXPERIMENTAL`, `DEFERRED`, `BLOCKED`. `IMPLEMENTED_AND_VERIFIED` requires the
declared acceptance criteria to be met with level-6/7 evidence.

## Working method

1. Inspect the actual repository state and code; do not trust prior completion
   summaries.
2. When a helper fails, inspect the exact failure, find the cause, decompose the
   implementation into smaller correctly typed components, implement and test
   them, integrate, verify behaviour, checkpoint, continue.
3. Add tests whose expectations are derived independently and that fail if the
   implementation is replaced by a stub.
4. Checkpoint verified work locally (commit) with precise evidence in the message.

## Checkpointing

Create local commits for verified work. Do not rewrite published history, do not
push without authorization, and keep security, ownership and capability
guarantees intact.
