use std::path::{Path, PathBuf};
use std::process::Command;

use syla_stdlib::RuntimePolicy;
use syla_vm::bytecode::{self, MAGIC, VERSION};

fn syla_bin() -> &'static str {
    env!("CARGO_BIN_EXE_syla")
}

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
}

fn compiler_src() -> PathBuf {
    repo_root().join("selfhost").join("syla0").join("compiler.syla")
}

fn temp_dir(prefix: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    // A process-local counter makes every directory unique even when two
    // parallel tests read the same coarse clock value (seen on macOS CI).
    use std::sync::atomic::{AtomicUsize, Ordering};
    static NEXT_DIR: AtomicUsize = AtomicUsize::new(0);
    let nanos = nanos
        .wrapping_mul(65536)
        .wrapping_add(NEXT_DIR.fetch_add(1, Ordering::Relaxed) as u128);
    let dir = std::env::temp_dir().join(format!("{}_{}_{}", prefix, std::process::id(), nanos));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("create temp test dir");
    dir
}

fn run_cli(args: &[&str], cwd: Option<&Path>) -> (bool, String, String) {
    let mut cmd = Command::new(syla_bin());
    cmd.args(args);
    if let Some(dir) = cwd {
        cmd.current_dir(dir);
    }
    let out = cmd.output().expect("execute syla CLI");
    (
        out.status.success(),
        String::from_utf8_lossy(&out.stdout).replace("\r\n", "\n"),
        String::from_utf8_lossy(&out.stderr).replace("\r\n", "\n"),
    )
}

fn run_node_wasm(wasm_path: &Path, dir: &Path) -> String {
    let runner = dir.join("run_wasm.js");
    std::fs::write(
        &runner,
        r#"
const fs = require('fs');
const bin = fs.readFileSync(process.argv[2]);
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
"#,
    )
    .expect("write node wasm runner");
    let out = Command::new("node")
        .arg(&runner)
        .arg(wasm_path)
        .output()
        .expect("run node wasm");
    assert!(
        out.status.success(),
        "Node.js execution of {} failed:\nstdout={}\nstderr={}",
        wasm_path.display(),
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).replace("\r\n", "\n")
}

fn encode_custom_sylabc(
    extra_consts: &[&[u8]],
    main_fn: u32,
    num_regs: u32,
    max_stack: u32,
    code: &[u8],
    term: &[u8],
) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(&MAGIC);
    out.extend_from_slice(&VERSION.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes()); // flags
    // const pool: index 0 is "__main" string constant
    out.extend_from_slice(&((1 + extra_consts.len()) as u32).to_le_bytes());
    out.push(0x05); // CONST_STRING
    out.extend_from_slice(&6u32.to_le_bytes());
    out.extend_from_slice(b"__main");
    for c in extra_consts {
        out.extend_from_slice(c);
    }
    // main_fn + capabilities
    out.extend_from_slice(&main_fn.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    // 1 function "__main"
    out.extend_from_slice(&1u32.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes()); // name_const = 0 ("__main")
    out.extend_from_slice(&0u32.to_le_bytes()); // params.len()
    out.extend_from_slice(&0u32.to_le_bytes()); // num_captures
    out.extend_from_slice(&num_regs.to_le_bytes());
    out.extend_from_slice(&max_stack.to_le_bytes());
    // 1 block
    out.extend_from_slice(&1u32.to_le_bytes());
    out.extend_from_slice(&(code.len() as u32).to_le_bytes());
    out.extend_from_slice(code);
    out.extend_from_slice(term);
    out
}

