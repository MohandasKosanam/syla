# SYLA — repository engineering instructions

These instructions are binding for every change in this repository, including
autonomous SYLA missions. They encode the permanent engineering acceptance policy
adopted after SYLA-006 (2026-12-05).

## Canonical identity

Set by SYLA-IDENTITY-001; see `docs/IDENTITY_MIGRATION.md` and
`docs/reviews/SYLA-IDENTITY-001-MIGRATION-MAP.tsv`.

- Project name `SYLA`, display name `SYLA Programming Language`, tagline
  **Human Expression. Machine Precision.**
- CLI command and executable: `syla` / `syla.exe`. There is no `syle` command and
  no `syle` alias; do not add one.
- Identifier prefix `syla`; crate prefix `syla_`; environment prefix `SYLA_`.
- Project files: `syla.toml` and `syla.lock`. The pre-migration names are read-only
  compatibility paths with deprecation warnings — never write them.
- Internal types use `Syla*` (`SylaVal`, `SylaText`, `SylaBytes`, …); runtime and
  generated-code helpers use `syla_*`; WASM host imports are `env.syla_*`.
- Historical `Syle` wording belongs only in pre-migration engineering records,
  explicit migration documentation and justified compatibility code. A change that
  reintroduces it into active branding, crates, commands, environment variables or
  tooling is a defect; `crates/syla_cli/tests/identity.rs` guards it.
- Canonical repository: `https://github.com/MohandasKosanam/syla` (formerly
  `syle-a`; the old web URL redirects). Active URLs must use `syla`. Historical
  engineering records keep the `syle-a` spelling they were written with.

## Language and layout

- Canonical source extension: `.syla` (`Edition 2026`).
- Workspace crates: `syla_lexer`, `syla_parser`, `syla_ast`, `syla_sema`,
  `syla_types`, `syla_ir`, `syla_opt`, `syla_codegen` (VM-independent backends:
  `native`, `c99`, `wasm`/`wasm_rt`), `syla_vm`, `syla_stdlib`, `syla_cli`,
  `syla_lsp`, `syla_diagnostics`, `syla_safety`, `syla_ai_bridge`.
- Mission records live in `docs/reviews/SYLA-*-MISSION-STATE.md` and
  `docs/reviews/SYLA-*-ENGINEERING-REPORT.md`.

## Verification gates

```
cargo check --workspace --locked
cargo clippy --workspace --all-targets --locked -- -D warnings
SYLA_REQUIRE_CC=1 cargo test --workspace --locked --no-fail-fast
cargo build --release --locked --bin syla
```

`SYLA_REQUIRE_CC=1` makes a missing host C compiler a hard failure rather than a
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
