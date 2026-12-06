# SYLA-IDENTITY-001 — Engineering report

**Date:** 2026-12-06
**Scope:** complete identity migration from the historical `Syle` identity to
canonical SYLA across compiler, runtime, CLI, crates, environment, tooling,
documentation and build infrastructure — with no change to language semantics.
**Local result:** `SYLA_IDENTITY_MIGRATION_VERIFIED`
**Remote result:** `SYLA_GITHUB_IDENTITY_MIGRATION_VERIFIED` (rename executed
under SYLA-IDENTITY-002). Push and CI evidence live in
`docs/reviews/SYLA-IDENTITY-002-ENGINEERING-REPORT.md`

## 1. Method

The migration was executed as a sequence of verified increments, not as one
irreversible edit:

1. Recover and checkpoint the in-flight SYLA-006 work first, so the rename could
   never be confused with a behavioural regression.
2. Inventory the token in three case forms across tracked files, classifying each
   hit before touching it.
3. Apply a scripted, reviewable rename that skipped historical records and
   protected the GitHub repository slug.
4. Rename crates with Git-aware moves, then fix the workspace graph and lockfile.
5. Move the public interface (executable, banner, manifest, lockfile, environment)
   with explicit compatibility rules.
6. Move internal symbols and the host ABI, keeping representation identical.
7. Rebuild the tooling, docs and records.
8. Guard the result with a dedicated identity test binary and a residue audit.

## 2. What changed, by layer

### 2.1 Compiler identity

`target/release/syla.exe` reports:

```
SYLA 1.0.0 (Edition 2026) — Human Expression. Machine Precision.
```

The previous banner advertised a "Human-Oriented Deterministic Programming
Language"; the official tagline replaced it everywhere it appeared as branding
(help, README, playground title, extension description).

### 2.2 Crates and symbols

All 15 crates moved to the `syla_` prefix, including directory names. `Cargo.lock`
was regenerated offline and the diff is limited to the renamed path-dependency
edges and the one added edge described in §2.3 — no dependency versions changed.

Internal types became `Syla*` (`SylaVal`, `SylaText`, `SylaBytes`, `SylaManifest`,
`SylaChannel`, `SylaTask`, …). Representations were not touched: identical tags,
layouts, ownership transfer and calling conventions. This is verifiable from the
fact that every semantic, ownership, concurrency, FFI and backend-parity test
passes unchanged, including byte-level WASM binary assertions.

### 2.3 One real dependency change

`crates/syla_codegen` gained a dependency on `syla_diagnostics` so that host C
compiler discovery (`SYLA_CC`) and its legacy fallback share the single
`env_with_legacy` implementation instead of duplicating precedence logic. This is
a path dependency inside the workspace; it adds no external crate and is why
`Cargo.lock` changed at all.

### 2.4 Environment variables

Canonical `SYLA_CC`, `SYLA_REQUIRE_CC`, `SYLA_TIMINGS`. One compatibility point:

```rust
syla_diagnostics::env_with_legacy("SYLA_TIMINGS", "SYLE_TIMINGS")
```

Semantics: the canonical variable wins whenever it is present, *including when it
is empty* (`SYLA_TIMINGS=0` disables timings even if `SYLE_TIMINGS=1`); the legacy
name is consulted only when the canonical name is absent and emits one deprecation
warning per process. Both behaviours are pinned by tests.

### 2.5 Project files

`syla.toml` is written by `syla init` and searched first at every directory during
discovery. `syle.toml` is accepted when the canonical file is absent, with a
warning that names the canonical file. `syla.lock` is written by `syla pkg lock`;
`syla pkg audit` falls back to `syle.lock` with a warning.

### 2.6 Host ABI

The WASM imports are `env.syla_yield_i64`, `env.syla_yield_f64`,
`env.syla_yield_bool`, `env.syla_yield_str` and `env.syla_read_line`, and every host
adapter in this repository (Node test harnesses, benchmark runner, playground
client) was updated in the same change. Emitted modules are always regenerated from
source, so no shipped artifact is stranded on the old import names. Generated
Rust and C99 sources use `syla_` prefixes throughout.

### 2.7 Tooling

- VS Code: `name` `syla-language`, display name "SYLA Language Support", language
  id `syla`, scope `source.syla`, grammar `syntaxes/syla.tmLanguage.json`,
  configuration title `SYLA`, server path setting defaulting to `syla`.
- LSP: `serverInfo.name` = `syla-lsp`; document selectors use language id `syla`.
- Installers: install `syla` only; no `syle` alias is created.
- Benchmarks: report titles and harness invocations use `syla`.
- CI: workflow commands use `syla` targets and `SYLA_REQUIRE_CC`; the development
  branch name is unchanged and documented as pre-migration.

## 3. Verification

All commands were run against the migrated tree on Windows (Git Bash), exit status
captured directly:

