# SYLA-E2E-001 — Browser Compiler and Playground Report

Status: founder defect FIXED and observed in headless Chrome; remaining
playground interaction coverage PARTIALLY_VERIFIED.

## Root cause of founder defect (D-BROWSER-001)

The static bundle stored precompiled WASM per example. Unchanged source
matched the bundled example and ran that precompiled WASM (`09_modular_import`
printed `144`). Any edit missed that exact-match path and invoked the
single-file browser compiler in the Web Worker. That compiler had no module
resolver, so `Use module math_helpers` became `E0201` + `E_BRIDGE_MODULE`; the
result was not a stale-output bug but a missing multi-file compilation path.

## Implemented correction

- `syla_web` accepts a JSON list of virtual files in the compile request and
  resolves `Use module` only against validated in-memory sources:
  - canonical module names and `.syla` extension rules; aliases and nested
    modules supported;
  - unreachable module `E0121`, path traversal / absolute / drive / backslash
    / oversized set `E_BRIDGE_FILES` (`E0122` text), cycles `E0123`, ambiguous
    extension `E0120`, private items `E0225`;
  - no host filesystem access.
- `syla_cli`/playground export collects bundled local module files per example
  into the static bundle JSON (`files`), and `app.js` sends those files with
  every compile request while tracking the selected example.
- Host-only operations (C `Extern`, `std::py`) now fail at compile time with
  `E0416` and produce no WASM artifact. Example 10 is marked
  `browser_unsupported` + `CLI only: ...`; `app.js` explains it instead of
  executing an `unreachable` trap.

## Observed execution evidence (headless Chrome 158, fresh export served at 127.0.0.1)

| Case | Expected | Observed |
| --- | --- | --- |
| `09_modular_import` unchanged (`square_int(12)`) | `144` | `144` |
| `09_modular_import` edited to `square_int(22)` | `484` | `484`; Check passed with 0 diagnostics; no alert |
| `12_destructuring_and_modules` edited `scaled_vec(4,4)` | `2`, `164`, `8`, `10` | matched |
| New self-contained program (`40 + 2`) | `42` | `42` |
| Missing bundled module (`secret_local`) | compile error `E0121`, empty output | matched; no stale output |
| All 14 exported examples unchanged | outputs match CLI VM; example 10 explained | 12 numbered + `geometry_helpers`/`math_helpers` matched; example 10 CLI-only, empty output, no trap |
| Page console | no errors | `ERRORS=[]` |

Additional automated checks:

- `syla_web` lib tests (10 total) include edited module 12 and 22 compile,
  alias/nested modules, missing/cycle/private diagnostics, path confinement and
  `E0416` FFI refusal.
- `crates/syla_web/tests/wasm_bridge.rs` executes the real `syla_web.wasm` in
  Node: original prints `OUT:42`, edited module program prints `MOD:484`.

## Concurrency note

Example `05_concurrency_channels` executes in the browser on the fixed
single-threaded WASM profile (`spawn` body runs inline, channels are in-memory
queues) and prints `5050`, matching the VM. The playground profile note now
states this explicitly; true threads remain CLI-only. This was previously
ambiguous in the page text (recorded as D-BROWSER-003).

## Not yet re-verified in this segment

Source import/export, clipboard, autosave, reset, keyboard shortcuts,
compilation/execution cancellation mid-run, rapid edits/run storms, worker
restart recovery, theme switching, mobile layout, additional browser engines
(Firefox/Safari), and a full link/accessibility crawl after the rc.2 page
updates. Prior security evidence (timeout, output limits, escaped markup,
filesystem traps) is recorded in earlier mission records and must be re-run on
the published candidate.
