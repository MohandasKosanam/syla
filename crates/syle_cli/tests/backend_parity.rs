//! Differential backend parity test suite: asserts identical stdout & exit
//! behavior across `syle_vm` (`syle run`), `syle build --target native`, and
//! `syle build --target wasm` (executed in Node.js with the 4 `env` imports).

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

fn syle_bin() -> &'static str {
    env!("CARGO_BIN_EXE_syle")
}

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .to_path_buf()
}

fn normalize_lines(raw: &[u8]) -> Vec<String> {
    String::from_utf8_lossy(raw)
        .lines()
        .map(|l| l.trim_end_matches('\r').to_string())
        .collect()
}

fn run_vm_cli(file: &Path) -> Vec<String> {
    let out = Command::new(syle_bin())
        .args(["run", file.to_str().unwrap()])
        .output()
        .expect("Failed to execute syle run");
    assert!(
        out.status.success(),
        "VM failed for `{}`:\nstderr: {}\nstdout: {}",
        file.display(),
        String::from_utf8_lossy(&out.stderr),
        String::from_utf8_lossy(&out.stdout)
    );
    normalize_lines(&out.stdout)
}

fn run_native_cli(file: &Path, work_dir: &Path, stem: &str) -> Vec<String> {
    let exe_name = if cfg!(windows) {
        format!("{}_nat.exe", stem)
    } else {
        format!("{}_nat", stem)
    };
    let exe_path = work_dir.join(exe_name);
    let build = Command::new(syle_bin())
        .args([
            "build",
            file.to_str().unwrap(),
            "--target",
            "native",
            "-o",
            exe_path.to_str().unwrap(),
        ])
        .output()
        .expect("Failed to spawn native build");
    assert!(
        build.status.success(),
        "Native build failed for `{}`:\nstderr: {}",
        file.display(),
        String::from_utf8_lossy(&build.stderr)
    );
    let run = Command::new(&exe_path)
        .output()
        .expect("Failed to execute native binary");
    assert!(
        run.status.success(),
        "Native execution failed for `{}`:\nstderr: {}",
        file.display(),
        String::from_utf8_lossy(&run.stderr)
    );
    normalize_lines(&run.stdout)
}

fn run_wasm_cli(file: &Path, work_dir: &Path, stem: &str) -> Vec<String> {
    let wasm_path = work_dir.join(format!("{}.wasm", stem));
    let build = Command::new(syle_bin())
        .args([
            "build",
            file.to_str().unwrap(),
            "--target",
            "wasm",
            "-o",
            wasm_path.to_str().unwrap(),
        ])
        .output()
        .expect("Failed to spawn wasm build");
    assert!(
        build.status.success(),
        "WASM build failed for `{}`:\nstderr: {}",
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
    syle_yield_i64: v => console.log(v.toString()),
    syle_yield_f64: v => console.log(fmtF64(v)),
    syle_yield_bool: v => console.log(v !== 0 ? 'true' : 'false'),
    syle_yield_str: (p, l) => console.log(Buffer.from(mem.buffer, p, l).toString('utf8')),
  }
}).then(res => {
  mem = res.instance.exports.memory;
  res.instance.exports._start();
}).catch(err => {
  console.error(err);
  process.exit(1);
});
"#;
    let node_out = Command::new("node")
        .arg("-e")
        .arg(host_js)
        .arg(&wasm_path)
        .output()
        .expect("Failed to execute node");
    assert!(
        node_out.status.success(),
        "WASM execution failed in Node for `{}`:\nstderr: {}\nstdout: {}",
        file.display(),
        String::from_utf8_lossy(&node_out.stderr),
        String::from_utf8_lossy(&node_out.stdout)
    );
    normalize_lines(&node_out.stdout)
}

