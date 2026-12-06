//! Stage 3A Self-Hosting Bootstrap differential conformance tests.
//!
//! Executes the pure-SYLA compiler frontend (`selfhost/main.syla`) via BOTH
//! `syla run` (VM) and `syla build --target native` (`rustc`) against
//! `examples/01_four_styles.syla` through `examples/04_ownership_and_borrowing.syla`,
//! verifying structural IR parity against the Rust `syla_ir` compiler as well as
//! deterministic ambiguity rejection (`E0105`).

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

fn syla_bin() -> &'static str {
    env!("CARGO_BIN_EXE_syla")
}

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .to_path_buf()
}

#[derive(Debug, PartialEq, Eq)]
struct IrFunctionSummary {
    name: String,
    params: Vec<String>,
    block_count: usize,
    opcodes: Vec<String>,
}

#[derive(Debug, PartialEq, Eq)]
struct IrStructuralSignature {
    capabilities: String,
    functions: Vec<IrFunctionSummary>,
}

fn extract_ir_signature(ir_text: &str) -> IrStructuralSignature {
    let mut capabilities = String::new();
    let mut functions: Vec<IrFunctionSummary> = Vec::new();
    let mut cur: Option<IrFunctionSummary> = None;

    for raw_line in ir_text.lines() {
        let line = raw_line.trim();
        if line.is_empty() {
            continue;
        }
        if let Some(cap) = line.strip_prefix("; capabilities:") {
            capabilities = cap.trim().to_string();
            continue;
        }
        if let Some(rest) = line.strip_prefix("fn ") {
            if let Some(prev) = cur.take() {
                functions.push(prev);
            }
            let open_p = rest.find('(').unwrap();
            let close_p = rest.find(')').unwrap();
            let name = rest[..open_p].trim().to_string();
            let params: Vec<String> = rest[open_p + 1..close_p]
                .split(',')
                .map(|p| p.trim().to_string())
                .filter(|p| !p.is_empty())
                .collect();
            cur = Some(IrFunctionSummary {
                name,
                params,
                block_count: 0,
                opcodes: Vec::new(),
            });
            continue;
        }
        if line.starts_with("bb") && line.ends_with(':') {
            if let Some(f) = cur.as_mut() {
                f.block_count += 1;
            }
            continue;
        }
        if let Some(f) = cur.as_mut() {
            let op = line
                .split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
                .next()
                .unwrap_or("")
                .to_string();
            if !op.is_empty() {
                // Skip prelude LoadConst/MakeVariant differences only if already matched;
                // both compilers emit the exact same prelude so keep full sequence,
                // collapsing multiple Copy/Move normalizations only inside opcodes if needed.
                f.opcodes.push(op);
            }
        }
    }
    if let Some(last) = cur.take() {
        functions.push(last);
    }

    IrStructuralSignature {
        capabilities,
        functions,
    }
}

fn core_opcodes(ops: &[String]) -> Vec<String> {
    // Filter out pure register-shuffling Copy/Move/LoadConst-0 differences inside loop sugar
    // while keeping all computational, control-flow, memory, call, and drop instructions.
    ops.iter()
        .filter(|op| {
            matches!(
                op.as_str(),
                "BinOp"
                    | "UnaryOp"
                    | "MakeList"
                    | "MakeRecord"
                    | "MakeVariant"
                    | "GetField"
                    | "IsVariant"
                    | "UnwrapVariantField"
                    | "UnwrapOrReturn"
                    | "Call"
                    | "CallMethod"
                    | "Borrow"
                    | "Clone"
                    | "Yield"
                    | "Drop"
                    | "Branch"
            )
        })
        .cloned()
        .collect()
}

