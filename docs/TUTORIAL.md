# Syle Programming Language Tutorial

Welcome to **Syle (`.syla`)** — a deterministic, human-oriented, ownership-safe compiled language that unifies Controlled English, mathematical expressions, conventional syntax, and hybrid combinations on a single compiler pipeline.

---

## 1. Building & Installing the Toolchain

Syle compiles with zero external Rust crates using only the Rust toolchain (`std`):

```bash
cargo build --release --bin syle
./target/release/syle version
```

Optional WebAssembly execution verification uses Node.js (`node`).

---

## 2. Scaffolding a Project (`syle init`)

Create a new manifest-backed Syle workspace:

```bash
syle init hello_syle
cd hello_syle
```

This generates:

- `syle.toml` — edition pinning (`2026`), module search paths, and `[capabilities]` security policy
- `src/main.syla` — executable entry file
- `tests/basic_test.syla` — built-in `Test` suite
- `.gitignore`

Run, check, and test your project directly from anywhere inside it:

```bash
syle check
syle run
syle test
```

---

## 3. Expressing Logic in Four Syntax Styles

All four expression styles parse into an equivalent AST and lower to identical Common IR:

```syle
Edition 2026.

// 1. Controlled English
Let price be 500.
Let quantity be 4.
Calculate total_en as price multiplied by quantity.
Yield total_en.

// 2. Conventional & 3. Mathematical
conv_total = 500 * 4.
math_expr = (10 + 20) * 2.
Yield conv_total.
Yield math_expr.

// 4. Hybrid conditionals
Let base be 70.
bonus = 40.
Yield if (base + bonus) > 100 then base + bonus else 0.
```

Ungrammatical or ambiguous English prose (e.g. `Make the application better.`) is deterministically rejected with `E0105` rather than guessed.

---

## 4. Ownership, Borrowing & Cloning

Syle enforces memory safety statically at compile time without a garbage collector (`E0301`–`E0306`):

- **Immutable by default**: Use `Let mutable x be ...` or `let mut x = ...` when mutation or exclusive borrows are required.
- **Move vs Borrow vs Clone**:

```syle
Let items be [10, 20, 30].

// Multiple shared borrows allowed concurrently
let view = Borrow items.
Yield len(view).

// Independent deep copy
let copy_items = Clone items.
Yield copy_items.
```

---

## 5. Records, Choices, Pattern Matching & `?` Error Handling

```syle
Edition 2026.

Define record Rectangle with
    width: Float,
    height: Float
End.

impl Rectangle {
    fn area(self) -> Float {
        return self.width * self.height.
    }
}

Define choice Shape with
    Circle(Float),
    Box(Rectangle)
End.

fn safe_div(a: Integer, b: Integer) -> Result<Integer, String> {
    if b == 0 {
        return Err("division by zero").
    }
    return Ok(a / b).
}

fn pipeline(x: Integer, y: Integer) -> Result<Integer, String> {
    let q = safe_div(x, y)?.
    return Ok(q + 10).
}

Yield pipeline(100, 5).unwrap_or(-1).
```

---

## 6. Capability Security & Sandboxing

Privileged APIs require explicit static declarations (`E0401`/`E0402`) and obey runtime & `syle.toml` sandbox policies (`E0403`):

```syle
Edition 2026.
Require capability FileRead, FileWrite.

_w = fs::write_file("notes.txt", "hello syle").
Yield fs::read_file("notes.txt").unwrap_or("error").
```

In `syle.toml`, restrict project capabilities cleanly:

```toml
[capabilities]
allow = ["Console", "FileRead"]
deny = ["Network", "Process", "Ffi"]
```

Or override dynamically via CLI flags:

```bash
syle run app.syla --deny-capability FileWrite
```

---

## 7. Compiling to Native Binaries, WebAssembly & Docs

- **Native machine code executable**:
  ```bash
  syle build src/main.syla --target native -o app.exe
  ```
- **WebAssembly 1.0 (`.wasm` / `.wat`)**:
  ```bash
  syle build src/main.syla --target wasm -o app.wasm
  syle build src/main.syla --target wat -o app.wat
  ```
- **Generate Markdown API docs & Mermaid dependency/capability graphs**:
  ```bash
  syle doc src/ -o API.md
  syle graph src/main.syla -o deps.mmd
  ```
- **Normalize formatting**:
  ```bash
  syle fmt src/main.syla --style english
  ```

---

## 8. Editor Setup (`syle lsp`, Multiline REPL & VS Code Extension)

Syle ships a zero-dependency Language Server (`syle lsp`) supporting live diagnostics, hover types/capabilities, go-to-definition, find references, document symbols, completion, quick-fix code actions, symbol rename, and formatting, alongside an interactive multiline REPL (`syle repl` with `:type`, `:ir`, and `:caps`).

An installable VS Code extension is included under [`editors/vscode/`](../editors/vscode/):

1. Ensure `syle` is on your `PATH` (or configure `"syle.server.path"` in VS Code settings).
2. Symlink or copy `editors/vscode/` into `~/.vscode/extensions/syle-language` (or open `editors/vscode` and press `F5` in VS Code to launch an Extension Development Host).
3. Open any `.syla` file for syntax highlighting, inline diagnostics, completions, quick-fixes, go-to-definition, rename, and format-on-save.
