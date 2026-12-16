# SYLA v1.0.0-rc.2 — development preview prerelease

**Human Expression. Machine Precision.**

This is the first public **SYLA** release candidate. It is a development
preview and is **not** a stable release. The historical `v1.0.0` tag remains the
old Syle 1.0.0 release and is not used by the SYLA installers.

## Installation

Windows (PowerShell 5.1 or newer):

```powershell
irm https://raw.githubusercontent.com/MohandasKosanam/syla/main/scripts/install.ps1 | iex
```

Linux and macOS:

```sh
curl -fsSL https://raw.githubusercontent.com/MohandasKosanam/syla/main/scripts/install.sh | sh
```

Both installers download a `syla-v1.0.0-rc.2-<target>` archive and its SHA-256
sidecar, verify the checksum, and require the executable to report
`SYLA 1.0.0-rc.2 (Edition 2026)` before installing. Windows installs
`syla.exe` to `%LOCALAPPDATA%\syla\bin` and adds it to the user PATH. Linux and
macOS install `syla` to `~/.local/bin` and add it to PATH in `~/.profile`.

Direct archives are attached to this release with matching `.sha256` files:

- `syla-v1.0.0-rc.2-x86_64-pc-windows-msvc.zip`
- `syla-v1.0.0-rc.2-x86_64-unknown-linux-gnu.tar.gz`
- macOS (`aarch64-apple-darwin` or `x86_64-apple-darwin`, matching the runner
  host architecture; see the attached asset name)

Each archive contains the compiler binary, `README.md`, `LICENSE` and
`CHANGELOG.md`. Normal compiler use (VM, bytecode, WASM, C emission) needs no
Rust toolchain. The optional Rust-mediated `native` backend needs `rustc`, and
the `native-c` / C99 execution backend needs a host C compiler.

## What is included

- SYLA compiler `1.0.0-rc.2` (Edition 2026) with the deterministic VM,
  validated `.sylabc` bytecode, WebAssembly/WAT backend, portable ISO C99
  emitter and C99 execution backend, Rust-mediated native backend, direct
  x86-64 subset backend, formatter, LSP server, package lock/audit, tests and
  benchmark commands.
- Controlled English, conventional and mathematical syntax, combinable in
  hybrid programs over one AST, type checker, ownership/borrow checker and IR.
- Generic functions, records, choices and `impl<T>` declarations with bounds,
  enforced in Stage 0 and the SYLA/0 self-hosted compiler.
- Confined virtual multi-file projects in the browser compiler. Edited bundled
  module examples compile and run in the Web Worker. Host-only C/Python FFI now
  fails at compile time with `E0416`; example 10 is labelled CLI-only.
- Browser profile limits are explicit: single-threaded WebAssembly execution
  (`spawn` bodies run inline, channels are in-memory queues, no OS threads),
  no host filesystem, no process execution and no host FFI.

## Supported platforms

- Windows x86-64 (`x86_64-pc-windows-msvc`).
- Linux x86-64 (`x86_64-unknown-linux-gnu`).
- macOS on the release runner architecture (`aarch64-apple-darwin` or
  `x86_64-apple-darwin`; only the attached archive target is published).

The release workflow runs archive verification, clean installation and
representative program execution on Windows, Ubuntu and macOS before
publication. The POSIX installer was also checked for syntax on Windows, and
public install commands are verified by the repository's public-install
workflow.

## Known limitations

- This is a release candidate; the comprehensive SYLA-E2E-001 qualification is
  partially verified and continues after this prerelease.
- Direct x64 emits a verified core subset only (integers, booleans, character
  and string literals, direct calls, branches, `Yield`); other constructs fail
  explicitly.
- C99 / native generated code does not fully reclaim all heap values on
  unbounded allocation histories; the documented C99 reclamation analysis
  covers loop/return cases, and the 200,000-iteration regression passes under
  the 2 MB live-byte ceiling.
- The native backend reserves a 256 MB `rustc` stack for very large generated
  programs.
- The browser compiler supports single-file programs and bundled example
  modules only; arbitrary local module files and host operations are refused
  explicitly (`E0121`, `E0416`).
- Performance/stress measurements for rc.2 and several browser interaction
  checks remain open E2E items.

## Security and capability boundaries

- Capabilities must be declared in source and permitted by `syla.toml` policy;
  denied operations fail before side effects.
- Browser WASM has no filesystem, process, thread or host FFI access; C
  `Extern` and `std::py` are rejected at compile time with `E0416`.
- Installers never accept legacy `syle-*` archives, reject checksum mismatches
  and reject a binary that does not report `SYLA`.

## Verification

- Compiler workspace gates, conformance suite, identity consistency tests and
  cross-platform CI run on Windows, Ubuntu and macOS, with SYLA/0 self-host
  bootstrap and corpus conformance on Ubuntu and macOS.
- This prerelease is a preview; report defects through the repository issue
  tracker. Do not treat it as a stable release.
