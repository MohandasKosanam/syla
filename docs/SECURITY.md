# SYLA Security Architecture & Trust Boundaries

This document describes SYLA's capability security model, filesystem boundaries, host execution interfaces, playground limits, and explicit non-guarantees.

---

## 1. Capability Model

External and host-interacting operations in SYLA require both:
1. Static source declaration: `Require capability <Name>.` (otherwise rejected with `E0401`).
2. Runtime sandbox permission via `syla.toml` (`[capabilities].allow` / `[capabilities].deny`), CLI `--deny-capability <Name>`, or transitive dependency audit (`syla pkg audit`, `E0403`).

| Capability | Governing Surface | Default Policy (`syla run`) | Security Classification |
| --- | --- | --- | --- |
| `Console` | `Yield`/`Print`/`Say`, `sys::read_line(prompt)`, `sys::read_line_opt(prompt)` | Allowed by default (deniable via `--deny-capability Console` or `syla.toml`) | Terminal I/O, including line input |
| `FileRead` | `fs::read_file`, `fs::exists` | Opt-in via `Require capability FileRead.` | Host filesystem read |
| `FileWrite` | `fs::write_file`, `fs::remove_file` | Opt-in via `Require capability FileWrite.` | Host filesystem write/delete |
| `Network` | `net::http_get` | Opt-in via `Require capability Network.` | Plain HTTP/TCP network client |
| `SystemEnv` | `sys::env`, `sys::args` | Opt-in via `Require capability SystemEnv.` | Environment variables & argv |
| `Process` | `sys::exec` | Opt-in via `Require capability Process.` | Child OS command execution (NOT sandboxed) |
| `PythonHost` | `py::eval_json`, `py::call` | Opt-in via `Require capability PythonHost.` | Arbitrary host Python `eval`/`exec`/`import` (NOT sandboxed) |
| `Time` | `time::now_millis`, `time::sleep_ms` | Opt-in via `Require capability Time.` | Wall-clock time & sleep |
| `Concurrency` | `spawn`, `Run concurrently`, `Channel::new` | Opt-in via `Require capability Concurrency.` | Multi-threaded task spawning |

Capabilities propagate to child tasks, closures, event handlers and generic calls
through the same `RuntimePolicy`: a task can never obtain a capability its parent
runtime policy did not authorize, and static declarations never grant runtime
permission. See [`EXECUTION_MODEL.md`](EXECUTION_MODEL.md) §5.
| `Ffi` | `Extern "C"`, `Use foreign C function` | Opt-in via `Require capability Ffi.` | Raw OS shared-library FFI (`unsafe`) |

---

## 2. Explicit Non-Sandboxed Boundaries

**Capability declarations are explicit authorization gates, NOT OS-level containment sandboxes:**

- **`PythonHost` (`py::eval_json`, `py::call`)**: Executes arbitrary Python source/modules inside a child host Python interpreter over stdio JSON. Because `PythonHost` permits full Python execution, it voids SYLA's type and memory safety guarantees inside the Python child process and is intentionally separated from `Process`.
- **`Ffi` (`Extern "C"`)**: Loads host dynamic libraries (`LoadLibraryA`/`GetProcAddress` on Windows; `dlopen`/`dlsym` on Unix) and performs unchecked C-ABI calls. Any memory corruption, wrong signature, or invalid pointer returned across FFI crashes or compromises the host process.
- **`Process` (`sys::exec`)**: Spawns external OS commands directly with full current-user OS permissions.
- **`FileRead` / `FileWrite`**: Checks capability authorization before accessing the host filesystem at whatever path the program supplies, constrained only by the OS user permissions.

---

## 3. Module Path Confinement (`E0122`)

Compiler and LSP local module resolution (`Use module ...`) must never escape permitted roots:
- Both `syla_cli` and `syla_lsp` reject parent-directory traversal (`..`) and rooted/drive path components syntactically before probing the filesystem.
- Resolved existing module files are canonicalized and checked against canonicalized permitted roots (project directory, `[paths].module_paths`, and declared dependency roots). Symlink escapes outside those roots fail closed with `E0122`.

---

## 4. Browser WASM Playground Hardening (`syla playground`)

`syla playground` is designed for local development use and enforces the following limits by default:
- **Loopback-only binding**: Binds `127.0.0.1` by default and refuses non-loopback `--host` addresses unless `--allow-remote` is explicitly passed.
- **Request size bounds**: Rejects headers > 64 KiB (`431`) and JSON bodies > 256 KiB (`413`).
- **Concurrency & timeout limits**: Caps active concurrent HTTP handlers at 16 (`503` when saturated), applies 5-second socket read/write timeouts, and bounds `/api/compile` execution wait to 5 seconds (`504`).
- **CORS restriction**: Does not emit `Access-Control-Allow-Origin: *`. CORS headers are echoed only for loopback origins (`localhost`, `127.0.0.1`, `[::1]`).
- **Confinement**: `/api/compile` runs compilation with `examples/` as its base directory under strict `E0122` canonical confinement.

---

## 5. Package Lockfiles (`syla.lock`)

`syla pkg lock` records deterministic SHA-256 digests of local path dependency files to verify filesystem integrity and detect tampering or drift. `syla.lock` provides local integrity verification and transitive capability bounds checking (`syla pkg audit`); it does **not** provide cryptographic publisher signatures or remote registry trust verification.

---

## 6. Known Security Limitations

- Generated C99 binaries (`--target c` / `--target native-c`) do not enforce Rust/VM bounds or lifetime checks at runtime and inherit C undefined-behavior risks for malformed generated code or FFI bugs.
- Generated `.wasm` binaries execute safely inside client WASM sandboxes (no host filesystem/network/process imports); `env.syla_read_line` is emitted only when `sys::read_line` or `sys::read_line_opt` is called.
- Console input is explicit and capability-gated: declarations never read input, parsing never grants a capability, and `sys::read_line`/`sys::read_line_opt` fail closed with `E0403` when `Console` is denied. Hosts embedding generated WASM must treat `env.syla_read_line` as untrusted input and enforce their own size limits; the runtime caps one line at 4096 bytes.
