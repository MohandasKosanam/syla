# Source File Extension Migration (`.syl` -> `.syla`)

The canonical source file extension for **SYLA** is **`.syla`** (superseding `.syl`).

## What Changed

- **Repository sources (`51` tracked files migrated via `git mv`)**:
  - `examples/*.syla`, `examples/apps/*.syla`, `examples/apps/11_expense_tracker/*.syla`, `examples/apps/dual/*.syla`
  - `conformance/spec_suite.syla`
  - `benchmarks/*.syla`
  - `selfhost/*.syla`
- **Compiler & CLI (`syle`)**:
  - `syle init` generates `src/main.syla`, `tests/basic_test.syla`, and `syle.toml` with `entry = "src/main.syla"`.
  - Direct invocation `syle <file.syla>`, `syle run`, `syle check`, `syle build`, `syle emit`, `syle fmt` (staging at `<file>.fmt.tmp`), `syle test`, `syle doc`, `syle graph`, `syle bench`, `syle pkg`, and `syle playground` operate on `.syla` canonically.
- **Module & Package Resolution (`syle_cli` + `syle_lsp`)**:
  - Logical `Use module <name>` imports resolve `<name>.syla` canonically across the importer directory, dependency roots (`src/lib.syla`, `src/main.syla`), and `[paths].module_paths`.
  - Project/directory discovery scans `.syla` files canonically (`syle test <dir>`, `syle bench`, `syle doc`, `syle playground`).
- **Tooling & Infrastructure**:
  - VS Code extension (`editors/vscode/package.json`) registers `.syla` as primary extension (with `.syl` retained as legacy association), TextMate grammar remains mapped via `source.syle` (`language: "syle"` for LSP compatibility).
  - GitHub Actions CI (`conformance/spec_suite.syla`), `.gitattributes`, browser WASM playground UI, `README.md`, `CONTRIBUTING.md`, `CHANGELOG.md`, `GEMINI.md`, and `docs/*.md` updated to `.syla`.

## Legacy `.syl` Compatibility Policy

1. **`.syl` is legacy, not an equal sibling.** New projects, examples, tests, and documentation exclusively use `.syla`.
2. **Explicit deprecation diagnostic (`W0001`):** Compiling an explicit legacy `<file>.syl` input directly or resolving a module when only legacy `<mod>.syl` exists succeeds for migration ergonomics while emitting warning `W0001` (`Deprecated .syl source file extension`) recommending renaming to `.syla`.
3. **Fail-closed ambiguity rejection (`E0120`):** If both `<mod>.syla` and legacy `<mod>.syl` exist for the same logical module import `Use module <mod>`, module resolution deterministically **rejects** the ambiguity with `E0120` (`Ambiguous module file extension`) rather than silently choosing one.
4. **Historical logs preserved:** Pre-migration SYLA-002/003/004 reports and baseline logs under `docs/reviews/` retain `.syl` where accurately describing historical commits.
