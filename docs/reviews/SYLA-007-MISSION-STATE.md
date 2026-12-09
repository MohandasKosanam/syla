# SYLA-007 — mission state

**Mission:** absolute autonomous self-hosting and compiler independence.
**Baseline checkpoint:** `e59991c` (branch `syle-autonomous-correction`).
**State:** complete for the documented scope; limitations recorded.

## Classification (exactly one primary, plus one supporting)

- **`SYLA_SUBSET_SELF_HOSTING_VERIFIED`** — the SYLA-written compiler
  (`selfhost/syla0/compiler.syla`, 2 400 lines of SYLA) lexes, parses,
  type-checks and lowers SYLA/0 source to C99 by itself, including its own
  source, and the resulting Stage 2 binary passes the full conformance corpus.
- **`SYLA_BOOTSTRAP_REPEATABILITY_VERIFIED`** — Stage 0 → 1 → 2 → 3 all succeed
  and Stage 2 and Stage 3 emit byte-identical C
  (`890d56cdafc516b822da02dffe790ef9ec6c61cf05894888a35fa09a92c3cbc7`,
  125 819 bytes). Fixpoint is claimed at the C artifact level only: the PE
  executables are equal in size but not byte-identical (MSVC link timestamp).

Carried forward, unchanged: `SYLA_COMPREHENSIVE_COMPILER_MATURITY_PARTIALLY_VERIFIED`
(SYLA-006).

**Explicitly not claimed:** `SYLA_FULL_LANGUAGE_SELF_HOSTING_VERIFIED`. General
generics, traits, closures and higher-order functions, `Map`/`Set`,
Unicode-correct text indexing, structured concurrency, capabilities and FFI are
outside SYLA/0. Inside it (SYLA-007B increments): choice types and `match`,
native `Option`/`Result`, token-level modules, `Float`, `Character` and
`Bytes`.

## Evidence index

| Artifact | Location |
| --- | --- |
| Stage artifacts, hashes, timings | `docs/reviews/SYLA-007-BOOTSTRAP-RESULTS.tsv` |
| Conformance (per stage, 15 cases) | `docs/reviews/SYLA-007-CONFORMANCE-RESULTS.tsv` |
| Performance | `docs/reviews/SYLA-007-BENCHMARK-RESULTS.tsv` |
| Architecture, subset, reproduction | `docs/SELF_HOSTING.md` |
| Decision log | `docs/reviews/SYLA-007-DECISIONS.md` |
| Engineering report (gates, gaps) | `docs/reviews/SYLA-007-ENGINEERING-REPORT.md` |
| Raw run artifacts | `build/bootstrap/` (git-ignored) |
| Regression suite | `crates/syla_cli/tests/bootstrap_selfhost.rs` |

## Reproduce

```bash
bash scripts/bootstrap.sh all
bash scripts/bootstrap.sh conformance stage1
bash scripts/bootstrap.sh conformance stage2
bash scripts/bootstrap.sh conformance stage3
cargo test -p syla_cli --test bootstrap_selfhost
SYLA_BOOTSTRAP=1 cargo test -p syla_cli --test bootstrap_selfhost -- --nocapture
```

Verified host: Windows 11, MSVC 19.44 (`cl` via `vcvars64.bat`), rustc stable.
The POSIX/`cc` branch of `scripts/bootstrap.sh` is implemented but **not executed
here** — no `cc`, `gcc` or `clang` exists on this machine.

## Next mission starting point

`docs/SELF_HOSTING.md` §9 lists the ordered closure path to full-language
self-hosting. General generics and traits come first, then closures and
higher-order functions, Unicode-correct text indexing, and `Map`/`Set`.
Choice types, `match`, native `Option`/`Result`, `Float`, `Character`, `Bytes`
and token-level modules are already in the subset and guarded by the corpus.
