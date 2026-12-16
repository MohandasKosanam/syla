//! Generic `impl<T>` declarations: type substitution, bounds and execution.
//!
//! One generic impl block serves every instantiation of a generic target type
//! and must satisfy a trait bound for each concrete instantiation. These tests
//! execute the same program on VM, native (rustc), C99 and validated bytecode,
//! and confirm that a wrong instantiation and an unsatisfied impl bound are
//! rejected.

use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

fn syla_bin() -> &'static str {
    env!("CARGO_BIN_EXE_syla")
}

fn work_dir(tag: &str) -> PathBuf {
    use std::time::{SystemTime, UNIX_EPOCH};
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    static NEXT_DIR: AtomicUsize = AtomicUsize::new(0);
    let nanos = nanos
        .wrapping_mul(65536)
        .wrapping_add(NEXT_DIR.fetch_add(1, Ordering::Relaxed) as u128);
    let dir = std::env::temp_dir().join(format!(
        "syla_generic_impl_{}_{}_{}",
        tag,
        std::process::id(),
        nanos
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("create work dir");
    dir
}

const PROGRAM: &str = "Edition 2026.\n\
trait Container<T> { fn first(self) -> T. }\n\
Define record Box<T> with item: T End.\n\
impl<T> Container<T> for Box<T> {\n\
    fn first(self) -> T { return self.item. }\n\
}\n\
fn get_first<C: Container<Integer>>(b: C) -> Integer {\n\
    return b.first().\n\
}\n\
Let b be Box { item: 42 }.\n\
Yield b.first().\n\
Yield get_first(b).\n\
Let s be Box { item: \"text\" }.\n\
Yield s.first().\n";

fn lines(out: &str) -> Vec<String> {
    out.lines().map(|l| l.trim().to_string()).filter(|l| !l.is_empty()).collect()
}

fn expect_output(label: &str, out: &str) {
    assert_eq!(lines(out), vec!["42", "42", "text"], "{} output: {}", label, out);
}

fn build_and_run(program: &std::path::Path, dir: &std::path::Path, target: &str) {
    let exe_name = if cfg!(windows) {
        format!("{}.exe", target)
    } else {
        target.to_string()
    };
    let exe_path = dir.join(exe_name);
    let build = Command::new(syla_bin())
        .args([
            "build",
            program.to_str().unwrap(),
            "--target",
            target,
            "-o",
            exe_path.to_str().unwrap(),
        ])
        .output()
        .expect("build");
    assert!(
        build.status.success(),
        "target {} build failed:\n{}\n{}",
        target,
        String::from_utf8_lossy(&build.stdout),
        String::from_utf8_lossy(&build.stderr)
    );
    assert!(exe_path.is_file(), "target {} produced no executable", target);
    let run = Command::new(&exe_path).output().expect("run executable");
    assert!(run.status.success(), "target {} run failed", target);
    expect_output(target, &String::from_utf8_lossy(&run.stdout));
}

#[test]
fn generic_impl_runs_on_vm_native_c99_bytecode_and_wasm() {
    let dir = work_dir("exec");
    let prog = dir.join("main.syla");
    fs::write(&prog, PROGRAM).expect("write program");

    // VM
    let vm = Command::new(syla_bin())
        .args(["run", prog.to_str().unwrap()])
        .output()
        .expect("run on vm");
    assert!(vm.status.success(), "vm run failed: {}", String::from_utf8_lossy(&vm.stderr));
    expect_output("vm", &String::from_utf8_lossy(&vm.stdout));

    // Native via rustc
    build_and_run(&prog, &dir, "native");

    // C99 via host C compiler
    if syla_codegen::c99::find_c_compiler().is_some() {
        build_and_run(&prog, &dir, "native-c");
    } else if std::env::var("SYLA_REQUIRE_CC").as_deref() == Ok("1") {
        panic!("SYLA_REQUIRE_CC=1 but no host C compiler is available");
    }

    // Validated .sylabc bytecode
    let bc = dir.join("prog.sylabc");
    let bc_build = Command::new(syla_bin())
        .args([
            "build",
            prog.to_str().unwrap(),
            "--target",
            "bytecode",
            "-o",
            bc.to_str().unwrap(),
        ])
        .output()
        .expect("build bytecode");
    assert!(
        bc_build.status.success(),
        "bytecode build failed: {}",
        String::from_utf8_lossy(&bc_build.stderr)
    );
    let bc_run = Command::new(syla_bin())
        .args(["run", bc.to_str().unwrap()])
        .output()
        .expect("run bytecode");
    assert!(
        bc_run.status.success(),
        "bytecode run failed: {}",
        String::from_utf8_lossy(&bc_run.stderr)
    );
    expect_output("bytecode", &String::from_utf8_lossy(&bc_run.stdout));

    // WebAssembly artifact is produced and carries the wasm magic.
    let wasm = dir.join("prog.wasm");
    let wasm_build = Command::new(syla_bin())
        .args([
            "build",
            prog.to_str().unwrap(),
            "--target",
            "wasm",
            "-o",
            wasm.to_str().unwrap(),
        ])
        .output()
        .expect("build wasm");
    assert!(
        wasm_build.status.success(),
        "wasm build failed: {}",
        String::from_utf8_lossy(&wasm_build.stderr)
    );
    let bytes = fs::read(&wasm).expect("read wasm");
    assert!(bytes.len() > 8 && &bytes[0..4] == b"\0asm", "wasm artifact is invalid");
}

#[test]
fn generic_impl_rejects_wrong_instantiation_and_unsatisfied_bound() {
    let dir = work_dir("reject");
    let wrong = dir.join("wrong.syla");
    fs::write(
        &wrong,
        "Edition 2026.\n\
trait Container<T> { fn first(self) -> T. }\n\
Define record Box<T> with item: T End.\n\
impl<T> Container<T> for Box<T> { fn first(self) -> T { return self.item. } }\n\
fn get_first<C: Container<Integer>>(b: C) -> Integer { return b.first(). }\n\
Let s be Box { item: \"text\" }.\n\
Yield get_first(s).\n",
    )
    .expect("write wrong program");
    let out = Command::new(syla_bin())
        .args(["check", wrong.to_str().unwrap()])
        .output()
        .expect("check wrong");
    assert!(!out.status.success(), "wrong instantaneous must be rejected");
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(text.contains("E0224") && text.contains("Container<Integer>"), "{}", text);

    let bad_bound = dir.join("bad_bound.syla");
    fs::write(
        &bad_bound,
        "Edition 2026.\n\
trait Printable { fn show(self) -> String. }\n\
trait Container<T> { fn first(self) -> T. }\n\
Define record Box<T> with item: T End.\n\
impl<T: Printable> Container<T> for Box<T> { fn first(self) -> T { return self.item. } }\n\
Let b be Box { item: 7 }.\n\
Let x: Integer = b.first().\n\
Yield x.\n",
    )
    .expect("write bound program");
    let out = Command::new(syla_bin())
        .args(["check", bad_bound.to_str().unwrap()])
        .output()
        .expect("check bound");
    assert!(!out.status.success(), "unsatisfied impl bound must be rejected");
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(text.contains("E0224") && text.contains("Printable"), "{}", text);

    // The formatter preserves the generic impl header.
    let fmt_src = dir.join("fmt.syla");
    fs::write(&fmt_src, PROGRAM).expect("write fmt program");
    let fmt = Command::new(syla_bin())
        .args(["fmt", fmt_src.to_str().unwrap()])
        .output()
        .expect("fmt");
    assert!(fmt.status.success(), "fmt failed: {}", String::from_utf8_lossy(&fmt.stderr));
    let formatted = String::from_utf8_lossy(&fmt.stdout);
    assert!(formatted.contains("impl<T> Container<T> for Box<T> {"), "{}", formatted);
}
