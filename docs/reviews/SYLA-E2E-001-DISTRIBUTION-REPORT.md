# SYLA-E2E-001 — Distribution and Installation Report

Status: **IMPLEMENTED_AND_VERIFIED** for the public rc.2 installer flow on
Windows, Linux and macOS (2026-12-18). Broader E2E qualification remains
`SYLA_E2E_001_PARTIALLY_VERIFIED`.

## Version and archive identification

- Compiler/workspace/LSP/VSIX/installer/package version: `1.0.0-rc.2`.
- Historical tag/release: `v1.0.0` = Syle `1.0.0` (assets `syle-v1.0.0-*`),
  unchanged; never relabelled or used as a fallback.
- Published prerelease: `v1.0.0-rc.2`
  (https://github.com/MohandasKosanam/syla/releases/tag/v1.0.0-rc.2),
  `isPrerelease: true`, `isDraft: false`, notes
  `docs/RELEASE-NOTES-v1.0.0-rc.2.md`.
- Assets (each with a `.sha256` sidecar checked by `sha256sum -c` in the
  release workflow):
  - `syla-v1.0.0-rc.2-x86_64-pc-windows-msvc.zip` — 2,473,198 bytes, SHA-256
    `c244dcc56e77434ea5d694f89c826fbaec4b2bfa3c8b95f5a824f52819fe3d72`;
    independently re-downloaded and verified with `sha256sum -c` → OK.
  - `syla-v1.0.0-rc.2-x86_64-unknown-linux-gnu.tar.gz` — 2,587,626 bytes,
    SHA-256
    `b32a9448c0c858bfe958568571073202e03bcd25bb82a64e810d62650c44ff4d`.
  - `syla-v1.0.0-rc.2-aarch64-apple-darwin.tar.gz` — 2,352,129 bytes, with
    sidecar.
  - `syla-language.vsix` — 6,193 bytes, with sidecar.
- Binary identity: `SYLA 1.0.0-rc.2 (Edition 2026)`.

## Release workflow qualification (run `50318578256`, success)

- `Build and package` passed on `windows-latest`, `ubuntu-latest`,
  `macos-latest`: release build, identity check, deterministic packaging,
  sidecar verification.
- `Clean install and execution` passed on all three platforms using
  `scripts/qualify-install.py`: archive checksum/content/architecture checks,
  installer from local archive, module VM `81`, formatter idempotence,
  bytecode `81`, WASM, C emission, C99 `native-c` `81`, generic impl
  `42,42,text`, Rust-mediated native `81`.
- `package-vscode` and `publish-release` passed. The macOS clean-install job
  needed retries after GitHub hosted-runner capacity cancellations; the final
  rerun passed.
- Independent local Windows qualification on the development checkpoint:
  `QUALIFICATION_PASS version=v1.0.0-rc.2 platform=Windows arch=x86_64`.

## Public installation verification (run `50331020232`, success)

Workflow `.github/workflows/public-install.yml` on `origin/main` at `d4406d5`
ran the exact public one-line commands from clean runner environments:

- **Ubuntu (POSIX):** `curl -fsSL https://raw.githubusercontent.com/
  MohandasKosanam/syla/main/scripts/install.sh | sh`; version
  `SYLA 1.0.0-rc.2 (Edition 2026)`; PATH block in `~/.profile`; module VM `81`;
  formatter idempotence; bytecode `81`; WASM and C artifacts; `native-c` run
  `81`; generic impl `42,42,text` — **PASS**.
- **macOS arm64 (POSIX):** same command and checks — **PASS**.
- **Windows (PowerShell 5.1):** `powershell.exe -NoProfile -ExecutionPolicy
  Bypass -Command "irm https://raw.githubusercontent.com/MohandasKosanam/
  syla/main/scripts/install.ps1 | iex"`; installed `syla.exe` under
  `%LOCALAPPDATA%\syla\bin`; user PATH updated; same compiler checks — **PASS**
  (`PUBLIC_WINDOWS_POWERSHELL51_INSTALL_PASS`).

The public `main` branch now contains the canonical SYLA installers
(`d4406d5`). Historical `main` CI was aligned in `a1d20fe`; main CI run
`50330967157` passed on Ubuntu, Windows and macOS.

## Historical checks retained

- Legacy-named archive (`syle-*`), tampered sidecar, and `-Version v1.0.0` are
  rejected with explicit errors and no fallback.
- `scripts/install.sh` passes `sh -n` and `bash -n`; it now validates the archive
  basename before sidecar existence, matching `install.ps1`.
- `crates/syla_cli/tests/identity_distribution.rs` (6 tests) covers
  version/help/manifest parity, installer canonical strings, workflow behavior,
  public instruction audit, packaging/legacy-tag rejection and real installer
  legacy/tamper rejection.

## Remaining gaps

- Local host execution of the public POSIX command was not possible on the
  Windows host (no WSL); the Ubuntu and macOS GitHub runners provide the
  execution evidence.
- Performance/stress and full cross-backend parity qualification remain in the
  broader E2E scope.