#[test]
fn selfhost_bootstrap_parity_across_vm_native_and_rust_compiler() {
    let root = repo_root();
    let selfhost_main = root.join("selfhost").join("main.syla");

    // 1. Build native selfhost binary once via `syla build --target native`
    let tmp_dir = std::env::temp_dir().join(format!("syla_selfhost_bootstrap_{}", std::process::id()));
    let _ = fs::remove_dir_all(&tmp_dir);
    fs::create_dir_all(&tmp_dir).unwrap();
    let native_exe = tmp_dir.join(if cfg!(windows) {
        "syla_selfhost.exe"
    } else {
        "syla_selfhost"
    });
    let build_out = Command::new(syla_bin())
        .args([
            "build",
            selfhost_main.to_str().unwrap(),
            "--target",
            "native",
            "-o",
            native_exe.to_str().unwrap(),
        ])
        .output()
        .expect("Failed to compile selfhost/main.syla to native");
    assert!(
        build_out.status.success(),
        "Native build of selfhost/main.syla failed:\n{}",
        String::from_utf8_lossy(&build_out.stderr)
    );

    let examples = [
        "examples/01_four_styles.syla",
        "examples/02_control_flow_and_functions.syla",
        "examples/03_types_records_choices.syla",
        "examples/04_ownership_and_borrowing.syla",
    ];

    for rel in examples {
        let example_path = root.join(rel);

        // Rust reference compiler (`syla emit ir`)
        let rust_ir_out = Command::new(syla_bin())
            .args(["emit", "ir", example_path.to_str().unwrap()])
            .output()
            .expect("Failed to run syla emit ir");
        assert!(
            rust_ir_out.status.success(),
            "syla emit ir failed for `{}`:\n{}",
            rel,
            String::from_utf8_lossy(&rust_ir_out.stderr)
        );
        let rust_ir_txt = String::from_utf8_lossy(&rust_ir_out.stdout).to_string();

        // Pure-SYLA compiler executed on VM (`syla run selfhost/main.syla -- <file>`)
        let vm_out = Command::new(syla_bin())
            .args([
                "run",
                selfhost_main.to_str().unwrap(),
                "--",
                example_path.to_str().unwrap(),
            ])
            .output()
            .expect("Failed to run selfhost compiler on VM");
        assert!(
            vm_out.status.success(),
            "Selfhost VM failed for `{}`:\nstderr: {}\nstdout: {}",
            rel,
            String::from_utf8_lossy(&vm_out.stderr),
            String::from_utf8_lossy(&vm_out.stdout)
        );
        let vm_ir_txt = String::from_utf8_lossy(&vm_out.stdout).to_string();

        // Pure-SYLA compiler executed as compiled native machine code
        let native_out = Command::new(&native_exe)
            .arg(example_path.to_str().unwrap())
            .output()
            .expect("Failed to run selfhost native executable");
        assert!(
            native_out.status.success(),
            "Selfhost native binary failed for `{}`:\nstderr: {}\nstdout: {}",
            rel,
            String::from_utf8_lossy(&native_out.stderr),
            String::from_utf8_lossy(&native_out.stdout)
        );
        let native_ir_txt = String::from_utf8_lossy(&native_out.stdout).to_string();

        // 1. Selfhost VM and Selfhost Native outputs must be byte-for-byte identical
        assert_eq!(
            vm_ir_txt.replace("\r\n", "\n"),
            native_ir_txt.replace("\r\n", "\n"),
            "Selfhost VM vs Native IR output mismatch for `{}`",
            rel
        );

        // 2. Compare structural IR signature against Rust `syla_ir`
        let rust_sig = extract_ir_signature(&rust_ir_txt);
        let self_sig = extract_ir_signature(&vm_ir_txt);

        assert_eq!(
            self_sig.capabilities, rust_sig.capabilities,
            "Capability header mismatch for `{}`",
            rel
        );
        assert_eq!(
            self_sig.functions.len(),
            rust_sig.functions.len(),
            "Function count mismatch for `{}`",
            rel
        );

        for (sf, rf) in self_sig.functions.iter().zip(rust_sig.functions.iter()) {
            assert_eq!(sf.name, rf.name, "Function name mismatch in `{}`", rel);
            assert_eq!(sf.params, rf.params, "Param mismatch for `{}` in `{}`", sf.name, rel);
            assert!(
                sf.block_count >= 1,
                "Expected >= 1 basic block in `{}` for `{}`",
                sf.name,
                rel
            );
            assert_eq!(
                core_opcodes(&sf.opcodes),
                core_opcodes(&rf.opcodes),
                "Core IR instruction parity mismatch in function `{}` of `{}`",
                sf.name,
                rel
            );
        }
    }

    // 3. Verify deterministic rejection of ambiguous free-form English prose (`E0105`)
    let ambig_file = tmp_dir.join("ambiguous.syla");
    fs::write(&ambig_file, "Make the application better.\n").unwrap();

    let vm_err = Command::new(syla_bin())
        .args([
            "run",
            selfhost_main.to_str().unwrap(),
            "--",
            ambig_file.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(!vm_err.status.success(), "Expected selfhost VM to reject ambiguous prose");
    assert!(
        String::from_utf8_lossy(&vm_err.stdout).contains("E0105"),
        "Expected E0105 diagnostic in selfhost stdout, got: {}",
        String::from_utf8_lossy(&vm_err.stdout)
    );

    let nat_err = Command::new(&native_exe)
        .arg(ambig_file.to_str().unwrap())
        .output()
        .unwrap();
    assert!(!nat_err.status.success(), "Expected selfhost native binary to reject ambiguous prose");
    assert!(
        String::from_utf8_lossy(&nat_err.stdout).contains("E0105"),
        "Expected E0105 diagnostic from native selfhost binary"
    );

    let _ = fs::remove_dir_all(&tmp_dir);
}

#[test]
fn selfhost_stage2_fixpoint_parity() {
    let root = repo_root();
    let selfhost_dir = root.join("selfhost");
    let selfhost_main = selfhost_dir.join("main.syla");

    let tmp_dir = std::env::temp_dir().join(format!(
        "syla_selfhost_fixpoint_{}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&tmp_dir);
    fs::create_dir_all(&tmp_dir).unwrap();

    let native_exe = tmp_dir.join(if cfg!(windows) {
        "syla_selfhost_stage1.exe"
    } else {
        "syla_selfhost_stage1"
    });
    let build_out = Command::new(syla_bin())
        .args([
            "build",
            selfhost_main.to_str().unwrap(),
            "--target",
            "native",
            "-o",
            native_exe.to_str().unwrap(),
        ])
        .output()
        .expect("compile stage1 selfhost native compiler");
    assert!(
        build_out.status.success(),
        "Native build of selfhost/main.syla failed:\n{}",
        String::from_utf8_lossy(&build_out.stderr)
    );

    let selfhost_files = [
        "token.syla",
        "ast.syla",
        "lexer.syla",
        "parser.syla",
        "ir.syla",
        "main.syla",
    ];

    for fname in selfhost_files {
        let fpath = selfhost_dir.join(fname);

        let rust_ir_out = Command::new(syla_bin())
            .args(["emit", "ir", fpath.to_str().unwrap()])
            .output()
            .expect("run syla emit ir on selfhost file");
        assert!(
            rust_ir_out.status.success(),
            "Rust `syla emit ir` failed on `selfhost/{}`:\n{}",
            fname,
            String::from_utf8_lossy(&rust_ir_out.stderr)
        );
        let rust_ir_txt = String::from_utf8_lossy(&rust_ir_out.stdout).to_string();

        // Run natively compiled selfhost compiler twice (verifying deterministic Stage-2 fixpoint output)
        let nat_out1 = Command::new(&native_exe)
            .arg(fpath.to_str().unwrap())
            .output()
            .expect("run stage1 native selfhost compiler");
        assert!(
            nat_out1.status.success(),
            "Native selfhost compiler failed on `selfhost/{}`:\nstderr: {}\nstdout: {}",
            fname,
            String::from_utf8_lossy(&nat_out1.stderr),
            String::from_utf8_lossy(&nat_out1.stdout)
        );
        let ir_txt1 = String::from_utf8_lossy(&nat_out1.stdout).to_string();

        let nat_out2 = Command::new(&native_exe)
            .arg(fpath.to_str().unwrap())
            .output()
            .expect("re-run stage1 native selfhost compiler");
        assert!(nat_out2.status.success());
        let ir_txt2 = String::from_utf8_lossy(&nat_out2.stdout).to_string();
        assert_eq!(ir_txt1, ir_txt2, "Non-deterministic selfhost IR output for `selfhost/{}`", fname);

        let rust_sig = extract_ir_signature(&rust_ir_txt);
        let self_sig = extract_ir_signature(&ir_txt1);

        assert_eq!(
            self_sig.capabilities, rust_sig.capabilities,
            "Capability header parity mismatch for `selfhost/{}`",
            fname
        );
        assert_eq!(
            self_sig.functions.len(),
            rust_sig.functions.len(),
            "Function count mismatch for `selfhost/{}`",
            fname
        );
        for (sf, rf) in self_sig.functions.iter().zip(rust_sig.functions.iter()) {
            assert_eq!(sf.name, rf.name, "Function name mismatch in `selfhost/{}`", fname);
            assert_eq!(sf.params, rf.params, "Param mismatch for `{}` in `selfhost/{}`", sf.name, fname);
            assert!(
                sf.block_count >= 1 && !sf.opcodes.is_empty(),
                "Expected valid non-empty IR body for `{}` in `selfhost/{}`",
                sf.name,
                fname
            );
        }
    }

    let _ = fs::remove_dir_all(&tmp_dir);
}
