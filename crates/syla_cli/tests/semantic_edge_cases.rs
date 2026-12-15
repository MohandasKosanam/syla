//! SYLA-002 Phase 2 regression suite.
//!
//! These tests pin the *specified* semantics of numeric edge cases, deep
//! equality, collection ordering, match-guard scoping and Unicode scalar
//! validation. Expected values are derived independently (two's-complement
//! modular arithmetic, Unicode scalar-value rules, documented evaluation order)
//! and then required to agree across every executable backend:
//!
//! * `syla run` (deterministic VM),
//! * `syla build --target native` (Rust-mediated native binary),
//! * `syla build --target wasm` (executed in Node.js with the four `env` imports),
//! * `syla build --target native-c` (ISO C99, when a host C compiler exists).
//!
//! Cross-backend agreement alone is not treated as proof: each expected value is
//! written out explicitly below.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::{SystemTime, UNIX_EPOCH};

use syla_codegen::c99;

fn syla_bin() -> &'static str {
    env!("CARGO_BIN_EXE_syla")
}

fn work_dir(tag: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    // A process-local counter makes every directory unique even when two
    // parallel tests read the same coarse clock value (seen on macOS CI).
    use std::sync::atomic::{AtomicUsize, Ordering};
    static NEXT_DIR: AtomicUsize = AtomicUsize::new(0);
    let nanos = nanos
        .wrapping_mul(65536)
        .wrapping_add(NEXT_DIR.fetch_add(1, Ordering::Relaxed) as u128);
    let dir = std::env::temp_dir().join(format!("{}_{}_{}", tag, std::process::id(), nanos));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("create work dir");
    dir
}

fn lines(raw: &[u8]) -> Vec<String> {
    String::from_utf8_lossy(raw)
        .lines()
        .map(|l| l.trim_end_matches('\r').to_string())
        .collect()
}

fn run_vm(file: &Path) -> Output {
    Command::new(syla_bin())
        .args(["run", file.to_str().unwrap()])
        .output()
        .expect("spawn `syla run`")
}

fn build_and_run_native(file: &Path, dir: &Path, stem: &str) -> Output {
    let exe = dir.join(if cfg!(windows) {
        format!("{}_nat.exe", stem)
    } else {
        format!("{}_nat", stem)
    });
    let build = Command::new(syla_bin())
        .args([
            "build",
            file.to_str().unwrap(),
            "--target",
            "native",
            "-o",
            exe.to_str().unwrap(),
        ])
        .output()
        .expect("spawn native build");
    assert!(
        build.status.success(),
        "native build failed for `{}`: {}",
        file.display(),
        String::from_utf8_lossy(&build.stderr)
    );
    Command::new(&exe).output().expect("run native binary")
}

fn build_and_run_wasm(file: &Path, dir: &Path, stem: &str) -> Output {
    let wasm = dir.join(format!("{}.wasm", stem));
    let build = Command::new(syla_bin())
        .args([
            "build",
            file.to_str().unwrap(),
            "--target",
            "wasm",
            "-o",
            wasm.to_str().unwrap(),
        ])
        .output()
        .expect("spawn wasm build");
    assert!(
        build.status.success(),
        "wasm build failed for `{}`: {}",
        file.display(),
        String::from_utf8_lossy(&build.stderr)
    );
    let host_js = r#"
const fs = require('fs');
const bin = fs.readFileSync(process.argv[1]);
let mem;
const fmtF64 = v => Number.isInteger(v) ? v.toFixed(1) : String(v);
WebAssembly.instantiate(bin, {
  env: {
    syla_yield_i64: v => console.log(v.toString()),
    syla_yield_f64: v => console.log(fmtF64(v)),
    syla_yield_bool: v => console.log(v !== 0 ? 'true' : 'false'),
    syla_yield_str: (p, l) => console.log(Buffer.from(mem.buffer, p, l).toString('utf8')),
  }
}).then(res => {
  mem = res.instance.exports.memory;
  res.instance.exports._start();
}).catch(err => {
  console.error(err);
  process.exit(1);
});
"#;
    Command::new("node")
        .arg("-e")
        .arg(host_js)
        .arg(&wasm)
        .output()
        .expect("run wasm in node")
}