fn assert_all_three_backends_match(file: &Path, work_dir: &Path, stem: &str) -> Vec<String> {
    let vm_out = run_vm_cli(file);
    let nat_out = run_native_cli(file, work_dir, stem);
    let wasm_out = run_wasm_cli(file, work_dir, stem);
    assert_eq!(
        nat_out,
        vm_out,
        "Native stdout differs from VM for `{}`",
        file.display()
    );
    assert_eq!(
        wasm_out,
        vm_out,
        "WASM stdout differs from VM for `{}`",
        file.display()
    );
    vm_out
}

#[test]
fn differential_parity_examples_01_through_09() {
    let root = repo_root();
    let tmp = std::env::temp_dir().join("syle_diff_examples_01_09");
    let _ = fs::remove_dir_all(&tmp);
    fs::create_dir_all(&tmp).unwrap();

    let examples = [
        "examples/01_four_styles.syl",
        "examples/02_control_flow_and_functions.syl",
        "examples/03_types_records_choices.syl",
        "examples/04_ownership_and_borrowing.syl",
        "examples/05_concurrency_channels.syl",
        "examples/06_capabilities_and_fs_json.syl",
        "examples/07_grammar_extensions.syl",
        "examples/08_self_hosting_mini_eval.syl",
        "examples/09_modular_import.syl",
    ];

    for (idx, rel) in examples.iter().enumerate() {
        let path = root.join(rel);
        let out = assert_all_three_backends_match(&path, &tmp, &format!("ex_{}", idx + 1));
        assert!(
            !out.is_empty(),
            "Expected non-empty output from `{}`",
            rel
        );
    }

    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn differential_parity_closures_choices_try_sets_maps_and_combinators() {
    let tmp = std::env::temp_dir().join("syle_diff_v02_features");
    let _ = fs::remove_dir_all(&tmp);
    fs::create_dir_all(&tmp).unwrap();

    let cases: &[(&str, &str, &[&str])] = &[
        (
            "closures_and_hof",
            r#"
Edition 2026.
Let offset be 10.
Let bump be |n: Integer| n + offset.
Yield bump(bump(5)).
let nums = [1, 2, 3, 4].
let transformed = nums.map(|k| k * 3).filter(|k| k > 5).
Yield len(transformed).
Yield transformed[0].
Yield transformed[1].
"#,
            &["25", "3", "6", "9"],
        ),
        (
            "choices_and_record_methods",
            r#"
Edition 2026.
Define record Vec2 with x: Integer, y: Integer End.
impl Vec2 {
    fn dot(self, other: Vec2) -> Integer {
        return self.x * other.x + self.y * other.y.
    }
}
Define choice Msg with
    Quit,
    Move(Vec2),
    Write(String)
End.
fn handle(m: Msg) -> String {
    return match m {
        Msg::Quit => "quit",
        Msg::Move(v) => to_string(v.x) + "," + to_string(v.y),
        Msg::Write(s) => s,
    }.
}
Let a be Vec2 { x: 3, y: 4 }.
Let b be Vec2 { x: 2, y: 5 }.
Yield a.dot(b).
Yield handle(Msg::Quit).
Yield handle(Msg::Move(a)).
Yield handle(Msg::Write("ok")).
"#,
            &["26", "quit", "3,4", "ok"],
        ),
        (
            "result_try_and_option_combinators",
            r#"
Edition 2026.
fn parse_and_double(s: String) -> Result<Integer, String> {
    let n = parse_int(s)?.
    return Ok(n * 2).
}
fn pipeline(s: String) -> Result<Integer, String> {
    let doubled = parse_and_double(s)?.
    return Ok(doubled + 100).
}
Yield pipeline("21").unwrap_or(-1).
Yield pipeline("bad").unwrap_or(-1).
let opt = Some(7).map(|x| x * 2).and_then(|x| if x > 10 then Some(x + 1) else None).
Yield opt.is_some().
Yield opt.unwrap_or(0).
let err_v: Result<Integer, Integer> = Err(7).
let mapped_e = err_v.map(|x| x + 1).map_err(|e| e * 10).
Yield mapped_e.is_err().
Match mapped_e:
    case Ok(_) => Yield -1
    case Err(e) => Yield e
End.
"#,
            &["142", "-1", "true", "15", "true", "70"],
        ),
        (
            "sets_maps_and_text_utilities",
            r#"
Edition 2026.
Let mutable s1: Set<Integer> be Set::new().
let _a = s1.insert(30).
let _b = s1.insert(10).
Let mutable s2: Set<Integer> be collections::set_new().
let _c = s2.insert(20).
let _d = s2.insert(30).
Yield collections::union(s1, s2).to_list().
Yield collections::intersection(s1, s2).to_list().
Yield s1.remove(10).
Yield s1.len().

Let mutable m be {"beta": 2, "alpha": 1}.
Yield m.keys().
Yield m.values().
let old_a = m.remove("alpha").
Yield old_a.unwrap_or(0).
Yield m.len().
Yield json::stringify(m).

Yield text::pad_left("7", 3, "0").
Yield "7".pad_right(3, "0").
Yield "  hi  ".trim().
Yield text::lines("x\ny\r\nz").
Yield text::index_of("hello syle", "syle").unwrap_or(-1).
Yield [3, 1, 2].sort().
Yield [1, 2, 3].reverse().
"#,
            &[
                "[10, 20, 30]",
                "[30]",
                "true",
                "1",
                "[\"alpha\", \"beta\"]",
                "[1, 2]",
                "1",
                "1",
                "{\"beta\":2}",
                "007",
                "700",
                "hi",
                "[\"x\", \"y\", \"z\"]",
                "6",
                "[1, 2, 3]",
                "[3, 2, 1]",
            ],
        ),
    ];

    for (name, src, expected) in cases {
        let p = tmp.join(format!("{}.syl", name));
        fs::write(&p, src).unwrap();
        let actual = assert_all_three_backends_match(&p, &tmp, name);
        let exp: Vec<String> = expected.iter().map(|s| s.to_string()).collect();
        assert_eq!(actual, exp, "Unexpected output in `{}`", name);
    }

    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn differential_parity_runtime_trap_fails_across_all_backends() {
    let tmp = std::env::temp_dir().join("syle_diff_runtime_trap");
    let _ = fs::remove_dir_all(&tmp);
    fs::create_dir_all(&tmp).unwrap();

    let p = tmp.join("trap.syl");
    fs::write(&p, "Edition 2026.\nAssert 1 == 2.\n").unwrap();

    let vm_out = Command::new(syle_bin())
        .args(["run", p.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(!vm_out.status.success(), "Expected VM assert failure");

    let exe_path = tmp.join(if cfg!(windows) { "trap.exe" } else { "trap" });
    let nb = Command::new(syle_bin())
        .args(["build", p.to_str().unwrap(), "--target", "native", "-o", exe_path.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(nb.status.success());
    let n_run = Command::new(&exe_path).output().unwrap();
    assert!(!n_run.status.success(), "Expected native binary assert trap");

    let wasm_path = tmp.join("trap.wasm");
    let wb = Command::new(syle_bin())
        .args(["build", p.to_str().unwrap(), "--target", "wasm", "-o", wasm_path.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(wb.status.success());
    let w_run = Command::new("node")
        .arg("-e")
        .arg("const fs=require('fs');const b=fs.readFileSync(process.argv[1]);let m;WebAssembly.instantiate(b,{env:{syle_yield_i64:()=>{},syle_yield_f64:()=>{},syle_yield_bool:()=>{},syle_yield_str:()=>{}}}).then(r=>{m=r.instance.exports.memory;r.instance.exports._start();}).catch(()=>process.exit(1));")
        .arg(&wasm_path)
        .output()
        .unwrap();
    assert!(!w_run.status.success(), "Expected WASM assert trap in Node");

    let _ = fs::remove_dir_all(&tmp);
}
