# SYLA-002 Engineering Decisions Log

> **Identity note (SYLA-IDENTITY-001):** this record predates the SYLA identity migration. Commands, crate names, environment variables and project file names quoted below are the historical `syle` spellings that were actually executed at the time. Current equivalents use `syla` — see `docs/IDENTITY_MIGRATION.md`.

## ADR-001: Preserve Zero-External-Dependency Production Invariant vs Toolchain-Local Discovery (Phase 0–1)

- **Problem:** `syle build --target native-c` and `std::py` failed or skipped live execution on Windows because Visual Studio 2022 `cl.exe` (`14.44.35207`) + Windows SDK `10.0.26100.0` and `uv` CPython `3.14.10` exist in standard install locations rather than default `PATH`, while `WindowsApps\python.exe` acts as a non-functional Store stub.
- **Evidence:** Baseline probing confirmed `cl.exe` works cleanly via `vcvars64.bat`, and `C:\Users\mohan\AppData\Roaming\uv\python\cpython-3.14-windows-x86_64-none\python.exe --version` outputs `Python 3.14.10`. Meanwhile `crates/syle_cli/tests/release_v1.rs` checks workspace integrity and external-tool docs cleanly.
- **Chosen Implementation:** Add safe, read-only Windows installation discovery inside `c99::find_c_compiler` / `compile_c99_binary` (setting `INCLUDE`, `LIB`, `PATH` ONLY on the child `cl.exe` `Command`) and inside `syle_stdlib::find_python_executable` / `native.rs` `syle_find_python` (probing candidate executables with `--version` and scanning `SYLE_PYTHON`, `PATH`, `%APPDATA%\uv\python`, and `%LOCALAPPDATA%\Programs\Python`).
- **Alternative Approaches:** Requiring manual `vcvars64.bat` shell activation or modifying system-wide Windows `PATH`/registry. Rejected because modifying global machine state violates mission constraints and hurts normal Windows user ergonomics.
- **Compatibility Consequences:** Backward compatible; `SYLE_CC`, `SYLE_PYTHON`, and explicit `PATH` entries still take highest priority.
- **Verification:** Verified with `SYLE_REQUIRE_CC=1` (`cargo clippy --workspace --all-targets --locked -- -D warnings` -> exit 0, `cargo test --workspace --locked --no-fail-fast` -> `125 passed, 0 failed, 0 ignored, 0 SKIPPED`). Live MSVC compilation also caught and fixed a real C99 tuple construction bug (`syle_new_tuple(2)` missing array pointer and tuple length assignment in `text::split_once`, `enumerate`, and `zip`).
- **Remaining Limitations:** On non-Windows OSes or machines genuinely lacking MSVC/Clang/GCC/Python, callers still receive clear errors explaining how to configure `SYLE_CC` / `SYLE_PYTHON`.

## ADR-002: Integer arithmetic is total modulo 2^64 and traps only where no i64 result exists (Phase 2)

- **Problem:** Backends disagreed on overflow, division and power. Native/WASM/C99 wrapped silently; Rust's `u32::try_from` in generated native code failed to compile under the generated program's edition; integer `**` returned a `Float` for negative exponents, so an Integer operation silently changed type.
- **Decision:** `+ - * **` wrap in two's complement on every backend (documented behavior). `/` and `%` trap on a zero divisor; `i64::MIN / -1` traps ("signed integer division overflow") and `i64::MIN % -1 == 0`. Integer power traps on a negative exponent and uses O(log n) binary exponentiation so large exponents have defined wrapped results. Float `/` by zero traps; Float `%` is `fmod`; Float `**` is IEEE `pow`.
- **Alternatives rejected:** Saturating arithmetic (hides programmer bugs and diverges from native expectations); returning `Float` from Integer `**` (violates static typing).
- **Evidence:** `crates/syle_cli/tests/semantic_edge_cases.rs::{numeric_boundary_semantics_parity, numeric_traps_fail_across_all_backends}` executed on VM, native, WASM and live MSVC C99.

## ADR-003: Numeric conversions validate their range on every backend (Phase 2)

- **Problem:** `Float -> Integer` and `Integer -> Character` conversions were inconsistent: `syle_stdlib`'s `to_int` saturating-cast (NaN -> 0, +inf -> `i64::MAX`) while VM/native/WASM/C99 rejected those values.
- **Decision:** NaN, +/-infinity and values outside `[i64::MIN, i64::MAX)` are a runtime error. Character conversion accepts only Unicode scalar values `U+0000..=U+D7FF` and `U+E000..=U+10FFFF`; surrogates and out-of-range integers are a runtime error.
- **Compatibility:** Programs that relied on saturating NaN conversion now fail explicitly. This is a correctness fix, recorded in `docs/COMPATIBILITY.md` (behavioral correction tier).
- **Evidence:** `trap_int_from_inf`, `trap_int_from_nan`, `trap_char_surrogate`, `trap_char_out_of_range`, `trap_char_negative` in `semantic_edge_cases.rs` across all four backends.

