# SYLA-IDENTITY-002 — Public Distribution Identity Audit and Correction

Date: 2026-12-16
Branch: `syle-autonomous-correction` (development branch; base `dcfc2ac`)
Status: **IMPLEMENTED_PARTIALLY_VERIFIED** — local code, tests, Windows
archive and clean install verified; public `main` correction prepared but not
pushed/merged/published (needs founder authorization).

## 1. Founder-reported defect and observed root cause

Public command:

```powershell
irm https://raw.githubusercontent.com/MohandasKosanam/syla/main/scripts/install.ps1 | iex
```

Observed public state (read-only inspection of this repository):

- `origin/main` is the historical release commit `e7c8b19` ("Release Syle
  v1.0.0 (Edition 2026)"). Its `scripts/install.ps1` uses
  `$Repo = "MohandasKosanam/syle-a"`, `$InstallDir = "$env:LOCALAPPDATA\syle\bin"`,
  archive `syle-$Version-x86_64-pc-windows-msvc.zip` and installs `syle.exe`.
  Its `scripts/install.sh` is the same legacy form (`SYLE_VERSION`, `SYLE_REPO`,
  `syle-<version>-<target>.tar.gz`, `syle` binary).
- GitHub release `v1.0.0` on `MohandasKosanam/syla` still holds historical
  assets: `syle-v1.0.0-x86_64-pc-windows-msvc.zip`, `syle-v1.0.0-<linux/darwin>`
  archives and `syle-language.vsix.sha256` (plus a later `syla-language.vsix`).
  Tag `v1.0.0` is `e7c8b19`-based and was not moved or changed.
- The development-branch `install.ps1`/`install.sh` used the correct SYLA
  names but defaulted to `v1.0.0`; `syla-v1.0.0-<target>` does not exist in the
  historical release, so the default download could not work and pointed at an
  ambiguous legacy version.
- The development website still showed the `main` one-line installers, which
  installed the historical compiler.
- Version metadata was split: workspace/CLI/LSP/VSIX said `1.0.0`, the local
  archive was `v1.0.0-rc.1`, and `docs/RELEASE-CANDIDATE.md` described `rc.1`.

No existing SYLA release archive had ever been published.

## 2. Corrections applied on the development branch

### Canonical version reconciliation

- Workspace version `1.0.0-rc.2` (`Cargo.toml`, `Cargo.lock` all 16 crates).
- CLI version derives from `CARGO_PKG_VERSION`: `SYLA 1.0.0-rc.2 (Edition 2026)`.
- LSP `serverInfo.version` derives from `CARGO_PKG_VERSION`.
- VS Code manifest `editors/vscode/package.json` version `1.0.0-rc.2`.
- Installer default tag `v1.0.0-rc.2`; `scripts/package-release.py` default
  `v1.0.0-rc.2`; archive `syla-v1.0.0-rc.2-<target>.{zip,tar.gz}`.
- README, website pages and `docs/RELEASE-CANDIDATE.md` state `1.0.0-rc.2`.
- Explicitly rejects `v1.0.0` as a packaging/install version because that tag
  is the historical Syle release.

### Installers (`scripts/install.ps1`, `scripts/install.sh`)

- Canonical repository `MohandasKosanam/syla`, executable `syla.exe` / `syla`.
- Windows default install directory `%LOCALAPPDATA%\syla\bin`; POSIX default
  `~/.local/bin` (unchanged canonical SYLA path). No Syle directory is touched.
- Only archives whose basename starts with `syla-` (and does not contain a
  legacy identity) are accepted; the SHA-256 sidecar is mandatory.
- The extracted binary is executed with `--version` before installation; its
  output must start with `SYLA ` and must not contain `syle` (case-insensitive).
  A failed check aborts without installing.
- Missing release archives or download failures produce a clear message with
  source-build instructions and never fall back to legacy assets.
- `-FromSource` / `--from-source` build with `cargo build --release --locked --bin syla`
  and verify the built binary identity. Auto source detection requires
  `syla_cli` in `Cargo.toml`, so an old Syle checkout is never built as SYLA.
- Explicit local archive mode takes precedence over checkout auto-detection
  (`-ArchivePath` / `SYLA_ARCHIVE`).
- PATH: Windows adds the install directory to the user PATH when absent
  (`-NoPathUpdate` opts out, used in qualification); POSIX adds a marked block
  to `~/.profile` when absent (`SYLA_NO_PROFILE_UPDATE=1` opts out).

### Packaging and release workflow

- `scripts/package-release.py` rejects `v1.0.0`, normalizes the `v` prefix,
  runs the binary on the host to verify `SYLA ` identity and matching version,
  and writes deterministic archives with SHA-256 sidecars.
- `.github/workflows/release.yml` builds with `--locked`, verifies the binary
  reports SYLA (not legacy), rejects legacy identity, and packages via
  `package-release.py` so archive naming/checksums use one code path.

### Main-branch correction prepared (not pushed, not merged)

Local branch `main-identity-fix` (commit `99975c8`, parent `e7c8b19`) contains
only the narrow correction required for public installation entry points:

- `scripts/install.ps1` and `scripts/install.sh`: replaced with the canonical
  SYLA installers above.
- `README.md`: removed the legacy Syle one-line install/build commands and
  replaced the top section with a SYLA identity note, source-build instructions
  for the development branch, and an explicit statement that no public SYLA
  binary is published yet.

A format-patch copy is preserved at
`docs/reviews/SYLA-IDENTITY-002-MAIN-BRANCH-FIX.patch` (450 lines). Nothing
was pushed, merged, tagged, released or changed on `origin/main`. The public
raw `main` URLs therefore still serve the legacy installer until the founder
authorizes publishing this correction and a genuine SYLA release.

### Website and public instructions

- Removed the misleading `main` one-line installer commands from
  `playground/downloads/index.html`; replaced the installer section with the
  real behavior and an explicit warning not to use the uncorrected `main`
  installer.
- Updated the browser profile notes (`playground/*/index.html`) to describe
  confined in-memory bundled modules (below) and the `E0416` host-FFI refusal.
- README now recommends source build or local-archive installation and states
  that a one-line installer will be advertised only after authorized publication.

## 3. Classified legacy reference inventory

`git grep` across tracked files was reviewed. Active surfaces are clean of
legacy executable/archive/repository identity. Remaining matches are
intentional:

| Location | Reference | Classification and justification |
| --- | --- | --- |
| `.github/workflows/ci.yml`, `docs/reviews/*`, website links, README commands | `syle-autonomous-correction` | Remote development branch name (historical name, carried by the remote; renaming needs founder coordination). Not a product/executable identity. |
| `crates/syla_cli/src/manifest.rs`, `pkg.rs`, `crates/syla_cli/tests/identity.rs`, `docs/SOURCE_EXTENSION_MIGRATION.md` | `syle.toml`, `syle.lock` | Read-only legacy compatibility paths with deprecation warnings; never written by `syla init`/`pkg`. Guarded by tests. |
| `crates/syla_diagnostics/src/lib.rs`, `crates/syla_cli/src/timing.rs`, `crates/syla_codegen/src/c99.rs`, `crates/syla_cli/tests/identity.rs`, `CHANGELOG.md`, `docs/IDENTITY_MIGRATION.md` | `SYLE_CC`, `SYLE_REQUIRE_CC`, `SYLE_TIMINGS` | Read-only legacy environment fallbacks; canonical `SYLA_*` wins; one-time deprecation warning; guarded by tests. |
| `CHANGELOG.md` pre-migration sections, `docs/IDENTITY_MIGRATION.md`, `docs/SYLE_ARCHITECTURE_AUDIT.md`, `docs/reviews/SYLE_*`, `docs/reviews/logs/*` | `Syle`, `syle_*`, `syle-a` | Historical engineering records preserved verbatim per `AGENTS.md`. |
| `editors/vscode/package.json` | `.syl` extension | Legacy source extension read-only support; `.syla` is canonical. |
| `README.md`, `scripts/install.ps1` | text warning about historical Syle release | Explicit migration/security warning, not an installed identity. |

Verified active surfaces with no legacy product identity: CLI `--version` and
`--help`, diagnostics, generated C/Rust/WAT identifiers (`syla_*`), package
version, VS Code identity/name, installers, packaging script, release workflow,
website content (except branch name), README quick start.

## 4. Permanent identity regression tests

New file `crates/syla_cli/tests/identity_distribution.rs` (6 tests, all passing
in targeted and final runs; also added to the CI identity gate):

1. `version_help_and_manifests_share_one_syla_version` — CLI version/help,
   workspace and VSIX version parity.
2. `installers_use_canonical_identity_and_release_candidate_version` — required
   canonical strings and forbidden legacy strings in both installers, packaging
   default, identity verification hooks.
3. `workflows_gate_identity_and_package_only_syla_archives` — CI identity step
   and release workflow refusal of non-SYLA binaries.
4. `public_instructions_do_not_advertise_legacy_or_unavailable_installs` —
   README and all website pages free of legacy repo/archive/exe references and
   of the uncorrected public one-line installer.
5. `package_release_builds_canonical_archive_and_rejects_legacy_tag` — real
   archive/sidecar generated from the test binary; `v1.0.0` rejected.
6. `windows_installer_rejects_legacy_and_tampered_archives` (Windows) /
   `unix_installer_rejects_legacy_and_tampered_archives` (Unix) — real installer
   invocation rejects legacy archive names and checksum mismatches and installs
   no binary. (On this Windows host the Windows test ran and passed; the Unix
   test is `cfg(unix)` and was not run here.)

CI gate added in `.github/workflows/ci.yml`:
`cargo test -p syla_cli --locked --test identity --test identity_distribution --test release_v1`.

## 5. Local Windows qualification (observed)

Archive (rebuilt after CHANGELOG update):

| Field | Value |
| --- | --- |
| Archive | `dist/release/syla-v1.0.0-rc.2-x86_64-pc-windows-msvc.zip` |
| Size | 2,470,258 bytes |
| SHA-256 | `56c04d4d74c5e2723151f152b37ba526925b7460d1f91cbf185d32df056b861c` |
| Contents | `syla.exe` (7,936,512 B), `README.md`, `LICENSE`, `CHANGELOG.md` |
| Sidecar check | `sha256sum -c` → OK |
| Binary identity | `SYLA 1.0.0-rc.2 (Edition 2026)` |

Clean install from an empty temp directory outside the repository using
`scripts/install.ps1 -ArchivePath <zip> -InstallDir <tmp>/bin -NoPathUpdate`:

- Installer printed `Verified archive binary: SYLA 1.0.0-rc.2 (Edition 2026)`
  and installed `syla.exe`; installed `syla.exe --version` printed
  `SYLA 1.0.0-rc.2 (Edition 2026)`.
- Separate temp project with a local module (`helpers.syla`, `square_int(9)`):
  VM run printed `81` (exit 0); `build --target bytecode` + run printed `81`;
  `build --target wasm` produced 16,853 bytes; `build --target c` produced C;
  `fmt` produced canonical SYLA source.
- `-Version v1.0.0` without an archive was rejected (exit 1) with
  "Version v1.0.0 is the historical Syle release and contains no SYLA
  archives".
- Legacy-named archive and tampered sidecar both rejected with no binary
  installed (permanent test above).
- `-FromSource` inside the checkout built with Cargo, verified
  `SYLA 1.0.0-rc.2 (Edition 2026)` and installed it.
- `install.sh`: `sh -n` and `bash -n` pass. It was NOT executed on Linux/macOS
  in this session; no `.tar.gz` archive was built locally on this Windows host.

## 6. Remaining blockers and exact next action

1. **Public installation blocker:** `origin/main` still contains the legacy
   Syle installers and release `v1.0.0` still holds `syle-*` assets. The public
   one-line command is NOT fixed until the founder authorizes:
   (a) pushing `main-identity-fix` (`99975c8`) or applying its patch to `main`;
   (b) pushing the development commits and publishing GitHub release
   `v1.0.0-rc.2` (prerelease) with `syla-v1.0.0-rc.2-*` assets and sidecars
   built by the release workflow; (c) testing the exact public commands from
   clean environments (including Windows PowerShell 5.1).
2. Linux and macOS archive/installer execution still needs the authorized
   release workflow or real Linux/macOS hosts; source-level CI is not
   installation evidence.
3. No push, merge, tag, release or website redeploy was performed in this
   change; all commits are local.

## 7. Final publication and public verification (2026-12-18)

- `origin/main` corrected from historical `e7c8b19` to `d4406d5`:
  - `99975c8` / `50a544f` — canonical SYLA rc.2 installers, README and Pages
    guard that refuses deployment from historical `main`.
  - `a1d20fe` — historical `release_v1` test aligned with the Pages guard.
  - `1c3383c` / `d4406d5` — public installer verification workflow added; POSIX
    `native-c` build and run split into separate steps.
- Tag `v1.0.0-rc.2` created on development commit `dc80a57` and pushed.
- Release workflow run `50318578256`: **success**. All build, clean-install
  qualification and VSIX jobs passed on Windows, Ubuntu and macOS; the macOS
  clean-install job was retried after hosted-runner capacity cancellations.
- Prerelease `v1.0.0-rc.2` published (`isPrerelease: true`, `isDraft: false`)
  with `syla-v1.0.0-rc.2-{x86_64-pc-windows-msvc.zip,x86_64-unknown-linux-gnu.tar.gz,aarch64-apple-darwin.tar.gz}`
  and `syla-language.vsix`, each with a `.sha256` sidecar. Windows archive:
  2,473,198 bytes, SHA-256
  `c244dcc56e77434ea5d694f89c826fbaec4b2bfa3c8b95f5a824f52819fe3d72`,
  independently re-downloaded and verified OK. Linux archive SHA-256
  `b32a9448c0c858bfe958568571073202e03bcd25bb82a64e810d62650c44ff4d`.
- Public installer run `50331020232` on `main` (`d4406d5`): **success** on
  Ubuntu, macOS and Windows. Each job used the exact public one-line command
  from `main`, verified `SYLA 1.0.0-rc.2 (Edition 2026)`, PATH setup, module VM
  `81`, formatter idempotence, bytecode `81`, WASM/C artifacts, `native-c` `81`
  and generic impl `42,42,text`.
- `main` CI run `50330967157` on `d4406d5`: **success** on Ubuntu, Windows and
  macOS.
- Pages workflow run `50318981560` on `syle-autonomous-correction`: **success**.
  Live https://mohandaskosanam.github.io/syla/ returns 200 with current SYLA
  branding; live playground example 09 ran `144`, and after editing
  `square_int(12)` to `square_int(22)` ran `484`, with no failed requests or
  console errors (headless Chrome, 2026-12-18).
- Historical tag `v1.0.0` and its `syle-*` assets remain unchanged.
- Section 6 blockers are resolved: public installation is no longer blocked, and
  Linux/macOS archive build and installer execution are verified on GitHub
  runners. Local development checkpoint full gate: 407 tests passed, exit 0.