| Command | Exit | Evidence |
| --- | --- | --- |
| `cargo check --workspace --locked` | 0 | finished without warnings |
| `cargo clippy --workspace --all-targets --locked -- -D warnings` | 0 | zero warnings |
| `SYLA_REQUIRE_CC=1 cargo test --workspace --locked --no-fail-fast` | 0 | 61 binaries, **288 passed, 0 failed, 0 ignored** |
| `cargo build --release --locked --bin syla` | 0 | `target/release/syla.exe`, 5,979,136 bytes |
| `cargo test -p syla_cli --test identity` | 0 | 10 identity tests passed |

`SYLA_REQUIRE_CC=1` genuinely gated the C99 work in this run: the suite fails
loudly if no host C compiler is found rather than skipping, and MSVC `cl.exe` was
used for the C99 backend tests.

### 3.1 Identity suite (`crates/syla_cli/tests/identity.rs`)

1. Executable file stem is `syla`.
2. `--version` starts with `SYLA `, names the edition, contains no historical token.
3. `--help` names `syla <command>`, carries the official tagline, and does not
   advertise a `syle` command.
4. `syla init` writes `syla.toml` and `src/main.syla`, never `syle.toml`, and the
   scaffolded project passes `check` and `run`.
5. A project on the legacy `syle.toml` still compiles, with a warning naming
   `syla.toml`.
6. `SYLA_TIMINGS=1` enables timings without warning; `SYLE_TIMINGS=1` still works
   and warns, naming `SYLA_TIMINGS`.
7. `SYLA_TIMINGS=0` beats `SYLE_TIMINGS=1`.
8. Generated Rust and C99 sources use `syla_` and contain no historical prefix.
9. Emitted WAT imports `syla_yield_i64` and contains no historical prefix.
10. Diagnostic output (human and `--diagnostic-format json`) contains no historical
    identity.

### 3.2 Execution evidence across backends

One program (`examples/01_four_styles.syla`), four backends, identical results:

| Backend | Command | Output |
| --- | --- | --- |
| Deterministic VM | `syla run examples/01_four_styles.syla` | `2000`, `2000`, `60` |
| Native (Rust-emitted) | `syla build … --target native` then run | `2000`, `2000`, `60` |
| ISO C99 via MSVC | `syla build … --target native-c` then run | `2000`, `2000`, `60` |
| WebAssembly 1.0 | `syla build … --target wasm` | 11,683-byte module; executed under Node by the workspace suite |

Also exercised directly with the new binary: `syla fmt` (formatted source on
stdout) and `syla lsp` (starts JSON-RPC over stdio).

### 3.3 One expectation that legitimately changed

`dual_form_pairs_have_expected_results` counts vowels in a sample paragraph whose
first word was the language name. `Syle` contained one lower-case vowel; `SYLA`
contains none, so the documented arithmetic changed from
`1+1+1+5+4+1+3+3 = 19` to `0+1+1+5+4+1+3+3 = 18`. The expectation, the comment in
both dual-form programs and the test were updated together; the paired
IR-equivalence test still proves both forms produce identical output. No assertion
was loosened.

## 4. Residue audit

Remaining occurrences of the historical token, all classified:

| Location | Class | Justification |
| --- | --- | --- |
| `Cargo.toml`, `README.md`, `editors/vscode/package.json`, `scripts/install.{sh,ps1}`, `docs/SOURCE_EXTENSION_MIGRATION.md` | Unrelated literal content | The GitHub repository is still named `syle-a`; links must resolve today. |
| `.github/workflows/ci.yml`, SYLA-006 records | Migration reference | The development branch keeps its remote name. |
| `docs/reviews/SYLA-002…005B-*`, `SYLE_*`, `docs/SYLE_ARCHITECTURE_AUDIT.md`, CHANGELOG entries before this one | Historical evidence | Preserved verbatim with a pre-migration identity note; rewriting them would falsify what was executed. |
| `crates/syla_diagnostics`, `syla_cli/src/{manifest,pkg,timing}.rs`, `syla_codegen/src/c99.rs` | Justified compatibility | The documented legacy read path, covered by tests. |

No unintended historical identity remains in active branding, crate names, CLI
command or help, canonical environment variables, workflows, project templates,
editor language identity or packaging configuration.

## 5. Honest limitations

- The GitHub rename and settings were performed later, under SYLA-IDENTITY-002,
  once the founder authorized them; this report describes the local half of the
  work. Remote push and CI evidence are recorded in the 002 report rather than here,
  so this record never claims remote facts it did not observe.
- The legacy compatibility paths exist because removing them immediately would
  break existing local projects and build scripts; they are scheduled for removal
  and their removal is a single helper plus tests.
- Stale helper directories (`.claude/worktrees/*`, `dist/`) still contain
  pre-migration text. They are untracked or auxiliary worktrees outside the active
  tree and were deliberately not rewritten; they are not distribution output.
- Performance was not re-baselined as part of this mission. The rename is
  semantics-preserving and the SYLA-006 measurements stand on their own; a fresh
  baseline belongs to the continuing optimization mission, not to this report.

## 6. Continuation

SYLA-006 resumes under the canonical identity; the identity mission does not gate
further local engineering, and GitHub authorization is not a prerequisite for it.
