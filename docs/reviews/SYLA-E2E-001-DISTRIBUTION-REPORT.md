# SYLA-E2E-001 — Distribution and Installation Report

Status: **IMPLEMENTED_PARTIALLY_VERIFIED** — Windows candidate built and
clean-installed locally; public `main` correction prepared but not published;
Linux/macOS installs not executed.

## Version and archive identification

- Compiler/workspace/LSP/VSIX/installer/package version: `1.0.0-rc.2`.
- Historical tag/release: `v1.0.0` = Syle `1.0.0` (assets `syle-v1.0.0-*`),
  unchanged; never relabelled or used as a fallback.
- New local candidate:
  - `syla-v1.0.0-rc.2-x86_64-pc-windows-msvc.zip` — 2,470,258 bytes,
    SHA-256 `56c04d4d74c5e2723151f152b37ba526925b7460d1f91cbf185d32df056b861c`;
    contents `syla.exe`, `README.md`, `LICENSE`, `CHANGELOG.md`;
    sidecar verified with `sha256sum -c` → OK.
  - Binary identity: `SYLA 1.0.0-rc.2 (Edition 2026)`.

## Windows clean install (observed from empty temp directory outside checkout)

- `scripts/install.ps1 -ArchivePath <zip> -InstallDir <temp>/bin -NoPathUpdate`:
  exit 0; verified checksum, ran extracted binary with `--version`, required
  `SYLA ` output, installed `syla.exe`. Installed binary reported
  `SYLA 1.0.0-rc.2 (Edition 2026)`.
- Installed compiler, separate empty project with local module:
  VM run printed `81`; bytecode build+run printed `81`; WASM build produced
  16,853 bytes; C build succeeded; `fmt` printed canonical source.
- `-Version v1.0.0` without archive: exit 1 with explicit historical Syle
  release message; no download attempted.
- Legacy-named archive and tampered sidecar: both rejected by test, no binary
  installed.
- `-FromSource` in checkout: built release locked and installed
  `SYLA 1.0.0-rc.2 (Edition 2026)`.
- PowerShell default install path `%LOCALAPPDATA%\syla\bin`; PATH update is
  applied by default and was disabled during qualification. Windows PowerShell
  5.1 compatibility was not separately re-run in this segment (install.ps1
  avoids PS7-only syntax and was run under `powershell.exe`).

## POSIX / Linux / macOS status

- `scripts/install.sh` is canonical: repo `MohandasKosanam/syla`, only
  `syla-*` archives (rejects legacy names), mandatory SHA-256 check, binary
  identity check, `~/.local/bin` default, optional `~/.profile` PATH block,
  source-build fallback. `sh -n` and `bash -n` pass.
- It was **not executed** on Linux/macOS and no `.tar.gz` archive was built on
  this Windows host; therefore clean Linux/macOS installation is **NOT
  verified** here. Release workflow `.github/workflows/release.yml` is prepared
  to build each target via `scripts/package-release.py` and verify the `SYLA`
  identity on an authorized tag push.

## Public installation blocker

- `origin/main` still contains the legacy `syle-a` installers. The narrow fix
  is prepared in local branch `main-identity-fix` (commit `99975c8`, parent
  `e7c8b19`) and patch `docs/reviews/SYLA-IDENTITY-002-MAIN-BRANCH-FIX.patch`.
  Nothing was pushed, merged, tagged, released or redeployed.
- Until founder authorization, the public one-line installer remains defective
  and the website states that no public SYLA binary is available.
- After authorization: merge/push the main fix, push candidate commits, publish
  `v1.0.0-rc.2` prerelease with `syla-v1.0.0-rc.2-*` assets and sidecars, then
  test the exact public commands from clean environments including Windows
  PowerShell 5.1, Linux and macOS.

## Regression tests

`crates/syla_cli/tests/identity_distribution.rs` (6 tests) covers version/help/
manifest parity, installer canonical strings, workflow behavior, public
instructions audit, real packaging/legacy-tag rejection, and real installer
legacy/tamper rejection. CI now runs
`identity`, `identity_distribution`, and `release_v1`.
