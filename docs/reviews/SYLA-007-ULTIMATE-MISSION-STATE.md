# SYLA-007-ULTIMATE — mission state

**Mission:** continue the autonomous SYLA self-hosting and compiler-independence
program from the verified checkpoint `643a06c`.
**Branch:** local work only. No remote push, merge or publication without
authorization.

## Classification

- `IMPLEMENTED_AND_VERIFIED` — reference-language conformance fixes
  (choice constructor qualification, reserved words as names, `List.pop`
  returning `Option<T>`, generic `Option<T>.unwrap_or`).
- `IMPLEMENTED_AND_VERIFIED` — lexer linearisation and VM string-builtin
  performance fix.
- `DEFERRED` — general generics, traits, closures, `Map`/`Set`, traits,
  capabilities enforcement, FFI, typed IR, optimizer and backend work in the
  SYLA/0 subset (see "Remaining work").

## Increment 1 — reference-compiler discrepancies

Resolved, each with corpus evidence that runs the same program on the Stage 0
reference (Rust VM) and on the SYLA/0 compiler's generated C:

| Discrepancy | Contract restored | Diagnostic |
| --- | --- | --- |
| Bare choice constructors (`Red`) | Constructors are qualified values (`Color::Red`); bare names are unknown variables. Patterns keep bare names. | `E2001` |
| Reserved words as names (`end:` in a record) | Lexer keywords cannot name records, choices, variants, functions, parameters, fields or variables. | `E1009` |
| `List.pop` returning the element | `pop` returns `Option<T>`: `Some(value)` or `None` on an empty list. `unwrap_or` works for `Option<T>` of every supported element type. | — |

New corpus cases: `bad_reserved`, `bad_variant` (expected rejections);
`lists`, `records`, `choice`, `bigprogram` now use the canonical forms and are
accepted by both compilers. All `.expected` files are regenerated from the
Stage 0 reference output for the same source.

## Increment 2 — 775-second bootstrap test duration

Cause found by measurement (not guessed):

- `text::substring` in the VM cloned the whole receiver (`deref_inner`) and
  collected it into a `Vec<char>` on every call.
- The SYLA/0 lexer called `text::substring(src, i, i + 1)` for every source
  character, so lexing was O(n²) with an O(n) copy per character.
- Measured: 4 004-line program 20.1 s (lex-only path); `compiler.syla`
  self-compilation 38.4 s in release, ~775 s for the debug-VM test target.

Fixes:

- `text::substring`, `text::contains`, `text::starts_with`, `text::ends_with`
  now borrow the receiver with `str_ref` instead of cloning it.
- The lexer decodes the source once with `text::chars` and scans a
  `List<Character>` through `ch_at`, so no per-character copies remain. A new
  runtime builtin `syla_text_chars` provides the same decode to the C target;
  `List<Character>` and `List<Boolean>` map to `SylaIntList`.

Measured after the fix (release binary, same machine):

| Workload | Before | After |
| --- | --- | --- |
| `compiler.syla` self-compilation | 38.4 s | 3.0 s |
| 4 004-line generated program, lex-dominated | 20.1 s | 4.3 s |
| Scaling 200 → 800 functions | superlinear (3× per doubling) | near-linear |

The debug-VM `bootstrap_selfhost` target is re-measured after each change; see
the checkpoint messages for the recorded number.

## Corpus

`selfhost/syla0/corpus` now holds 24 cases: 16 valid programs (each with a
reference-derived `.expected`, including `bool_logic`, `bounds`, `control`,
`float`, `char`, `bytes`, `choice`, `option_result` and the module pair) and
8 programs that must be rejected with a specific diagnostic
(`bad_arity`, `bad_empty_list`, `bad_field`, `bad_name`, `bad_reserved`,
`bad_syntax`, `bad_type`, `bad_variant`).

## Increment 3 — Set and Map collections in SYLA/0

- Added `Set<T>` (`Set<String>`, `Set<Integer>`/Character/Boolean) and
  `Map<String,Integer>` to the self-hosted compiler and runtime.
- Runtime: `SylaSetStr`, `SylaSetInt`, `SylaMapStrInt` with
  new/len/is_empty/insert/remove/contains/to_list and map get/keys/values.
- Compiler: parse_type, type_ok, c_type, chk_method, emit_method,
  chk_call/emit_call for `Set::new`/`collections::set_new` and
  `Map::new`/`collections::map_new`.
- Corpus: `set.syla`, `setint.syla`, `map.syla` (all compile and run).
- bootstrap_selfhost: 5/5 pass; SYLA_REQUIRE_CC workspace tests pass.
- Remaining unimplemented: Map entries, tuples, other Map key/value types.

## Increment 4 — Tuples in SYLA/0

- Added tuple types `Tuple<A,B,...>`, construction `(a, b, ...)`, and field
  access `.0`, `.1`, ... (numeric) in the self-hosted compiler.
- Runtime: tuples reuse `SylaPtrList*` with box/unbox helpers
  (`syla_box_int`, `syla_box_f64`, `syla_unbox_int`, `syla_unbox_f64`).
- Parser: `p_is_field_dot` now accepts integer field names.
- Corpus: `tuple.syla` (compiles and runs).
- bootstrap_selfhost: 5/5 pass.
- Not yet implemented: let/for/match destructuring, Map.entries.

## Remaining work (order and dependencies)

1. Tuples (unblocks `Map.entries`, `List.enumerate`, `List.zip`).
2. Tuples (unblocks `Map.entries`, `List.enumerate`, `List.zip`).
3. General user-defined generics (needs monomorphisation in the C target).
4. Traits and method resolution.
5. Closures and higher-order functions (needs function values in C).
6. Complete module namespaces (aliases, nested modules, visibility).
7. Ownership and moves checked by the subset compiler itself (currently
   checked by Stage 0 when the compiler source is built, erased in C).
8. Capabilities, FFI, concurrency, typed IR, optimisation and extra backends
   in the self-hosted compiler.
9. Runtime memory management: replace the arena with ownership-aware release.

Dependencies: 2 before 1's `entries`; 1 and 2 before a general collections
stdlib; 3 before traits and closure instantiations; 6 before multi-package
self-hosting.