#[test]
fn x64_pe32plus_executes_verified_subset_with_parity() {
    let dir = temp_dir("syla_x64_pe_parity");
    let src_path = dir.join("x64_prog.syla");
    let exe_path = dir.join("x64_prog.exe");
    let prog = r#"Edition 2026.

fn fib(n: Integer) -> Integer {
    if n <= 1 {
        return n.
    }
    return fib(n - 1) + fib(n - 2).
}

fn is_even(n: Integer) -> Boolean {
    if n == 0 { return true. }
    return is_odd(n - 1).
}

fn is_odd(n: Integer) -> Boolean {
    if n == 0 { return false. }
    return is_even(n - 1).
}

let a = 7 + 3 * 4 - 2.
let b = 2 ** 5.
let c = (-19) / 4.
let d = (-19) % 4.
Yield a.
Yield b.
Yield c.
Yield d.

Let mutable acc be 0.
Let mutable i be 1.
while i <= 6 {
    Set acc to acc + i * i.
    Set i to i + 1.
}
Yield acc.

Let mutable rep_sum be 0.
Repeat 5 times:
    Set rep_sum to rep_sum + 3.
End
Yield rep_sum.

Yield fib(10).
Yield is_even(14).
Yield is_odd(14).
Yield (a == 17 && !(b <= 30)) || false.
Yield math::min(42, -7).
Yield math::max(42, -7).
Yield math::abs_int(-12345).

let greeting = "hello x64!".
Yield greeting.
Yield len(greeting).
Yield greeting == "hello x64!".
Yield greeting != "other".
Assert acc == 91.
"#;
    std::fs::write(&src_path, prog).expect("write x64 program");

    let (vm_ok, _vm_out, vm_err) = run_cli(&["run", src_path.to_str().unwrap()], None);
    assert!(vm_ok, "VM execution failed: {vm_err}");

    let (build_ok, _bout, berr) = run_cli(
        &[
            "build",
            src_path.to_str().unwrap(),
            "--target",
            "x64-pe",
            "-o",
            exe_path.to_str().unwrap(),
        ],
        None,
    );
    assert!(build_ok, "x64 build failed: {berr}");

    let pe_bytes = std::fs::read(&exe_path).expect("read emitted PE32+");
    assert_eq!(&pe_bytes[0..2], b"MZ");
    assert_eq!(&pe_bytes[0x80..0x84], b"PE\0\0");
    assert_eq!(u16::from_le_bytes([pe_bytes[0x84], pe_bytes[0x85]]), 0x8664);
    assert!(pe_bytes.windows(12).any(|w| w == b"KERNEL32.dll"));
    assert!(pe_bytes.windows(12).any(|w| w == b"GetStdHandle"));
    assert!(pe_bytes.windows(9).any(|w| w == b"WriteFile"));
    assert!(pe_bytes.windows(11).any(|w| w == b"ExitProcess"));

    #[cfg(windows)]
    {
        let out = Command::new(&exe_path)
            .output()
            .expect("execute direct x64 PE32+ executable");
        assert!(
            out.status.success(),
            "x64 PE32+ exited with {:?}: stderr={}",
            out.status.code(),
            String::from_utf8_lossy(&out.stderr)
        );
        let x64_out = String::from_utf8_lossy(&out.stdout).replace("\r\n", "\n");
        assert_eq!(x64_out, _vm_out, "x64 PE32+ output must match syla VM");
    }

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn x64_rejects_unsupported_constructs_explicitly() {
    let dir = temp_dir("syla_x64_reject");
    let cases = [
        (
            "float_case",
            "Edition 2026.\nLet x be 3.5 + 1.5.\nYield x.\n",
            vec!["Float", "ConstFloat", "FloatArithmetic"],
        ),
        (
            "list_case",
            "Edition 2026.\nLet xs be [1, 2, 3].\nYield len(xs).\n",
            vec!["MakeList", "List"],
        ),
        (
            "record_case",
            "Edition 2026.\nDefine record P with x: Integer End.\nLet p be P { x: 1 }.\nYield p.x.\n",
            vec!["ConstructRecord", "Record"],
        ),
        (
            "closure_case",
            "Edition 2026.\nlet k = 10.\nlet f = fn(x: Integer) => x + k.\nYield f(5).\n",
            vec!["MakeClosure", "Closure"],
        ),
        (
            "fs_case",
            "Edition 2026.\nRequire capability FileRead.\nYield fs::exists(\"Cargo.toml\").\n",
            vec!["FileRead", "fs::exists", "builtin"],
        ),
        // Async lowering introduces constructs outside the x64 subset; the
        // backend must refuse the whole program, never emit a binary.
        (
            "async_case",
            "Edition 2026.\nasync fn tick() -> Integer {\n  return 1.\n}\nLet fut be tick().\nYield 0.\n",
            vec!["unsupported construct in x64 backend", "Spawn/Await"],
        ),
    ];

    for (name, src, needles) in cases {
        let p = dir.join(format!("{name}.syla"));
        let out_exe = dir.join(format!("{name}.exe"));
        std::fs::write(&p, src).expect("write reject fixture");
        let (ok, stdout, stderr) = run_cli(
            &[
                "build",
                p.to_str().unwrap(),
                "--target",
                "x64",
                "-o",
                out_exe.to_str().unwrap(),
            ],
            None,
        );
        assert!(!ok, "x64 backend silently accepted unsupported case {name}");
        assert!(
            !out_exe.exists(),
            "x64 backend wrote output binary despite error for {name}"
        );
        let msg = format!("{stdout}\n{stderr}");
        assert!(
            needles.iter().any(|n| msg.contains(n)),
            "x64 error for {name} did not name unsupported construct ({needles:?}): {msg}"
        );
    }

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn x64_coff_and_elf64_framing_are_valid() {
    let dir = temp_dir("syla_x64_obj_elf");
    let src_path = dir.join("obj_elf.syla");
    let obj_path = dir.join("obj_elf.obj");
    let elf_path = dir.join("obj_elf.elf");
    std::fs::write(
        &src_path,
        "Edition 2026.\nfn sq(n: Integer) -> Integer { return n * n. }\nYield sq(9).\nYield \"elf-ok\".\n",
    )
    .expect("write obj_elf fixture");

    let (ok_obj, _, err_obj) = run_cli(
        &[
            "build",
            src_path.to_str().unwrap(),
            "--target",
            "x64-obj",
            "-o",
            obj_path.to_str().unwrap(),
        ],
        None,
    );
    assert!(ok_obj, "x64-obj failed: {err_obj}");
    let coff = std::fs::read(&obj_path).expect("read COFF object");
    assert_eq!(u16::from_le_bytes([coff[0], coff[1]]), 0x8664); // IMAGE_FILE_MACHINE_AMD64
    let num_sec = u16::from_le_bytes([coff[2], coff[3]]);
    assert!(num_sec >= 2, "expected .text and .rdata sections in COFF");
    assert!(coff.windows(5).any(|w| w == b".text"));
    assert!(coff.windows(6).any(|w| w == b".rdata"));

    let (ok_elf, _, err_elf) = run_cli(
        &[
            "build",
            src_path.to_str().unwrap(),
            "--target",
            "x64-elf",
            "-o",
            elf_path.to_str().unwrap(),
        ],
        None,
    );
    assert!(ok_elf, "x64-elf failed: {err_elf}");
    let elf = std::fs::read(&elf_path).expect("read ELF64 binary");
    assert_eq!(&elf[0..4], b"\x7FELF");
    assert_eq!(elf[4], 2); // ELFCLASS64
    assert_eq!(elf[5], 1); // ELFDATA2LSB
    assert_eq!(u16::from_le_bytes([elf[16], elf[17]]), 2); // ET_EXEC
    assert_eq!(u16::from_le_bytes([elf[18], elf[19]]), 0x003E); // EM_X86_64

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn bytecode_cli_build_emit_run_and_shorthand_parity() {
    let dir = temp_dir("syla_bc_parity");
    let src_path = dir.join("bc_prog.syla");
    let bc_path = dir.join("bc_prog.sylabc");
    let prog = r#"Edition 2026.
Require capability FileRead.

Define record Item with id: Integer, label: String End.
Define choice MaybeNum with Val(Integer), Empty End.

fn fib(n: Integer) -> Integer {
    if n <= 1 { return n. }
    return fib(n - 1) + fib(n - 2).
}

fn eval_m(m: MaybeNum) -> Integer {
    match m {
        case Val(v) => { return v * 2. }
        case Empty => { return -1. }
    }.
    return 0.
}

fn check_ok(flag: Boolean) -> Result<Integer, String> {
    if flag { return Ok(21). }
    return Err("nope").
}

fn double_ok(flag: Boolean) -> Result<Integer, String> {
    let x = check_ok(flag)?.
    return Ok(x * 2).
}

Yield fib(9).
Yield 3.25 + 1.75.
Yield 'K'.
Let it be Item { id: 7, label: "tag" }.
Yield it.id.
Yield it.label.
Yield eval_m(MaybeNum::Val(20)).
Yield eval_m(MaybeNum::Empty).
Yield double_ok(true).unwrap_or(0).
Yield double_ok(false).unwrap_or(-5).

Let mutable xs be [10, 20].
xs.push(30).
Yield len(xs).
Yield xs[2].

let base = 100.
let f = fn(z: Integer) => base + z.
Yield f(23).
Yield text::upper("syla").
Yield fs::exists("Cargo.toml").
"#;
    std::fs::write(&src_path, prog).expect("write bytecode test program");

    let (vm_ok, vm_out, vm_err) = run_cli(&["run", src_path.to_str().unwrap()], Some(&repo_root()));
    assert!(vm_ok, "VM execution failed: {vm_err}");

    let (emit_ok, disasm, emit_err) = run_cli(&["emit", "bytecode", src_path.to_str().unwrap()], None);
    assert!(emit_ok, "emit bytecode failed: {emit_err}");
    assert!(disasm.contains(".sylabc"), "missing header in disasm");
    assert!(disasm.contains("PushConst"), "missing PushConst in disasm");
    assert!(disasm.contains("Yield"), "missing Yield in disasm");

    let (build_ok, _, build_err) = run_cli(
        &[
            "build",
            src_path.to_str().unwrap(),
            "--target",
            "bytecode",
            "-o",
            bc_path.to_str().unwrap(),
        ],
        None,
    );
    assert!(build_ok, "build --target bytecode failed: {build_err}");

    let raw = std::fs::read(&bc_path).expect("read .sylabc");
    assert_eq!(&raw[0..8], &MAGIC);
    assert_eq!(u32::from_le_bytes([raw[8], raw[9], raw[10], raw[11]]), VERSION);
    let decoded = bytecode::decode_and_validate(&raw).expect("decode_and_validate");
    assert!(!decoded.functions.is_empty());

    let (run_bc_ok, bc_out, run_bc_err) =
        run_cli(&["run", bc_path.to_str().unwrap()], Some(&repo_root()));
    assert!(run_bc_ok, "syla run .sylabc failed: {run_bc_err}");
    assert_eq!(bc_out, vm_out, ".sylabc execution must match VM output");

    let (short_ok, short_out, short_err) =
        run_cli(&[bc_path.to_str().unwrap()], Some(&repo_root()));
    assert!(short_ok, "syla <file.sylabc> shorthand failed: {short_err}");
    assert_eq!(short_out, vm_out, "shorthand .sylabc must match VM output");

    // Verify dynamic capability denial works when executing .sylabc directly.
    let (denied_ok, _, denied_err) = run_cli(
        &[
            "run",
            bc_path.to_str().unwrap(),
            "--deny-capability",
            "FileRead",
        ],
        Some(&repo_root()),
    );
    assert!(!denied_ok, "FileRead denial must reject fs::exists inside .sylabc");
    assert!(
        denied_err.contains("E0403") || denied_err.contains("capability") || denied_err.contains("FileRead"),
        "expected capability denial error, got: {denied_err}"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn bytecode_validator_rejects_corrupt_and_malformed_containers_before_execution() {
    let dir = temp_dir("syla_bc_corrupt");
    let valid_src = dir.join("valid.syla");
    let valid_bc = dir.join("valid.sylabc");
    std::fs::write(&valid_src, "Edition 2026.\nYield 42.\n").expect("write valid.syla");
    let (ok, _, err) = run_cli(
        &[
            "build",
            valid_src.to_str().unwrap(),
            "--target",
            "bytecode",
            "-o",
            valid_bc.to_str().unwrap(),
        ],
        None,
    );
    assert!(ok, "build valid.sylabc failed: {err}");
    let valid_bytes = std::fs::read(&valid_bc).expect("read valid.sylabc");

    // 1. Bad magic
    let mut bad_magic = valid_bytes.clone();
    bad_magic[0..8].copy_from_slice(b"BADSYLA!");
    assert!(bytecode::decode_and_validate(&bad_magic).is_err());

    // 2. Bad version
    let mut bad_ver = valid_bytes.clone();
    bad_ver[8..12].copy_from_slice(&(VERSION + 99).to_le_bytes());
    assert!(bytecode::decode_and_validate(&bad_ver).is_err());

    // 3. Truncated stream
    let trunc = valid_bytes[..valid_bytes.len() - 5].to_vec();
    assert!(bytecode::decode_and_validate(&trunc).is_err());

    // 4. Trailing bytes
    let mut trailing = valid_bytes.clone();
    trailing.extend_from_slice(&[0xDE, 0xAD]);
    assert!(bytecode::decode_and_validate(&trailing).is_err());

    // 5. Invalid opcode (0xFE)
    let bad_op = encode_custom_sylabc(&[], 0, 1, 4, &[0xFE], &[0x02]);
    let err_op = bytecode::decode_and_validate(&bad_op).unwrap_err();
    assert!(err_op.contains("opcode") || err_op.contains("0xfe") || err_op.contains("FE"), "got: {err_op}");

    // 6. Out-of-bounds const pool index
    let mut oob_const = vec![0x02]; // OP_PUSH_CONST
    oob_const.extend_from_slice(&999u32.to_le_bytes());
    let bad_const = encode_custom_sylabc(&[], 0, 1, 4, &oob_const, &[0x02]);
    assert!(bytecode::decode_and_validate(&bad_const).is_err());

    // 7. Out-of-bounds local register index
    let mut oob_reg = vec![0x05]; // OP_LOAD_LOCAL
    oob_reg.extend_from_slice(&99u32.to_le_bytes());
    let bad_reg = encode_custom_sylabc(&[], 0, 2, 4, &oob_reg, &[0x02]);
    assert!(bytecode::decode_and_validate(&bad_reg).is_err());

    // 8. Out-of-bounds jump target block
    let mut oob_term = vec![0x00]; // TERM_JUMP
    oob_term.extend_from_slice(&42u32.to_le_bytes());
    let bad_blk = encode_custom_sylabc(&[], 0, 1, 4, &[], &oob_term);
    assert!(bytecode::decode_and_validate(&bad_blk).is_err());

    // 9. Operand stack underflow (even if preceded by valid instrs — validator must stop BEFORE execution!)
    let bad_underflow = encode_custom_sylabc(&[], 0, 1, 4, &[0x03], &[0x02]); // OP_POP on empty stack
    assert!(bytecode::execute_bytecode(&bad_underflow, RuntimePolicy::default(), false).is_err());

    // 10. Operand stack overflow (push constant twice with max_stack = 1)
    let mut c_int = vec![0x01]; // CONST_INT
    c_int.extend_from_slice(&7i64.to_le_bytes());
    let mut push_int = vec![0x02];
    push_int.extend_from_slice(&1u32.to_le_bytes()); // const index 1 (0 is "__main")
    let mut overflow_code = Vec::new();
    overflow_code.extend_from_slice(&push_int);
    overflow_code.extend_from_slice(&push_int);
    overflow_code.push(0x40); // OP_YIELD (only reached if validator failed!)
    let bad_overflow = encode_custom_sylabc(&[&c_int], 0, 1, 1, &overflow_code, &[0x02]);
    assert!(bytecode::decode_and_validate(&bad_overflow).is_err());

    // Verify CLI `syla run` rejects corrupt file cleanly without executing anything
    let bad_path = dir.join("corrupt.sylabc");
    std::fs::write(&bad_path, &bad_overflow).expect("write corrupt.sylabc");
    let (cli_ok, cli_out, cli_err) = run_cli(&["run", bad_path.to_str().unwrap()], None);
    assert!(!cli_ok, "CLI accepted corrupt .sylabc");
    assert!(cli_out.is_empty(), "corrupt .sylabc produced output before validation: {cli_out}");
    assert!(!cli_err.is_empty(), "corrupt .sylabc produced no error message");

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn selfhost_compiler_emits_wat_wasm_and_bytecode_with_parity() {
    let dir = temp_dir("syla_selfhost_m5");
    let root = repo_root();
    let sample = root.join("selfhost").join("syla0").join("corpus").join("m5_core_parity.syla");
    let expected = std::fs::read_to_string(
        root.join("selfhost").join("syla0").join("corpus").join("m5_core_parity.expected"),
    )
    .expect("read m5_core_parity.expected")
    .replace("\r\n", "\n");

    let (vm_ok, vm_out, vm_err) = run_cli(&["run", sample.to_str().unwrap()], Some(&root));
    assert!(vm_ok, "VM failed on m5_core_parity.syla: {vm_err}");
    assert_eq!(vm_out, expected);

    // 1. Self-hosted --target wat
    let wat_path = dir.join("m5.wat");
    let (wat_ok, wat_out, wat_err) = run_cli(
        &[
            "run",
            compiler_src().to_str().unwrap(),
            "--",
            "--target",
            "wat",
            "-o",
            wat_path.to_str().unwrap(),
            sample.to_str().unwrap(),
        ],
        Some(&root),
    );
    assert!(wat_ok, "selfhost --target wat failed: stdout={wat_out} stderr={wat_err}");
    let wat_txt = std::fs::read_to_string(&wat_path).expect("read m5.wat");
    assert!(wat_txt.starts_with("(module"), "invalid WAT header");
    assert!(wat_txt.contains("syla_yield_i64") && wat_txt.contains("(export \"_start\""));

    // 2. Self-hosted --target wasm -> execute in Node.js V8
    let wasm_path = dir.join("m5.wasm");
    let (wasm_ok, wasm_out, wasm_err) = run_cli(
        &[
            "run",
            compiler_src().to_str().unwrap(),
            "--",
            "--target",
            "wasm",
            "-o",
            wasm_path.to_str().unwrap(),
            sample.to_str().unwrap(),
        ],
        Some(&root),
    );
    assert!(wasm_ok, "selfhost --target wasm failed: stdout={wasm_out} stderr={wasm_err}");
    let wasm_bytes = std::fs::read(&wasm_path).expect("read m5.wasm");
    assert_eq!(&wasm_bytes[0..8], b"\0asm\x01\0\0\0", "invalid WASM magic/version");
    let node_out = run_node_wasm(&wasm_path, &dir);
    assert_eq!(
        node_out, expected,
        "selfhost WASM executed in Node.js must match m5_core_parity.expected"
    );

    // 3. Self-hosted --target bytecode -> validate & execute via syla run
    let bc_path = dir.join("m5.sylabc");
    let (bc_ok, bc_out, bc_err) = run_cli(
        &[
            "run",
            compiler_src().to_str().unwrap(),
            "--",
            "--target",
            "bytecode",
            "-o",
            bc_path.to_str().unwrap(),
            sample.to_str().unwrap(),
        ],
        Some(&root),
    );
    assert!(bc_ok, "selfhost --target bytecode failed: stdout={bc_out} stderr={bc_err}");
    let bc_bytes = std::fs::read(&bc_path).expect("read m5.sylabc");
    bytecode::decode_and_validate(&bc_bytes).expect("selfhost .sylabc must pass strict validator");
    let (run_bc_ok, run_bc_out, run_bc_err) = run_cli(&["run", bc_path.to_str().unwrap()], Some(&root));
    assert!(run_bc_ok, "syla run selfhost m5.sylabc failed: {run_bc_err}");
    assert_eq!(
        run_bc_out, expected,
        "selfhost bytecode executed by syla_vm::bytecode must match m5_core_parity.expected"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn selfhost_compiler_rejects_unsupported_wasm_features_explicitly() {
    let dir = temp_dir("syla_selfhost_reject");
    let root = repo_root();
    let bytes_sample = root.join("selfhost").join("syla0").join("corpus").join("bytes.syla");
    let out_wasm = dir.join("should_fail.wasm");

    let (ok, stdout, stderr) = run_cli(
        &[
            "run",
            compiler_src().to_str().unwrap(),
            "--",
            "--target",
            "wasm",
            "-o",
            out_wasm.to_str().unwrap(),
            bytes_sample.to_str().unwrap(),
        ],
        Some(&root),
    );
    assert!(!ok, "selfhost WASM target must reject unsupported Bytes operations");
    assert!(!out_wasm.exists(), "selfhost WASM must not emit binary on failure");
    let combined = format!("{stdout}\n{stderr}");
    assert!(
        combined.contains("E0910"),
        "expected explicit E0910 diagnostic for unsupported WASM feature, got: {combined}"
    );

    let _ = std::fs::remove_dir_all(&dir);
}
