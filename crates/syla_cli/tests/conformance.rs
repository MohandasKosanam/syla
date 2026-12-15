//! Comprehensive end-to-end integration and conformance test suite for SYLA.

use std::fs;
use std::path::Path;
use std::process::Command;
use syla_ai_bridge::{OfflineRuleTranslator, suggest_and_verify};
use syla_codegen::{emit_c_header, native, wasm};
use syla_diagnostics::{DiagnosticBag, SourceMap};
use syla_ir::{IrModule, lower};
use syla_lexer::tokenize;
use syla_opt::{OptLevel, optimize};
use syla_parser::parse;
use syla_safety::verify;
use syla_sema::analyze;
use syla_stdlib::RuntimePolicy;
use syla_types::Capability;
use syla_vm::{execute, run_tests};

/// Unique value for temporary directory names. A process-local counter keeps
/// names distinct even when parallel tests read the same coarse clock value.
fn unique_nanos() -> u128 {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    nanos
        .wrapping_mul(65536)
        .wrapping_add(NEXT.fetch_add(1, Ordering::Relaxed) as u128)
}

fn compile_full(src: &str, opt: OptLevel) -> Result<(IrModule, SourceMap), (DiagnosticBag, SourceMap)> {
    let mut sm = SourceMap::new();
    let mut bag = DiagnosticBag::new();
    let fid = sm.add_file("test.syla", src);
    let (toks, ldiags) = tokenize(fid, src);
    bag.extend(ldiags);
    let parsed = parse(&toks);
    bag.extend(parsed.diagnostics);
    if bag.has_errors() {
        return Err((bag, sm));
    }
    let checked = analyze(&parsed.program);
    bag.extend(checked.diagnostics.clone());
    if bag.has_errors() {
        return Err((bag, sm));
    }
    let safety = verify(&checked);
    bag.extend(safety.diagnostics);
    if bag.has_errors() {
        return Err((bag, sm));
    }
    let mut ir = lower(&checked);
    optimize(&mut ir, opt);
    Ok((ir, sm))
}

fn eval_yielded(src: &str) -> Vec<String> {
    let (ir, sm) = compile_full(src, OptLevel::Standard).unwrap_or_else(|(bag, sm)| {
        panic!("Unexpected compile errors:\n{}", bag.render_all_human(&sm));
    });
    let _ = sm;
    execute(&ir, RuntimePolicy::default(), false)
        .expect("VM execution failed")
        .yielded
}

fn expect_error_code(src: &str, code: &str) {
    let err = compile_full(src, OptLevel::Standard).expect_err("Expected compilation to fail");
    let codes: Vec<&str> = err.0.items().iter().map(|d| d.code.as_str()).collect();
    assert!(
        codes.contains(&code),
        "Expected error code {}, got {:?}\n{}",
        code,
        codes,
        err.0.render_all_human(&err.1)
    );
}

#[test]
fn all_four_syntax_styles_produce_identical_ir_and_output() {
    let english = "\
Let price be 500.
Let quantity be 4.
Calculate total as price multiplied by quantity.
Yield total.";
    let conventional = "\
price = 500.
quantity = 4.
total = price * quantity.
Yield total.";
    let hybrid = "\
Let price be 500.
quantity = 4.
total = price * quantity.
Yield total.";

    let (ir1, _) = compile_full(english, OptLevel::Standard).unwrap();
    let (ir2, _) = compile_full(conventional, OptLevel::Standard).unwrap();
    let (ir3, _) = compile_full(hybrid, OptLevel::Standard).unwrap();

    assert_eq!(ir1.pretty_print(), ir2.pretty_print());
    assert_eq!(ir2.pretty_print(), ir3.pretty_print());

    assert_eq!(eval_yielded(english), vec!["2000"]);
    assert_eq!(eval_yielded(conventional), vec!["2000"]);
    assert_eq!(eval_yielded(hybrid), vec!["2000"]);

    let math_style = "\
a = 10.
b = 20.
c = (a + b) * 2.
Yield c.";
    assert_eq!(eval_yielded(math_style), vec!["60"]);
}

