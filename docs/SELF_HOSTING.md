# SYLA self-hosting — bootstrap architecture and support matrix

**Status:** `SYLA_SUBSET_SELF_HOSTING_VERIFIED`, `SYLA_BOOTSTRAP_REPEATABILITY_VERIFIED`
(scope: the documented SYLA/0 subset; **not** full-language self-hosting).

This document describes the genuine self-compilation chain that exists in this
repository, the language subset it covers, how to reproduce it, and every
remaining limitation. Nothing here is a demonstration or a simulation: the
compiler in `selfhost/syla0/compiler.syla` is written in SYLA, compiles SYLA
source to C99 itself, and compiles **its own source** to produce the next stage.

## 1. Stage model

```
              selfhost/syla0/compiler.syla  (3 793 lines of SYLA)
                          |
   Stage 0 (Rust)  -------+-- syla build --target native -->  stage1.exe
   (crates/*)             |        (Rust-mediated native backend)
                          |
   Stage 1  ---------------+-- stage1 compiler.syla > stage2.c
                          |        (SYLA-written lexer/parser/sema/codegen)
                          +-- cc stage2.c rt.c -o stage2.exe
                          |
   Stage 2  ---------------+-- stage2 compiler.syla > stage3.c
                          +-- cc stage3.c rt.c -o stage3.exe
                          |
   Stage 3  ---------------+-- stage3 compiler.syla > stage3'.c
                                   (must equal stage3.c byte for byte)
```

Stage 1 performs the source-language compilation itself: it lexes, parses,
type-checks, lowers and emits C99 for `compiler.syla`. It never invokes `syla`
or any previously generated artifact. The only external tools used at Stage 2
and beyond are a host C compiler and the C library, which the architecture
declares as its documented toolchain dependency.

## 2. Reproducing it

```bash
bash scripts/bootstrap.sh all           # stage0 -> stage1 -> stage2 -> stage3 + fixpoint check
bash scripts/bootstrap.sh conformance stage2
bash scripts/bootstrap.sh bench
bash scripts/bootstrap.sh hashes
bash scripts/bootstrap.sh clean
```

Environment:

- `SYLA_CC` — host C compiler (`clang`, `gcc`, `cc`, or a `cl.exe` path). When it
  is unset the script tries `cc`, `clang`, `gcc`, then Visual Studio MSVC through
  `vswhere` + `vcvars64.bat`.
- `SYLA_HOST_SYLA` — the Stage 0 `syla` executable (defaults to
  `target/release/syla`).

Artifacts are written to `build/bootstrap/` (git-ignored, project-owned).

## 3. The SYLA/0 subset

SYLA/0 is a documented, statically checked subset of SYLA chosen so that a
compiler for it can itself be written in it. It is a real compiler language, not
an arithmetic interpreter: the compiler that implements it is 3 793 lines with
131 functions, eleven record types, list-of-record arenas, and diagnostics.

| Capability | Support |
| --- | --- |
| Types | `Integer`, `Float`, `Boolean`, `Character`, `String`, `Bytes`, `List<T>` (`T` = `String`, `Integer`, or a record), records, choice types, native `Option<T>` and `Result<T,E>` |
| Declarations | `fn name(p: T) -> T { … }`, `Define record R with … End.` |
| Statements | `let`/`Let mutable`, assignment (incl. field and index targets), `if`/`else if`/`else`, `while`, `for each … do: … End.`, `break`, `continue`, `return`, `Yield`, `Assert` |
| Expressions | `+ - * / %`, `== != < <= > >=`, `&& \|\| !`, unary `-`, calls, method calls, field access, indexing, record literals, list literals |
| Builtins | `len`, `to_string`, `text::{substring,chars,index_of,split,join,trim,lower,upper,replace,contains,starts_with,ends_with,repeat}`, `fs::{read_file,write_file,exists,read_bytes,write_bytes}`, `bytes::{from_text,to_text,hex,from_hex,to_list,from_list}`, `sys::args`, `parse_int` |
| Ownership | `borrow`, `mutably borrow`, `Clone`, `Move` accepted as annotations; erased in the C target (see §7) |
| Integer semantics | 64-bit two's complement, truncating `/` and `%`, zero divisor traps (`syla_div`/`syla_mod`) |
| Diagnostics | `E1xxx` syntax, `E2xxx` semantic, `E2058` nesting limit |

Deliberately **not** in SYLA/0: general generics and traits, closures and
higher-order functions, `Map`/`Set`, Unicode-correct text indexing (text
operations are byte-indexed and agree with Stage 0 for ASCII input), structured
concurrency and channels, capabilities enforcement, FFI and foreign handles, and
reactive signals. Multi-file programs are supported by token-level module
expansion (`Use module …`), not by separate compilation units.

SYLA-007B increments: choice declarations, variant constructors, and `match`
statements; native `Option<T>` and `Result<T,E>` abstractions represented as
choices; token-level multi-module compilation with cycle detection and path
confinement (see `sh_expand_tokens`); `Float` (f64), `Character` and `Bytes`
values, with a length-aware byte runtime and f64 text formatting that matches
the Stage 0 display rules.

These omissions are why SYLA/0 self-hosting is **subset** self-hosting. Closing
them (§9) is the path to full-language self-hosting.

