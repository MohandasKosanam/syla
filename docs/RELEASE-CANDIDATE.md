# SYLA v1.0.0-rc.2 — Release Candidate

Status: **built and locally qualified on Windows; NOT published.**

No Git tag, GitHub release, or prebuilt binary was created or uploaded for this
candidate. The existing `v1.0.0` tag and GitHub release are the earlier "Syle"
release (assets named `syle-v1.0.0-*`) and were not modified, moved or
relabelled. Publication needs explicit founder approval, an authorized push of
the identity correction to `main`, and a green CI run on the candidate commit.

## Candidate artifact (local)

Built from the `syle-autonomous-correction` working tree at the identity
checkpoint and stored in the gitignored `dist/release/` directory:

| Field | Value |
| --- | --- |
| Archive | `syla-v1.0.0-rc.2-x86_64-pc-windows-msvc.zip` |
| Size | 2,470,258 bytes |
| SHA-256 | `56c04d4d74c5e2723151f152b37ba526925b7460d1f91cbf185d32df056b861c` |
| Sidecar | `syla-v1.0.0-rc.2-x86_64-pc-windows-msvc.zip.sha256` |
| Binary identity | `SYLA 1.0.0-rc.2 (Edition 2026)` |

Archive contents (fixed timestamps, sorted): `syla.exe`, `README.md`, `LICENSE`,
`CHANGELOG.md`.

Reproduce:

```sh
cargo build --release --locked --offline --bin syla
python scripts/package-release.py --version v1.0.0-rc.2
(cd dist/release && sha256sum -c *.sha256)
```

`scripts/package-release.py` packages the host binary by default; pass
`--binary`, `--target` and `--version` for other hosts/targets. It rejects the
historical `v1.0.0` tag, verifies the host binary reports `SYLA ` and the
matching version, and writes deterministic archives with SHA-256 sidecars.
Windows targets produce `.zip`, other targets `.tar.gz` with mode 0755 on `syla`.

The earlier local `syla-v1.0.0-rc.1-x86_64-pc-windows-msvc.zip` (2,461,820 B,
SHA-256 `6ceabf799505a11201f7b26b6f4d7030d8ed4a26a38f6b3178f4a4490f5bd0fd`,
binary `SYLA 1.0.0`) is superseded and kept only as history; do not publish it
as the current candidate.

## Clean-install qualification (Windows, observed)

Run from outside the repository with an empty install prefix:

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File scripts/install.ps1 `
  -ArchivePath <zip> -InstallDir <empty-dir> -NoPathUpdate
```

Observed results:

- Installer rejected legacy archive names and tampered sidecars, verified the
  SHA-256 sidecar, ran the extracted binary with `--version` and required
  `SYLA ` identity, then installed `syla.exe`.
- Installed compiler, on a program using a local module in a separate empty
  directory: `run` printed `81` (exit 0); `build --target bytecode` + `run`
  printed `81`; `build --target wasm` produced a 16,853-byte module; `build
  --target c` emitted ISO C99; `fmt` printed canonical source.
- `-Version v1.0.0` (no archive) exited 1 with a message that v1.0.0 is the
  historical Syle release and contains no SYLA archives.
- `-FromSource` built `SYLA 1.0.0-rc.2 (Edition 2026)` and installed it.

Local archive mode in the installers exists for release qualification without
network access:

- Windows: `scripts/install.ps1 -ArchivePath <zip>` (`-NoPathUpdate` avoids
  modifying the user PATH during qualification). Default install directory is
  `%LOCALAPPDATA%\syla\bin`; PATH is updated for the user when absent.
- Linux/macOS: `SYLA_ARCHIVE=<tar.gz> sh scripts/install.sh` with
  `SYLA_NO_PROFILE_UPDATE=1` for qualification. The script was syntax-checked
  with `sh -n` and `bash -n` on Windows, but not executed on Linux/macOS in this
  session (no Linux/macOS host available). The Unix `.tar.gz` archive was not
  built here; `.github/workflows/release.yml` now packages all three targets
  through `scripts/package-release.py` when an authorized tag is pushed.

## Browser compiler (rc.2)

- Confined virtual multi-file projects: the static bundle carries bundled
  module files per example (`files`), and the worker sends them with the
  compile request. `syla_web` resolves `Use module` only against those
  in-memory files, rejecting traversal/absolute/drive/backslash paths, missing
  modules (`E0121`), cycles (`E0123`), ambiguous extensions (`E0120`),
  private items (`E0225`) and oversized sets (`E_BRIDGE_FILES`).
- Headless Chrome 158 qualification on a fresh export: all 14 published
  examples were loaded and run; 13 executed with output matching the CLI VM
  run; example 10 (`std::py` FFI) is marked CLI-only and shown with an
  explanation instead of trapping. Edited `09_modular_import` with
  `square_int(22)` printed `484` through the real browser compiler; edited
  `12_destructuring_and_modules` printed the independently expected `164`,
  `8`, `10`; a new program printed `42`; a missing local module failed with
  `E0121` and empty output; no console errors were reported.
- C `Extern` and `std::py` host calls are refused at compile time with `E0416`
  and no WASM artifact.
- Prior security checks (infinite loop timeout/worker restart, output limit,
  marked-up output rendered as text, filesystem trap) remain recorded in the
  mission state; they were not all re-run in this turn.

## Gate evidence at candidate build

See `docs/reviews/SYLA-GOD-001-MISSION-STATE.md` and
`docs/reviews/SYLA-E2E-001-FINAL-QUALIFICATION.md` for exact results. The
permanent gates run after this change:
`cargo check --workspace --locked --offline`,
`cargo clippy --workspace --all-targets --locked --offline -- -D warnings`,
`SYLA_REQUIRE_CC=1 cargo test --workspace --locked --offline --no-fail-fast`,
`cargo build --release --locked --offline --bin syla`, plus the `syla_web`
wasm32 build and a fresh static export.

## Known limits and remaining work

- Public installation is still blocked on founder authorization to (a) publish
  the prepared main-branch installer correction (`main-identity-fix`,
  commit `99975c8`) and (b) publish the `v1.0.0-rc.2` prerelease with genuine
  `syla-*` archives. Until then the public `main` one-line installer still
  serves the historical Syle installer and must not be used for SYLA.
- Linux/macOS clean installs and archives are not yet executed on real hosts.
- P1-03–P1-05 and P2 / Phase A–R remain outside this candidate; the E2E
  qualification is ongoing and classified `SYLA_E2E_001_PARTIALLY_VERIFIED`.