#[test]
fn optimizer_preserves_semantics_and_folds_constants() {
    let src = "\
Let x be 2 + 3 * 4.
Let y be x + 0.
Let z be y * 1.
Let mutable acc be 0.
For i from 1 to 5 inclusive do:
    Set acc to acc + i.
End.
Yield z.
Yield acc.";

    let (ir_unopt, _) = compile_full(src, OptLevel::None).unwrap();
    let (mut ir_opt, _) = compile_full(src, OptLevel::None).unwrap();
    let stats = optimize(&mut ir_opt, OptLevel::Standard);
    assert!(stats.folded_constants > 0, "Expected constant folding stats > 0");

    let out0 = execute(&ir_unopt, RuntimePolicy::default(), false).unwrap().yielded;
    let out2 = execute(&ir_opt, RuntimePolicy::default(), false).unwrap().yielded;
    assert_eq!(out0, vec!["14", "15"]);
    assert_eq!(out0, out2);
}

#[test]
fn rejects_ambiguous_english_and_static_errors() {
    expect_error_code("Make the application better.", "E0105");
    expect_error_code("price = 10.\ntotal = price * quantity.", "E0201");
    expect_error_code("x = 10 + \"hello\".", "E0202");
    expect_error_code("If 42 then Yield 1. End.", "E0202");
    expect_error_code("x = 10.\nx = 20.", "E0205");
    expect_error_code("Let x be 10", "E0101");
}

#[test]
fn enforces_ownership_borrowing_and_lifetimes() {
    expect_error_code("a = [1, 2, 3].\nb = a.\nYield a.", "E0301");
    expect_error_code(
        "mutable items = [1, 2].\nr = Borrow items.\nitems.push(3).\nYield r.",
        "E0302",
    );
    expect_error_code("items = [1, 2].\nm = Mutably borrow items.", "E0303");
    expect_error_code(
        "fn bad() -> &Integer {\n    x = 42.\n    Return Borrow x.\n}",
        "E0306",
    );
    expect_error_code(
        "items = [1, 2].\nRepeat 2 times:\n    moved = items.\nEnd.",
        "E0305",
    );

    // Valid borrowing, cloning, and deterministic drops
    let ok_src = "\
Let xs be [1, 2, 3].
r1 = Borrow xs.
r2 = Borrow xs.
ys = Clone xs.
Yield r1.
Yield r2.
Yield len(ys).";
    let (ir, _) = compile_full(ok_src, OptLevel::Standard).unwrap();
    let res = execute(&ir, RuntimePolicy::default(), false).unwrap();
    assert_eq!(res.yielded, vec!["[1, 2, 3]", "[1, 2, 3]", "3"]);
    assert!(res.dropped_count > 0, "Expected deterministic Drop execution");
}

#[test]
fn enforces_capability_security_static_and_runtime() {
    // Missing static capability declaration
    expect_error_code("x = fs::exists(\"Cargo.toml\").", "E0401");
    expect_error_code("t = time::now_millis().", "E0401");

    // Declared static capability succeeds, unless runtime sandbox explicitly denies it
    let temp_file = std::env::temp_dir().join("syla_cap_test.txt");
    let src = format!(
        "Require capability FileRead, FileWrite.\n\
         _w = fs::write_file({:?}, \"syla-ok\").\n\
         res = fs::read_file({:?}).\n\
         Yield res.unwrap_or(\"err\").",
        temp_file.to_string_lossy(),
        temp_file.to_string_lossy()
    );
    let (ir, _) = compile_full(&src, OptLevel::Standard).unwrap();

    // Runtime sandbox denial overrides static declaration
    let mut denied_policy = RuntimePolicy::default();
    denied_policy.denied.insert(Capability::FileWrite);
    let err = execute(&ir, denied_policy, false).expect_err("Expected sandbox denial");
    assert!(err.contains("E0403"));

    // Allowed execution succeeds and cleans up
    let out = execute(&ir, RuntimePolicy::default(), false).unwrap().yielded;
    assert_eq!(out, vec!["syla-ok"]);
    let _ = fs::remove_file(&temp_file);
}