/// Compiles with the C99 backend and runs the resulting executable.
/// Returns `None` when no host C compiler exists and `SYLA_REQUIRE_CC` is unset.
fn build_and_run_c99(file: &Path, dir: &Path, stem: &str) -> Option<Output> {
    if c99::find_c_compiler().is_none() {
        if syla_diagnostics::require_cc_strict() {
            panic!("SYLA_REQUIRE_CC=1 is set but no C compiler was discovered");
        }
        eprintln!("SKIPPED C99 execution: no host C compiler discovered");
        return None;
    }
    let exe = dir.join(if cfg!(windows) {
        format!("{}_c99.exe", stem)
    } else {
        format!("{}_c99", stem)
    });
    let build = Command::new(syla_bin())
        .args([
            "build",
            file.to_str().unwrap(),
            "--target",
            "native-c",
            "-o",
            exe.to_str().unwrap(),
        ])
        .output()
        .expect("spawn native-c build");
    assert!(
        build.status.success(),
        "native-c build failed for `{}`: {}",
        file.display(),
        String::from_utf8_lossy(&build.stderr)
    );
    Some(Command::new(&exe).output().expect("run c99 binary"))
}

/// Requires identical stdout on VM, native, WASM and (when available) C99 and
/// compares it against the independently derived expected lines.
fn assert_parity(tag: &str, src: &str, expected: &[&str]) {
    let dir = work_dir(tag);
    let file = dir.join(format!("{}.syla", tag));
    fs::write(&file, src).expect("write program");

    let vm = run_vm(&file);
    assert!(
        vm.status.success(),
        "VM failed for `{}`: {}",
        tag,
        String::from_utf8_lossy(&vm.stderr)
    );
    let vm_out = lines(&vm.stdout);
    let exp: Vec<String> = expected.iter().map(|s| s.to_string()).collect();
    assert_eq!(vm_out, exp, "VM output mismatch for `{}`", tag);

    let nat = build_and_run_native(&file, &dir, tag);
    assert!(
        nat.status.success(),
        "native failed for `{}`: {}",
        tag,
        String::from_utf8_lossy(&nat.stderr)
    );
    assert_eq!(lines(&nat.stdout), exp, "native output mismatch for `{}`", tag);

    let wasm = build_and_run_wasm(&file, &dir, tag);
    assert!(
        wasm.status.success(),
        "wasm failed for `{}`: {}",
        tag,
        String::from_utf8_lossy(&wasm.stderr)
    );
    assert_eq!(lines(&wasm.stdout), exp, "wasm output mismatch for `{}`", tag);

    if let Some(c_run) = build_and_run_c99(&file, &dir, tag) {
        assert!(
            c_run.status.success(),
            "c99 failed for `{}`: {}",
            tag,
            String::from_utf8_lossy(&c_run.stderr)
        );
        assert_eq!(lines(&c_run.stdout), exp, "c99 output mismatch for `{}`", tag);
    }

    let _ = fs::remove_dir_all(&dir);
}

