# Archived verification logs

These files are verbatim output captured when each SYLA mission gate was actually
run. They are historical evidence, not instructions and not a description of the
current toolchain.

## Why they still say `syle`

The logs were produced before the SYLA identity migration (SYLA-IDENTITY-001), when
the command was `syle` and the crates were `syle_*`. They were **not** rewritten
during the rename, on purpose:

- a log that says `syla` while the run used `syle` would misrepresent what was
  executed;
- the numbers, timings and failure text are only meaningful together with the exact
  command that produced them.

`SYLA-IDENTITY-001` therefore restored these files to their pre-migration bytes and
annotates them here instead of editing them. The current equivalents are:

| In these logs | Today |
| --- | --- |
| `syle run` / `syle check` / `syle build` / `syle test` / `syle bench` | `syla …` |
| `./target/debug/syle.exe`, `./target/release/syle.exe` | `syla.exe` |
| `cargo test -p syle_cli` | `cargo test -p syla_cli` |
| `SYLE_REQUIRE_CC=1` | `SYLA_REQUIRE_CC=1` |
| `syle.toml` / `syle.lock` | `syla.toml` / `syla.lock` |
| `SyleVal`, `syle_*` runtime helpers | `SylaVal`, `syla_*` |

Do not edit an archived log to match the current identity. If a new gate run is
wanted, capture a new log with the current `syla` command and record it as a new
file with its date.