## 4. Generated code and runtime

The C target is direct and unoptimised by design (the host C compiler optimises):

- functions → `static <ret> syla_fn_<name>(…)`
- records → `struct` plus a `syla_mk_<R>` constructor
- `String` → `SylaStr*`, `Bytes` → `SylaBytes*`, `Float` → `double`,
  `Character` → `int`, `List<String>` → `SylaStrList*`, `List<Integer>`,
  `List<Character>` and `List<Boolean>` → `SylaIntList*`, `List<Record>` →
  `SylaPtrList*`
- `Result`/`Option` appear only as `unwrap_or` receivers (`SylaResStr`,
  `SylaResInt`, `SylaOptInt`)
- `Yield` → `syla_print_{str,int,bool,f64,char,bytes}`
- `Assert false` → `syla_die()` (message on stderr, exit 1)

`selfhost/syla0/rt.h` and `rt.c` are the complete host boundary: allocation,
strings, three list kinds, text operations, file/args access, output and traps.

## 5. Verification (evidence, not claims)

- `scripts/bootstrap.sh all` builds Stage 1, Stage 2 and Stage 3 and compares the
  generated C. Recorded fixpoint hash (SYLA-007B bytes/float run):
  `e16d4b59a7fb4737abf830b98a98b1871b4bab54f208638146fdb8ea22613b4f` for a
  211 547-byte artifact. Fixpoint is asserted at the **C artifact** level; the
  Stage 2 and Stage 3 PE executables are the same size but not byte-identical,
  because MSVC embeds a link timestamp (no `/Brepro`). Binary reproducibility is
  therefore not claimed.
- `scripts/bootstrap.sh conformance stageN` compiles every corpus program and
  compares program output against independent expectations. The last full run
  passed **24/24 on Stage 1, Stage 2 and Stage 3**. The corpus holds 24
  programs: 16 valid (each with a reference-derived `.expected`, including
  `bool_logic`, `bounds`, `control`, `float`, `char`, `bytes`, `choice`,
  `option_result` and the module pair) and 8 expected rejections
  (`bad_arity`, `bad_empty_list`, `bad_field`, `bad_name`, `bad_reserved`,
  `bad_syntax`, `bad_type`, `bad_variant`).
- The `float`, `char` and `bytes` expectations are the output of the Stage 0
  implementation (the Rust VM) for the same source, so agreement is a
  cross-backend comparison, not a recording of the SYLA/0 C output.
- `cargo test -p syla_cli --test bootstrap_selfhost` guards the same behaviour
  (corpus lowering, diagnostics, self-compilation, determinism) without needing a
  host C compiler. `SYLA_BOOTSTRAP=1` adds the full Stage 0 → Stage 1 chain.

## 6. Measured performance

| Stage | Self-compile |
| --- | --- |
| Stage 0 (VM interpretive run) | 19.4 s |
| Stage 1 (Rust-mediated native) | 13.7 s |
| Stage 2 (C-compiled, MSVC /O2) | 1.20 s (0.83-0.85 s warm) |
| Stage 3 | 1.20 s |

A 3 000-statement program compiles in 0.31 s. The C stages are ~16× faster than
the Rust-mediated native stage because the generated C is straightforward
pointer code with no interpreter dispatch.

## 7. Security and resource behaviour

| Input | Observed behaviour |
| --- | --- |
| Malformed syntax | rejected with `E1xxx` and exit 1 |
| Type/name/arity errors | rejected with `E2xxx` and exit 1 |
| Unreadable or non-UTF-8 file | `error[E0003]`, exit 1 (never a silent empty program) |
| Missing path | `error[E0001]`/`E0002`, exit 1 |
| Deeply nested expression | `error[E2058]` at 900 levels; no stack overflow (before the guard, 5 000 levels crashed the compiler) |
| 3 000-statement program | compiles in 0.31 s |
| Division by zero in a compiled program | `runtime error: integer division by zero`, exit 1 |
| Cyclic imports | rejected: `error[E0123]: circular module dependency` |
| Corrupted artifact | out of scope: the bootstrap chain embeds no cached artifacts |

Capability policy is unchanged: the compiler declares `FileRead` and `SystemEnv`
and is subject to the Stage 0 capability checks when it runs in the VM or as a
Stage 1 binary. The C stages inherit the same input contract through `rt.c`.

## 8. Ownership model of the C target

All heap values are shared pointers and nothing is freed; the runtime is a
monotonic arena reclaimed at process exit (documented in `rt.h`). Ownership and
borrow annotations in the source are therefore *static documentation* for the C
target — they are checked by the Stage 0 compiler when the compiler source is
built, and accepted-then-erased by SYLA/0's own parser. Programs compiled *by*
the self-hosted compiler have their types checked by it, but not their aliasing.

## 9. Remaining work toward full-language self-hosting

1. General generics and traits.
2. Closures and higher-order functions.
3. Unicode-correct text indexing.
4. `Map`/`Set` and richer collections.
5. Structured concurrency, capabilities and FFI in the self-hosted compiler.
6. A reference-counted or ownership-aware C runtime to replace the arena.
8. A SYLA/0 backend that does not need a host C compiler (direct native or
   bytecode) for stronger independence.
