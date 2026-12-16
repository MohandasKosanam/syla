# SYLA v1.0.0-rc.1 — Release Candidate

Status: **built and locally qualified on Windows; NOT published.**

No Git tag, GitHub release, or prebuilt binary was created or uploaded for this
candidate. The existing `v1.0.0` tag is the earlier "Syle" release and was not
modified. Publication needs explicit founder approval and a green CI run on the
candidate commit (including macOS).

## Candidate artifact (local)

Built from the checkpoint working tree on `syle-autonomous-correction` (the
checkpoint commit hash is recorded in the mission state) and stored in the
gitignored `dist/release/` directory:

| Field | Value |
| --- | --- |
| Archive | `syla-v1.0.0-rc.1-x86_64-pc-windows-msvc.zip` |
| Size | 2,461,820 bytes |
| SHA-256 | `6ceabf799505a11201f7b26b6f4d7030d8ed4a26a38f6b3178f4a4490f5bd0fd` |
| Sidecar | `syla-v1.0.0-rc.1-x86_64-pc-windows-msvc.zip.sha256` |
| Binary identity | `SYLA 1.0.0 (Edition 2026)` |

Archive contents (fixed timestamps, sorted): `syla.exe`, `README.md`, `LICENSE`,
`CHANGELOG.md`.

Reproduce:

```sh
cargo build --release --locked --offline --bin syla
python scripts/package-release.py --version v1.0.0-rc.1
(cd dist/release && sha256sum -c *.sha256)
```

`scripts/package-release.py` packages the host binary by default; pass
`--binary`, `--target` and `--version` for other hosts/targets. Windows targets
produce `.zip`, other targets produce `.tar.gz` with mode 0755 on `syla`.

## Clean-install qualification (Windows, observed)

Run from outside the repository with an empty install prefix:

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File scripts/install.ps1 `
  -ArchivePath <zip> -InstallDir <empty-dir> -Version v1.0.0-rc.1
```

Observed results:

- Installer verified the SHA-256 sidecar, extracted the archive and installed
  `syla.exe`; `syla.exe --version` printed `SYLA 1.0.0 (Edition 2026)`.
- Installed compiler, on a generic-impl program in a separate empty directory:
  `run` printed `42` (exit 0); `check` printed OK; `build --target bytecode`
  plus `run` printed `42`; `build --target wasm` produced a 17,078-byte module.
- Tampered sidecar (all-zero digest): installer exited 1 with a SHA-256 mismatch
  and did not install a binary.

Local archive mode in the installers exists for release qualification without
network access:

- Windows: `scripts/install.ps1 -ArchivePath <zip>` (the parameter is
  `-ArchivePath`; `-Archive` would collide with the script's internal
  `$archive` variable because PowerShell variables are case-insensitive).
- Linux/macOS: `SYLA_ARCHIVE=<tar.gz> sh scripts/install.sh`; the sidecar
  `<tar.gz>.sha256` must exist next to it. The script was syntax-checked with
  `sh -n` and `bash -n` on Windows, but not executed on Linux/macOS in this
  session (no Linux/macOS host available). The Unix `.tar.gz` archive was not
  built here; `.github/workflows/release.yml` builds per-OS archives on a
  release tag, which was not pushed.

## Gate evidence at candidate build

- `cargo check --workspace --locked --offline`: exit 0.
- `cargo clippy --workspace --all-targets --locked --offline -- -D warnings`:
  exit 0.
- `SYLA_REQUIRE_CC=1 cargo test --workspace --locked --offline --no-fail-fast`:
  exit 0; 395 tests passed, 0 failed (the suite ran every host backend,
  including C99 with `SYLA_REQUIRE_CC=1`, and the self-host bootstrap tests).
- Accessibility and keyboard audit of the re-exported static site in headless
  Chrome (1440 px and 390 px): one `main` and one `h1` per page, skip link
  moves focus to `MAIN#main`, no duplicate ids, no broken ARIA references, no
  heading-level jumps, no unlabelled controls, no console errors or failed
  requests; mobile navigation, drawer, expression tabs and playground tabs
  operate by keyboard; reduced motion respected. Remaining targets under 24 px
  are inline links in prose (WCAG 2.5.8 inline exception); the playground
  resizer is visually 6 px but its effective hit area extends ±9 px.

## Known limits and remaining work

- CI for the accessibility/generic-impl/release-packaging commit must pass on
  Ubuntu, Windows and macOS. Previous queued runs (`49588479301`,
  `49588586582`) passed Ubuntu, Windows and (for `49588586582`) the macOS
  self-host job; their `macos-latest` jobs were cancelled by GitHub macOS
  runner capacity, not by test failures.
- P1-03–P1-05 and P2 / Phase A–R are not part of this candidate.
- Public release publication, signing/notarization, and any tag remain
  unauthorized and unperformed.