#[test]
fn supports_scoped_grammar_extensions_and_rejects_collisions() {
    let ok = "\
Use extension \"finance\" version \"1.0\".
Use extension \"physics\" version \"1.0\".
Extend grammar rule \"triple <x>\" => x * 3.
Yield 15 percent of 200.
Yield 4 squared.
Yield 3 cubed.
Yield square root of 49.0.
Yield triple 14.";
    assert_eq!(eval_yielded(ok), vec!["30.0", "16", "27", "7.0", "42"]);

    // Reject colliding extension with core keyword
    expect_error_code("Extend grammar rule \"let <x>\" => x.", "E0152");
    // Reject duplicate custom grammar rule
    expect_error_code(
        "Extend grammar rule \"dup <x>\" => x.\nExtend grammar rule \"dup <x>\" => x + 1.",
        "E0152",
    );
}

#[test]
fn executes_concurrency_closures_records_choices_and_self_hosting_eval() {
    let repo_root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap().parent().unwrap();
    for (file, expected) in [
        ("examples/02_control_flow_and_functions.syla", vec!["720", "55", "42", "3"]),
        ("examples/03_types_records_choices.syla", vec!["12.56636", "20.0", "30", "-1"]),
        ("examples/05_concurrency_channels.syla", vec!["5050", "5050"]),
        ("examples/08_self_hosting_mini_eval.syla", vec!["60", "2000"]),
    ] {
        let src = fs::read_to_string(repo_root.join(file)).unwrap();
        assert_eq!(eval_yielded(&src), expected, "Mismatch in {}", file);
    }

    // Run SYLA native `Test "..."` suite
    let spec_src = fs::read_to_string(repo_root.join("conformance/spec_suite.syla")).unwrap();
    let (ir, _) = compile_full(&spec_src, OptLevel::Standard).unwrap();
    let outcomes = run_tests(&ir, RuntimePolicy::default());
    assert_eq!(outcomes.len(), 12);
    for o in outcomes {
        assert!(o.passed, "Spec test '{}' failed: {:?}", o.name, o.error);
    }
}

#[test]
fn emits_and_executes_wasm_and_native_and_c_header() {
    let src = "\
fn square(n: Integer) -> Integer {
    return n * n.
}
Let a be 5.
Let b be square(a).
Yield b.
Yield if b > 20 then b else 0.";

    let (ir, _) = compile_full(src, OptLevel::Standard).unwrap();

    // 1. Check C ABI header generation
    let hdr = emit_c_header(&ir, "TEST_H");
    assert!(hdr.contains("int64_t syla_square(int64_t n);"));

    // 2. Check WAT output
    let wat = wasm::emit_wat(&ir);
    assert!(wat.contains("(export \"_start\")"));
    assert!(wat.contains("(export \"square\")"));

    // 3. Emit real .wasm binary and execute it with Node.js!
    let wasm_bytes = wasm::emit_wasm_binary(&ir);
    assert_eq!(&wasm_bytes[0..4], b"\0asm");
    let tmp_dir = std::env::temp_dir().join(format!(
        "syla_conformance_artifacts_{}_{}",
        std::process::id(),
        unique_nanos()
    ));
    let _ = fs::remove_dir_all(&tmp_dir);
    fs::create_dir_all(&tmp_dir).unwrap();
    let wasm_path = tmp_dir.join("test_mod.wasm");
    fs::write(&wasm_path, &wasm_bytes).unwrap();

    let node_out = Command::new("node")
        .arg("-e")
        .arg("const fs=require('fs');const b=fs.readFileSync(process.argv[1]);let m;WebAssembly.instantiate(b,{env:{syla_yield_i64:v=>console.log(v.toString()),syla_yield_f64:v=>console.log(v),syla_yield_bool:v=>console.log(Boolean(v)),syla_yield_str:(p,l)=>console.log(Buffer.from(m.buffer,p,l).toString('utf8'))}}).then(r=>{m=r.instance.exports.memory;r.instance.exports._start();});")
        .arg(&wasm_path)
        .output()
        .expect("Failed to run node for WASM verification");
    assert!(
        node_out.status.success(),
        "WASM failed in Node: {}",
        String::from_utf8_lossy(&node_out.stderr)
    );
    let wasm_stdout = String::from_utf8_lossy(&node_out.stdout)
        .lines()
        .map(|s| s.trim().to_string())
        .collect::<Vec<_>>();
    assert_eq!(wasm_stdout, vec!["25", "25"]);

    // 4. Compile native executable and verify identical output!
    let exe_name = if cfg!(windows) { "test_native.exe" } else { "test_native" };
    let exe_path = tmp_dir.join(exe_name);
    native::compile_native_binary(&ir, &exe_path, 2).expect("Native compilation failed");
    let native_out = Command::new(&exe_path).output().expect("Failed to run native binary");
    assert!(native_out.status.success());
    let native_stdout = String::from_utf8_lossy(&native_out.stdout)
        .lines()
        .map(|s| s.trim().to_string())
        .collect::<Vec<_>>();
    assert_eq!(native_stdout, vec!["25", "25"]);

    let _ = fs::remove_dir_all(&tmp_dir);
}