/// Requires the program to abort on every backend (documented runtime trap),
/// and that the VM reports a non-empty diagnostic.
fn assert_traps(tag: &str, src: &str) {
    let dir = work_dir(tag);
    let file = dir.join(format!("{}.syla", tag));
    fs::write(&file, src).expect("write program");

    let vm = run_vm(&file);
    assert!(!vm.status.success(), "expected a VM trap for `{}`", tag);
    assert!(
        !vm.stderr.is_empty(),
        "expected a VM diagnostic message for `{}`",
        tag
    );

    let nat = build_and_run_native(&file, &dir, tag);
    assert!(!nat.status.success(), "expected a native trap for `{}`", tag);

    let wasm = build_and_run_wasm(&file, &dir, tag);
    assert!(!wasm.status.success(), "expected a WASM trap for `{}`", tag);

    if let Some(c_run) = build_and_run_c99(&file, &dir, tag) {
        assert!(!c_run.status.success(), "expected a C99 trap for `{}`", tag);
    }

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn numeric_boundary_semantics_parity() {
    // i64::MIN = -2^63 (built without an intermediate overflow).
    // 2^63 wraps modulo 2^64 to i64::MIN. Two's complement: (-2)^3 = -8.
    // to_int truncates toward zero: 1e18 exact, -3.9 -> -3.
    // 'A' = U+0041 = 65; 65 as Character = 'A'; U+10FFFF is the last valid scalar.
    let src = r#"Edition 2026.
Let m be -9223372036854775807 - 1.
Yield m.
Let neg be -1.
Yield m % neg.
Let e63 be 63.
Yield 2 ** e63.
Yield (-2) ** 3.
Yield 2 ** 0.
Yield 0 ** 0.
Let bigf be 1.0e18.
Yield to_int(bigf).
Let negf be -3.9.
Yield to_int(negf).
Yield 'A' as Integer.
Yield 65 as Character.
Yield (1114111 as Character) as Integer.
Yield to_float(2).
"#;
    assert_parity(
        "numeric_boundaries",
        src,
        &[
            "-9223372036854775808",
            "0",
            "-9223372036854775808",
            "-8",
            "1",
            "1",
            "1000000000000000000",
            "-3",
            "65",
            "A",
            "1114111",
            "2.0",
        ],
    );
}

#[test]
fn numeric_traps_fail_across_all_backends() {
    // i64::MIN / -1 is not representable and must trap (i64::MIN % -1 is 0).
    assert_traps(
        "trap_div_overflow",
        "Edition 2026.\nLet m be -9223372036854775807 - 1.\nLet neg be -1.\nYield m / neg.\n",
    );
    // Integer power with a negative exponent has no exact integer result; the
    // language requires an explicit Float conversion instead of silently
    // producing a Float from an Integer operation.
    assert_traps(
        "trap_pow_negative",
        "Edition 2026.\nLet z be -1.\nYield 2 ** z.\n",
    );
    // Out-of-range Float -> Integer conversion must trap, not saturate.
    assert_traps(
        "trap_int_from_inf",
        "Edition 2026.\nLet big be 1.0e308 * 10.0.\nYield to_int(big).\n",
    );
    // NaN -> Integer must trap. NaN is produced by a domain-invalid pow.
    assert_traps(
        "trap_int_from_nan",
        "Edition 2026.\nLet n be math::pow(-1.0, 0.5).\nYield to_int(n).\n",
    );
    // Surrogate code points and values outside U+0000..=U+10FFFF are not Unicode
    // scalar values and must be rejected at conversion time.
    for (tag, value) in [
        ("trap_char_surrogate", "55296"),
        ("trap_char_out_of_range", "1114112"),
        ("trap_char_negative", "-5"),
    ] {
        let src = format!("Edition 2026.\nLet n be {}.\nYield n as Character.\n", value);
        assert_traps(tag, &src);
    }
}

#[test]
fn deep_equality_collections_and_ordering_parity() {
    // Structural equality for lists, tuples, records and choices; sets compare by
    // cardinality + membership (insertion order is irrelevant); maps iterate in
    // deterministic key order regardless of insertion order.
    let src = r#"Edition 2026.
Assert [1, 2] == [1, 2].
Assert not ([1, 2] == [1, 3]).
Assert (1, 2) == (1, 2).
Assert not ((1, 2) == (1, 3)).
Define choice A with
    X(Integer),
    Y
End.
Assert A::X(1) == A::X(1).
Assert not (A::X(1) == A::Y).
Define record R with
    a: Integer,
    b: String
End.
Assert R { a: 1, b: "z" } == R { a: 1, b: "z" }.
Assert not (R { a: 1, b: "z" } == R { a: 2, b: "z" }).
Assert 'a' < 'b'.
Assert 'A' < 'a'.
Let mutable s1: Set<Integer> be Set::new().
let _e1 = s1.insert(3).
let _e2 = s1.insert(1).
Assert s1.contains(3).
Assert not s1.insert(1).
Assert s1.len() == 2.
Let mutable s2: Set<Integer> be Set::new().
let _e3 = s2.insert(1).
let _e4 = s2.insert(3).
Assert s1 == s2.
Assert s1.remove(3).
Assert not s1.remove(3).
Assert s1.len() == 1.
Let mutable m be {"c": 3, "a": 1, "b": 2}.
Assert m.keys() == ["a", "b", "c"].
Assert m.values() == [1, 2, 3].
Assert m.contains_key("b").
Assert not m.contains_key("zz").
Assert m.remove("b").unwrap_or(-1) == 2.
Assert m.len() == 2.
Yield "collections-ok".
"#;
    assert_parity("deep_equality", src, &["collections-ok"]);
}

#[test]
fn match_guard_scoping_and_punctuation_free_match_parity() {
    // Guards are evaluated in source order; a failing guard must not leak its
    // bindings and must fall through to the next arm. `Match ... with` (no colon)
    // is a documented punctuation-free form that must behave identically to `:`.
    let src = r#"Edition 2026.
Define function classify(p: (Integer, Integer)) returning String:
    return match p {
        (a, b) if a > b => "gt",
        (a, b) when a == b => "eq",
        (a, b) => "lt:" + to_string(a + b),
    }.
End.
Define function pick(s: String) returning String:
    return match (s, 1) {
        (x, n) if len(x) > 4 => "long",
        (x, n) when len(x) == 4 => "four",
        (x, n) => "short:" + x,
    }.
End.
Yield classify((5, 3)).
Yield classify((4, 4)).
Yield classify((1, 9)).
Yield pick("abcdef").
Yield pick("abcd").
Yield pick("xy").
Let v be 2.
Match v with
    case 1 => Yield "one".
    case 2 => Yield "two".
    case _ => Yield "other".
End.
"#;
    assert_parity(
        "match_guards",
        src,
        &["gt", "eq", "lt:10", "long", "four", "short:xy", "two"],
    );
}

#[test]
fn duplicate_method_implementation_is_rejected() {
    let dir = work_dir("dup_method");
    let file = dir.join("dup.syla");
    fs::write(
        &file,
        r#"Edition 2026.
trait T {
    fn f(self) -> Integer.
}
Define record R with
    a: Integer
End.
impl T for R {
    fn f(self) -> Integer { return 1. }
}
impl R {
    fn f(self) -> Integer { return 2. }
}
Yield R { a: 1 }.f().
"#,
    )
    .expect("write dup.syla");

    let out = Command::new(syla_bin())
        .args(["check", file.to_str().unwrap()])
        .output()
        .expect("spawn check");
    assert!(!out.status.success(), "duplicate method must be rejected");
    let rendered = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(
        rendered.contains("E0226"),
        "expected E0226, got: {}",
        rendered
    );

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn unrecognized_english_diagnostics_are_actionable() {
    for (tag, statement, needle) in [
        ("is", "Let x be 1 is.", "`:` instead of `is`"),
        ("the", "Let x be 1 the value.", "articles/fillers"),
        ("that", "Yield x that thing.", "articles/fillers"),
    ] {
        let dir = work_dir(&format!("diag_{}", tag));
        let file = dir.join("diag.syla");
        fs::write(
            &file,
            format!("Edition 2026.\n{}\nYield x.\n", statement),
        )
        .expect("write diagnostic program");

        let out = Command::new(syla_bin())
            .args(["check", file.to_str().unwrap()])
            .output()
            .expect("spawn check");
        assert!(!out.status.success(), "`{}` must be rejected", statement);
        let rendered = format!(
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(
            rendered.contains("E0105"),
            "expected E0105 for `{}`, got: {}",
            statement,
            rendered
        );
        assert!(
            rendered.contains(needle),
            "expected help containing `{}` for `{}`, got: {}",
            needle,
            statement,
            rendered
        );

        let _ = fs::remove_dir_all(&dir);
    }
}
