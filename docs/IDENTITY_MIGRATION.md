# SYLA identity migration

SYLA is the canonical identity of this language and toolchain. This document is
the developer-facing guide to the migration away from the historical `Syle`
identity: what changed, what still works for compatibility, and what is still
pending.

Normative mission records live in
[`docs/reviews/SYLA-IDENTITY-001-MASTER-MISSION.md`](reviews/SYLA-IDENTITY-001-MASTER-MISSION.md),
[`SYLA-IDENTITY-001-MISSION-STATE.md`](reviews/SYLA-IDENTITY-001-MISSION-STATE.md)
and [`SYLA-IDENTITY-001-MIGRATION-MAP.tsv`](reviews/SYLA-IDENTITY-001-MIGRATION-MAP.tsv).

## 1. Canonical identity

| Kind | Canonical value |
| --- | --- |
| Project name | `SYLA` |
| Display name | `SYLA Programming Language` |
| Tagline | **Human Expression. Machine Precision.** |
| CLI command | `syla` |
| Windows executable | `syla.exe` |
| Source extension | `.syla` |
| Identifier prefix | `syla` |
| Environment prefix | `SYLA_` |
| Rust crate prefix | `syla_` |
| Language-server id / TextMate scope | `syla` / `source.syla` |

```console
$ cargo build --release --bin syla
$ ./target/release/syla --version
SYLA 1.0.0 (Edition 2026)
```

Language semantics did not change. Grammar, type system, ownership rules,
capabilities, IR, runtime representation and backend calling conventions are
identical to the state before the rename; only identity strings and symbol
prefixes moved.

## 2. What moved

- **Command and executable**: `syle` → `syla`, `syle.exe` → `syla.exe`. There is
  no legacy `syle` executable or alias; it is not installed, not advertised and
  not accepted by any code path.
- **Crates**: all 15 project crates renamed (`syle_lexer` → `syla_lexer`, …,
  `syle_cli` → `syla_cli`), including directory names, workspace members, path
  dependencies and `Cargo.lock`.
- **Types and runtime symbols**: `SyleVal`, `SyleText`, `SyleBytes`,
  `SyleManifest`, `SyleChannel`, `SyleTask` → `Syla*`; every `syle_*` helper in
  generated Rust, the C99 runtime and the WASM ABI → `syla_*`.
- **WASM host imports**: `env.syla_yield_i64`, `env.syla_yield_f64`,
  `env.syla_yield_bool`, `env.syla_yield_str`, `env.syla_read_line`. Every host
  adapter shipped here (Node test harnesses, benchmark runner, playground) uses
  the new names, and emitted modules are always regenerated from source.
- **Project files**: `syla.toml` and `syla.lock` are the canonical names written
  by `syla init` and `syla pkg lock`.
- **Editor and tooling**: VS Code extension identity, language id `syla`,
  grammar file `syntaxes/syla.tmLanguage.json`, scope `source.syla`,
  configuration section title `SYLA`, server path setting defaulting to `syla`;
  LSP `serverInfo.name` is `syla-lsp`.
- **Documentation, examples, playground, installers, CI**: all active text uses
  the canonical identity.

## 3. Compatibility that remains (deliberate, documented, removable)

| Legacy form | Behaviour | Removal condition |
| --- | --- | --- |
| `SYLE_CC` | Read only when `SYLA_CC` is unset; one-time warning names `SYLA_CC`. | Next minor release. |
| `SYLE_REQUIRE_CC` | Same fallback through the shared helper; `SYLA_REQUIRE_CC` wins. | Next minor release. |
| `SYLE_TIMINGS` | Same fallback; `SYLA_TIMINGS=0` always wins over a legacy value. | Next minor release. |
| `syle.toml` | Read when `syla.toml` is absent, with a warning that names the canonical file. Discovery checks `syla.toml` first at every directory. | Next minor release. |
| `syle.lock` | `syla pkg audit` falls back to it with a warning; `syla pkg lock` writes `syla.lock`. | Next minor release. |
| `.syl` source files | Still compile, with the long-standing `W0001` deprecation diagnostic. | Not scheduled; the diagnostic already states the canonical extension. |

