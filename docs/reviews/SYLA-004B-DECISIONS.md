# SYLA-004B Engineering Decisions Log

## ADR-001 (Phase A): Canonical `.syla` Extension & Explicit Legacy `.syl` Compatibility Policy
- **Requirement:** Establish `.syla` as the canonical source file extension across the compiler, CLI, module resolver, LSP, editor plugins, playground, packaging, self-hosting frontend, CI, and documentation without breaking existing workflows silently or ambiguously selecting duplicate files.
- **Alternatives:**
  1. Hard-reject `.syl` everywhere immediately. Simple, but breaks existing standalone `.syl` user scripts without an ergonomic deprecation transition.
  2. Treat `.syl` and `.syla` as equal siblings everywhere. Rejected by mission policy (§3 A9: `.syl` must be legacy, not an equal alternative, and dual modules must never pick silently).
  3. Canonical `.syla` everywhere (scaffolding, workspace indexing, tests, CI, docs, discovery) with narrow legacy `.syl` fallback for explicit CLI file arguments / single-extension module fallback paired with explicit deprecation warning (`W0001`), AND hard ambiguity error (`E0120`) whenever both `mod.syla` and `mod.syl` exist in the same resolved directory.
- **Decision:** Alternative 3. Specifically:
  - `syle init` generates `src/main.syla` and `tests/basic_test.syla` (`[package].entry = "src/main.syla"`).
  - Package discovery (`syle_cli::pkg`), workspace discovery (`syle test <dir>`, `syle doc <dir>`, `syle bench <dir>`, `syle playground`), and `Use module foo` resolve `.syla` canonically (`src/lib.syla`, `src/main.syla`, `<dir>/<mod>.syla`).
  - If both `<mod>.syla` and `<mod>.syl` exist for a logical module path `foo`, module resolution fails closed with `E0120` ("Ambiguous module extension: both `.syla` and `.syl` exist") rather than guessing.
  - If only legacy `<mod>.syl` exists (or an explicit `.syl` file path is compiled/run directly), compilation emits diagnostic warning `W0001` ("Legacy `.syl` file extension is deprecated; rename to `.syla`") so existing external scripts continue working with clear migration guidance while zero maintained repo code uses `.syl`.
  - `syle fmt --write` uses `<file>.fmt.tmp` (works cleanly for `.syla` and legacy `.syl`).
- **Verification:** Covered by dedicated `source_extension_migration` tests (canonical `.syla`, legacy `.syl` `W0001` warning, ambiguous dual `.syla`+`.syl` `E0120` rejection) plus full `--workspace --locked` gate.