## ADR-004: Structural equality is defined for every composite value (Phase 2)

- **Decision:** Lists and tuples compare element-wise in order; sets compare by cardinality plus membership; maps and records compare by key with no ordering requirement; choices compare by choice name, variant name and payload. Maps iterate in deterministic sorted key order (stringified keys) so `keys()`, `values()` and `entries()` are reproducible.
- **Problem found:** The WASM backend never stored tuple arity, so tuples compared equal to any other tuple and displayed as `()`. Fixed in `wasm.rs` `MakeTuple` by storing arity in the value's `aux` field; `C99` `syle_val_eq` gained list/tuple/set/map/record cases and a choice-name comparison.
- **Evidence:** `deep_equality_collections_and_ordering_parity` across VM, native, WASM, C99.

## ADR-005: Match guards own their arm scope, including on failure (Phase 2)

- **Problem:** `syle_ir` emitted the guard-failure block after the arm body block, so scope-exit drops for arm bindings were emitted in the success path only and the failure path jumped directly to the next arm.
- **Decision:** Emit the guard-failure block first: switch to it, emit scope drops, then jump to the next arm. Guard evaluation remains left-to-right in source order and a failing guard falls through without leaking bindings.
- **Evidence:** `match_guard_scoping_and_punctuation_free_match_parity` (guards with tuple/string bindings) across all four backends.

## ADR-006: Non-finite float constants are emitted portably (Phase 2)

- **Problem:** Constant-folded `inf`/`NaN` produced invalid generated Rust (`inf_f64`) and MSVC-rejected C (`0.0 / 0.0`, C2124).
- **Decision:** Native emits `f64::NAN`/`f64::INFINITY`/`f64::NEG_INFINITY`; C99 emits the `<math.h>` macros `NAN`/`INFINITY`/`-INFINITY`.
- **Evidence:** `numeric_traps_fail_across_all_backends` compiles and runs the overflow-derived infinity program on native and C99.

## ADR-007: Console input is explicit, capability-gated and EOF-aware (Phase 4)

- **Problem:** `sys::read_line(prompt) -> String` could not distinguish end of input from an empty line, so loops over redirected input had to guess.
- **Decision:** Add `sys::read_line_opt(prompt) -> Option<String>`: `None` at EOF, `Some(line)` otherwise, with trailing CR/LF stripped. `sys::read_line` keeps its historical behavior (`""` at EOF) for compatibility. Both require the `Console` capability, which is default-allowed and runtime-deniable; no other statement reads input implicitly and parsing never grants capabilities.
- **WASM host contract:** the optional import `env.syle_read_line(prompt_ptr, prompt_len, out_ptr, out_cap) -> i32` returns the byte count, or a negative value at EOF.
- **Evidence:** `crates/syle_cli/tests/console_io.rs` executes an EOF-driven accumulate-and-validate loop on VM, native, C99 and WASM; denial produces `E0403`; `FileRead` still requires a static declaration.

## ADR-008: Application suite is part of the quality gate (Phase 10)

- **Decision:** Eight applications under `examples/apps` are executed by `crates/syle_cli/tests/applications.rs` on the VM and as compiled native binaries, against expectations derived by hand from each specification (e.g. invoice 11292 cents -> discount 1129, tax 813, total 10976).
- **Rationale:** Language features are only trustworthy when a realistic program uses them; the applications also surfaced ergonomics such as `String` methods that consume their receiver.
- **Evidence:** 10 tests pass, including the interactive calculator's error paths and the filesystem automation's write/read/remove round trip.

## ADR-009: Dual surface forms must share canonical IR (Phase 3/10)

- **Decision:** Three representative applications are written twice, once in Controlled English and once in concise conventional syntax. Both forms are required to produce identical `syle emit ir` output, identical VM output and identical native output.
- **Evidence:** `dual_form_pairs_are_ir_and_output_equivalent` compares the canonical IR byte-for-byte for invoice, student results and text statistics.

## ADR-010: The formatter never silently loses comments (Phase 11)

- **Problem:** `syle fmt` formatted from the AST, which has no comment trivia, and the CLI's own expression formatter emitted `<expr>` placeholders for record literals, maps, ranges, lambdas, blocks, `match`, `?`, `await` and `spawn`, producing unparsable output. It also dropped parameter ownership modifiers.
- **Decision:** Canonical formatting is delegated to the precedence-aware formatter shared with the LSP (`syle_lsp::formatter`); the style-conversion formatter implements every `ExprKind` and formats parameter ownership. Because comments cannot yet be represented, `syle fmt` refuses commented sources unless `--strip-comments` is passed, so losing comments is always a deliberate act.
- **Evidence:** `crates/syle_cli/tests/formatter_roundtrip.rs` verifies a fixed point, unchanged canonical IR and unchanged output for every `.syl` file in `examples/`, and verifies the refusal path leaves files untouched.
- **Remaining limitation:** comment-preserving formatting requires comment trivia in the AST/lexer; tracked as future work in the engineering report.