Precedence rule for every variable: **the canonical `SYLA_*` name always wins,
including when it is set to an empty value**, so a project can deliberately clear
a value without the legacy name silently re-enabling it. There is one
implementation point, `syla_diagnostics::env_with_legacy`, so removal is a single
change plus the tests that pin the current behaviour.

No compatibility shim exists for the `syle` command itself. Deliberately: two
command names would keep the historical identity alive in shell history, PATH and
scripts, and this migration exists to end that.

## 4. Migrating an existing project

```console
$ git mv syle.toml syla.toml
$ git mv syle.lock syla.lock          # if present
$ grep -rIl 'SYLE_' . | xargs sed -i 's/\bSYLE_/SYLA_/g'
```

Then rebuild with `syla` and re-run the test suite. A project that keeps the old
names still builds, with the warnings listed above.

## 5. Historical records

Engineering records from before this migration keep their original wording,
commands and identifiers, because rewriting them would misrepresent what was
actually executed at the time. That applies to `docs/reviews/SYLA-002-*` through
`SYLA-005B-*`, the `SYLE_*` reports kept under `docs/reviews/`,
`docs/SYLE_ARCHITECTURE_AUDIT.md` and `CHANGELOG.md` entries prior to this
migration. Each carries or is covered by a note that it predates the rename.
Commands quoted there are historical; the current equivalents use `syla`.

## 6. Repository rename: executed (SYLA-IDENTITY-002)

The GitHub repository `MohandasKosanam/syle-a` was **renamed**, not recreated, so
its identity, stars, issues, releases and history are preserved. It is now:

- Canonical URL: <https://github.com/MohandasKosanam/syla>
- Canonical git remote: `https://github.com/MohandasKosanam/syla.git`
- Default branch: `main` (unchanged)
- Visibility: public (unchanged)
- Description: *SYLA — Human Expression. Machine Precision. Deterministic compiled
  language with Controlled English, mathematical and conventional syntax on one
  static type system.*
- Homepage: <https://mohandaskosanam.github.io/syla/>

Performed with explicit founder authorization, in this order: audit of the outgoing
commit range for secrets and sensitive artifacts, confirmation that the target name
was free, rename through the GitHub CLI, local `origin` re-pointed at the canonical
URL, repository description and homepage updated, then every active URL updated in
one commit.

### What changed and what did not

| Item | State |
| --- | --- |
| Repository name | `syle-a` → `syla` |
| `origin` remote | re-pointed at the canonical URL |
| GitHub Pages | moved with the repository: `mohandaskosanam.github.io/syla/` answers 200, the old `/syle-a/` path answers 404, so every playground link was updated |
| `github.com/MohandasKosanam/syle-a` web URL | redirects 301 to the new name |
| `raw.githubusercontent.com/.../syle-a/...` | **not** updated automatically — README install one-liners now use `.../syla/...` |
| Default branch | unchanged (`main`) |
| Development branch name | unchanged (`syle-autonomous-correction`); it is remote-backed and referenced by `.github/workflows/ci.yml` |
| Active URLs in `Cargo.toml`, README, installers, VS Code manifest | canonical `syla` |
| Historical records (`SYLA-002`…`SYLA-006`, `SYLE_*`) | keep the literal `syle-a` they were written with |

Renaming the development branch, publishing packages or extensions, creating
releases, or merging into `main` were **not** performed and are not authorized.

**Local migration status:** `SYLA_IDENTITY_MIGRATION_VERIFIED`.
**Remote rename status:** `SYLA_GITHUB_IDENTITY_MIGRATION_VERIFIED`.
**Push status:** `SYLA_GITHUB_PUSH_VERIFIED` (development branch only; `main`
untouched; tip `ce630221c2b2107ae394ee62ad0396d86b93939f`).
**Remote CI status:** `SYLA_REMOTE_CI_VERIFIED` — run `47600232157` green on
ubuntu-latest, macos-latest and windows-latest (see
`docs/reviews/SYLA-IDENTITY-002-ENGINEERING-REPORT.md`).