#[test]
fn verifies_diagnostic_json_and_ai_bridge_isolation() {
    let err = compile_full("total = price * quantity.", OptLevel::Standard).unwrap_err();
    let json = err.0.render_all_json(&err.1);
    assert!(json.contains("\"code\":\"E0201\""));
    assert!(json.contains("\"title\":\"Undefined variable\""));

    let translator = OfflineRuleTranslator;
    let res = suggest_and_verify(&translator, "multiply 500 and 4").unwrap();
    assert!(res.compiler_accepted);
    assert_eq!(eval_yielded(&res.candidate_source), vec!["2000"]);
}

#[test]
fn cli_end_to_end_and_native_self_hosting_eval() {
    let syla_bin = env!("CARGO_BIN_EXE_syla");
    let repo_root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap().parent().unwrap();

    // 1. Modular import via CLI
    let mod_out = Command::new(syla_bin)
        .args(["run", repo_root.join("examples/09_modular_import.syla").to_str().unwrap()])
        .output()
        .unwrap();
    assert!(mod_out.status.success());
    assert_eq!(String::from_utf8_lossy(&mod_out.stdout).trim(), "144");

    // 2. Built-in `syla test` runner
    let test_out = Command::new(syla_bin)
        .args(["test", repo_root.join("conformance/spec_suite.syla").to_str().unwrap()])
        .output()
        .unwrap();
    assert!(test_out.status.success());
    assert!(String::from_utf8_lossy(&test_out.stdout).contains("12 passed, 0 failed"));

    // 3. `syla fmt --style english` (style conversion does not preserve comments,
    //    so commented sources require the explicit `--strip-comments` opt-in)
    let fmt_out = Command::new(syla_bin)
        .args([
            "fmt",
            repo_root.join("examples/01_four_styles.syla").to_str().unwrap(),
            "--style",
            "english",
            "--strip-comments",
        ])
        .output()
        .unwrap();
    assert!(fmt_out.status.success());
    let fmt_txt = String::from_utf8_lossy(&fmt_out.stdout);
    assert!(fmt_txt.contains("Let conv_price be 500."));
    assert!(fmt_txt.contains("conv_price multiplied by conv_qty"));

    // 4. `syla check --diagnostic-format json` on valid file
    let chk_out = Command::new(syla_bin)
        .args(["check", repo_root.join("examples/01_four_styles.syla").to_str().unwrap(), "--diagnostic-format", "json"])
        .output()
        .unwrap();
    assert!(chk_out.status.success());
    assert_eq!(String::from_utf8_lossy(&chk_out.stdout).trim(), "[]");

    // 5. `syla assist`
    let assist_out = Command::new(syla_bin)
        .args(["assist", "add 10 and 32"])
        .output()
        .unwrap();
    assert!(assist_out.status.success());
    assert!(String::from_utf8_lossy(&assist_out.stdout).contains("Deterministic compiler accepted: true"));

    // 6. Native binary compilation of self-hosting RPN evaluator.
    // Use a unique directory per process so parallel CI runs (and a stale
    // executable left by an earlier run) cannot clash on a fixed path.
    let tmp_dir = std::env::temp_dir().join(format!(
        "syla_cli_native_rpn_{}_{}",
        std::process::id(),
        unique_nanos()
    ));
    let _ = fs::remove_dir_all(&tmp_dir);
    fs::create_dir_all(&tmp_dir).unwrap();
    let exe_path = tmp_dir.join(if cfg!(windows) { "rpn.exe" } else { "rpn" });
    let _ = fs::remove_file(&exe_path);
    let build_out = Command::new(syla_bin)
        .args([
            "build",
            repo_root.join("examples/08_self_hosting_mini_eval.syla").to_str().unwrap(),
            "--target",
            "native",
            "-o",
            exe_path.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(
        build_out.status.success(),
        "Native RPN build failed: {}",
        String::from_utf8_lossy(&build_out.stderr)
    );
    let rpn_run = Command::new(&exe_path).output().unwrap();
    assert!(rpn_run.status.success());
    let rpn_lines: Vec<String> = String::from_utf8_lossy(&rpn_run.stdout)
        .lines()
        .map(|s| s.trim().to_string())
        .collect();
    assert_eq!(rpn_lines, vec!["60", "2000"]);
    let _ = fs::remove_dir_all(&tmp_dir);
}

/// A cache hit for a native build must still produce a runnable executable.
/// `fs::write` of cached bytes creates mode 0644 on Unix; before the fix the
/// second build produced a file that failed with PermissionDenied (EACCES).
#[test]
#[cfg(unix)]
fn cached_native_build_restores_executable_permission() {
    use std::os::unix::fs::PermissionsExt;
    let syla_bin = env!("CARGO_BIN_EXE_syla");
    let repo_root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap().parent().unwrap();
    let dir = std::env::temp_dir().join(format!(
        "syla_cached_exec_{}_{}",
        std::process::id(),
        unique_nanos()
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let prog = repo_root.join("examples/08_self_hosting_mini_eval.syla");
    let first = dir.join("first");
    let second = dir.join("second");
    let run_build = |out: &Path| {
        Command::new(syla_bin)
            .args([
                "build",
                prog.to_str().unwrap(),
                "--target",
                "native",
                "-o",
                out.to_str().unwrap(),
            ])
            .env("SYLA_NO_INCREMENTAL", "0")
            .output()
            .expect("build")
    };
    let b1 = run_build(&first);
    assert!(b1.status.success(), "first build failed: {}", String::from_utf8_lossy(&b1.stderr));
    let b2 = run_build(&second);
    assert!(b2.status.success(), "second build failed: {}", String::from_utf8_lossy(&b2.stderr));
    // The same source and target must be a cache hit (the second output is
    // restored from cache instead of recompiled).
    let b2_stdout = String::from_utf8_lossy(&b2.stdout);
    assert!(
        b2_stdout.contains("cached"),
        "expected a cache hit for the second build, got: {}",
        b2_stdout
    );
    let mode = fs::metadata(&second).unwrap().permissions().mode();
    assert!(mode & 0o111 != 0, "cached native binary is not executable: mode {:o}", mode);
    let run = Command::new(&second).output().expect("run cached executable");
    assert!(run.status.success());
    let lines: Vec<String> = String::from_utf8_lossy(&run.stdout)
        .lines()
        .map(|s| s.trim().to_string())
        .collect();
    assert_eq!(lines, vec!["60", "2000"]);
    let _ = fs::remove_dir_all(&dir);
}
