# Contributing to Syle

Thank you for contributing to Syle!

## Non-Negotiable Architecture Invariants

1. **Zero external Rust dependencies**: Every workspace crate uses strictly `std` (see [Cargo.toml](Cargo.toml)). Do not add crates from crates.io.
2. **Zero compiler warnings**: `cargo test --workspace` and `cargo build --release --bin syle` must build with zero warnings.
3. **Deterministic & AI-independent compiler**: Never invoke AI models or network requests inside lexing, parsing, semantic checking, borrow verification, IR lowering, optimization, or codegen. `crates/syle_ai_bridge` remains strictly outside the compiler pipeline.
4. **Equivalence across syntax styles**: Controlled English, mathematical notation, conventional syntax, and hybrid forms must lower to identical Syle Common IR.

## Local Development & Test Suite

```bash
# Run all unit, conformance, adversarial, parity, FFI/package, selfhost, fuzz, and release tests
cargo test --workspace

# Build optimized CLI release binary
cargo build --release --bin syle

# Run .syla language conformance suite
./target/release/syle test conformance/spec_suite.syla
```

## Updating Diagnostics or Grammar
- Whenever adding or modifying an error code, document it with bad/good examples in [docs/DIAGNOSTICS.md](docs/DIAGNOSTICS.md).
- Keep [docs/GRAMMAR.ebnf](docs/GRAMMAR.ebnf) synchronized with [crates/syle_parser/src/lib.rs](crates/syle_parser/src/lib.rs).
- Keep `selfhost/` updated if adding new syntax used inside self-hosted modules, and verify `cargo test -p syle_cli --test selfhost_bootstrap`.
