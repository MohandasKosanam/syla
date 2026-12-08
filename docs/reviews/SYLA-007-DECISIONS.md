# SYLA-007 — engineering decisions

Decisions made autonomously during the self-hosting mission, with the evidence
that motivated them. Reversing any of these changes the supported scope in
`docs/SELF_HOSTING.md`.

## D1 — Bootstrap by C99 emission, not by a new backend

**Decision.** The self-hosted compiler targets ISO C99 and relies on a host C
compiler for the executable step.

**Why.** The mission permits a C bootstrap explicitly (§12). C gives a portable,
inspectable, deterministic artifact that any host toolchain can validate, so the
bootstrap chain is verifiable independently of SYLA. A native-code or bytecode
backend would have multiplied the work before any fixpoint existed.

**Consequence.** "Self-hosting" means independence from the Rust compiler for
source-language compilation, not independence from a host C toolchain (§16).

## D2 — A documented subset (SYLA/0) instead of the whole language

**Decision.** Implement a strict, documented subset and write the compiler inside
that same subset, rather than trying to self-host the complete language at once.

**Why.** Self-hosting requires the compiler source to be expressible in the
language it compiles. Any feature outside the subset would have to be implemented
in the backend before Stage 1 could exist. The subset was chosen from the actual
needs of a compiler (records, arenas of records, lists, text, recursion, loops,
early return, diagnostics).

**Consequence.** The honest classification is `SYLA_SUBSET_SELF_HOSTING_VERIFIED`,
never `SYLA_FULL_LANGUAGE_SELF_HOSTING_VERIFIED`. §9 of `docs/SELF_HOSTING.md`
lists the closure path.

## D3 — Monotonic arena runtime, no reclamation

**Decision.** `rt.c` allocates monotonically and frees only at process exit.

**Why.** A reference-counted or tracing runtime inside the bootstrap stage would
have added ownership semantics that the C target deliberately does not model, and
would have obscured whether failures came from the compiler or the collector. An
arena makes the bootstrap stage's memory model trivially auditable.

**Consequence.** Memory use grows with compilation work; a compiler-shaped
workload (2 400 lines) stays in the low tens of MB. Documented as a limitation.

## D4 — Ownership annotations are erased in the C target

**Decision.** `Clone`, `Borrow`, `Move`, `mutably borrow` are parsed and dropped;
the emitted C uses shared pointers.

**Why.** The compiler source is *also* compiled by Stage 0, which performs full
ownership checking. Re-implementing borrow checking inside the bootstrap stage
would duplicate the Stage 0 analysis and would not affect generated behaviour.

**Consequence.** The self-hosted compiler type-checks the programs it compiles but
does not check aliasing. Explicitly recorded in `docs/SELF_HOSTING.md` §8.

## D5 — `pop()` yields the element, not `Option<T>`

**Decision.** In SYLA/0, `pop()` has type `T` (empty receiver yields a default).

**Why.** The bootstrap source uses `pop()` only on non-empty lists (scope release,
RPN stacks, list tail reads). Modelling `Option<String>` would have required a
second generic option layout in C for no observable behaviour gain.

**Consequence.** A documented divergence from Stage 0 typing for one method. The
corpus never pops an empty list; the runtime returns `""`/`0`/`NULL` rather than
faulting.

## D6 — Diagnostics on stdout, failure via `Assert`

**Decision.** The compiler writes `error[Exxxx]: …` lines to stdout and exits 1
through `Assert false`.

**Why.** SYLA/0 has no stderr-print builtin, and `Assert` is the language's
defined failure mechanism. Consumers (the driver, the conformance harness) match
either stream.

**Consequence.** Machine consumers must treat stdout as "artifact or diagnostics",
distinguished by exit status. Documented and exercised by the harness.

## D7 — Empty or unreadable input is an error, not an empty program

**Decision.** Reject zero-length source text with `error[E0003]`.

**Why.** The host's `fs::read_file` cannot distinguish "empty file" from "not
valid UTF-8". Silently compiling an empty program would be a fabricated success,
which the repository's no-placeholder policy forbids.

**Consequence.** An intentionally empty program is rejected; that is acceptable
for the bootstrap subset and is the safer failure mode.

## D8 — Bounded expression nesting (900) instead of relying on the stack

**Decision.** Guard parser recursion and report `error[E2058]` past 900 levels.

**Why.** Measured: 5 000 nested parentheses crashed the process (stack overflow,
no diagnostic) before the guard; 1 000 compiled. A diagnostic is the only
acceptable behaviour for hostile input (§20).

**Consequence.** Legitimately huge single expressions are refused; real programs
nest an order of magnitude less.

## D9 — Field/method access vs statement terminator

**Decision.** `.` is a field or method access only when an identifier follows on
the same line; otherwise it terminates the statement.

**Why.** SYLA uses `.` as a statement terminator and `.name` for member access.
Without a rule, `Yield x.` was parsed as `x.` + failure, and `1.` swallowed the
next token. Same-line-with-identifier disambiguates deterministically and matches
how the corpus and the compiler source are written.

## D10 — Keyword matching is kind-aware

**Decision.** `p_is` matches only identifier/operator tokens.

**Why.** Text-only matching made the string literal `"-"` parse as a unary minus,
corrupting `if op == "+" || op == "-"`. Restricting to `id`/`op` kinds fixed it
and keeps string literals inert.

## D11 — Binary stdout on Windows

**Decision.** `syla_init_args` puts stdout/stderr in binary mode on Windows.

**Why.** Text-mode translation produced CRLF from Stage 1/2 but CRLF-free output
from the VM, so the C fixpoint comparison failed on line endings only. Binary mode
makes stage output byte-identical and matches the VM's `\n`.

## D12 — Regular expressions are not used; ownership helpers take owned `String`

**Decision.** Helper functions take owned `String` parameters and callers pass
`Clone x` where a value is reused, following the existing `selfhost/*.syla` style.

**Why.** Stage 0 rejects comparing a `&String` with a string literal, and `Clone`
on a reference does not produce an owned value. Owned parameters with explicit
`Clone` at call sites were the only construct that type-checked consistently.
