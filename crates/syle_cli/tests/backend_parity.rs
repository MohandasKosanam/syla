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
    let source = fs::read_to_string(file).unwrap_or_default();
    let mut args = vec![
        "build".to_string(),
        file.to_str().unwrap().to_string(),
        "--target".to_string(),
        "wasm".to_string(),
        "-o".to_string(),
        wasm_path.to_str().unwrap().to_string(),
    ];
    // Concurrent programs require the explicit deterministic profile on WASM;
    // the sequential corpus is built without it.
    if source.contains("spawn") || source.contains("Channel::new") {
        args.push("--execution-profile".to_string());
        args.push("single-threaded".to_string());
    }
    let build = Command::new(syle_bin())
        .args(&args)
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
        "examples/01_four_styles.syla",
        "examples/02_control_flow_and_functions.syla",
        "examples/03_types_records_choices.syla",
        "examples/04_ownership_and_borrowing.syla",
        "examples/05_concurrency_channels.syla",
        "examples/06_capabilities_and_fs_json.syla",
        "examples/07_grammar_extensions.syla",
        "examples/08_self_hosting_mini_eval.syla",
        "examples/09_modular_import.syla",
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
        (
            "traits_bounded_generics_and_choice_methods",
            r#"
Edition 2026.

trait Printable {
    fn label(self) -> String.
    fn badge(self) -> String {
        return "[" + self.label() + "]".
    }
}

Define record Item<T> with
    tag: String,
    value: T
End.

impl Item {
    fn get(self) -> T {
        return self.value.
    }
}

impl Printable for Item {
    fn label(self) -> String {
        return self.tag.
    }
}

Define choice State with
    Ready(Integer),
    Failed(String)
End.

impl Printable for State {
    fn label(self) -> String {
        return match self {
            Ready(n) => "ready:" + to_string(n),
            Failed(e) => "err:" + e,
        }.
    }
}

fn render<T: Printable>(v: T) -> String {
    return v.badge().
}

Let boxed be Item { tag: "alpha", value: 99 }.
Let st be State::Ready(7).
Yield boxed.get().
Yield render(boxed).
Yield render(st).
"#,
            &["99", "[alpha]", "[ready:7]"],
        ),
        (
            "destructuring_guards_combinators_and_path",
            r#"
Edition 2026.

Let (x, y) be (10, 20).
Yield x + y.

Define record Pt with x: Integer, y: Integer End.
Let Pt { x: px, y: py } be Pt { x: 4, y: 9 }.
Yield px * 10 + py.

let gres = match Some(12) {
    Some(v) if v < 10 => {
        let s = v + 1.
        s
    }
    Some(v) if v >= 10 => {
        let t = v * 2.
        t + 1
    }
    _ => 0
}.
Yield gres.

let xs = [10, 20, 30, 40].
Yield xs.get(1).unwrap_or(-1).
Yield xs.get(9).unwrap_or(-1).
Yield xs.first().unwrap_or(-1).
Yield xs.last().unwrap_or(-1).
Yield xs.slice(1, 3).
Yield xs.fold(100, |acc, v| acc + v).
Yield xs.any(|v| v > 35).
Yield xs.all(|v| v > 15).
Yield xs.find(|v| v == 30).unwrap_or(-1).

Let mutable enum_sum be 0.
For each (i, v) in xs.enumerate() do:
    enum_sum += i * v.
End.
Yield enum_sum.

let zipped = [1, 2].zip(["a", "b", "c"]).
let (z0, z1) = zipped[1].
Yield to_string(z0) + ":" + z1.

Let mutable mp be {"k1": 3, "k2": 4}.
Let mutable msum be 0.
For each (k, v) in mp do:
    msum += len(k) + v.
End.
Yield msum.

Yield Some(7).ok_or("missing").context("step").expect("bad").
Yield None.ok_or("nope").context("load").err().unwrap_or("").
Yield Ok(42).ok().unwrap_or(0).

let sp = "key=value=extra".split_once("=").unwrap().
let (sp_l, sp_r) = sp.
Yield sp_l + "|" + sp_r.

Yield path::join("src/app/", "main.syla").
Yield path::basename("a/b/c.syla").
Yield path::dirname("a/b/c.syla").
Yield path::extension("a/b/c.syla").unwrap_or("none").
Yield path::extension(".hidden").unwrap_or("none").
Yield path::normalize("a/./b/../c/file.syla").
Yield path::normalize("/a/b/../../..").
"#,
            &[
                "30",
                "49",
                "25",
                "20",
                "-1",
                "10",
                "40",
                "[20, 30]",
                "200",
                "true",
                "false",
                "30",
                "200",
                "2:b",
                "11",
                "7",
                "load: nope",
                "42",
                "key|value=extra",
                "src/app/main.syla",
                "c.syla",
                "a/b",
                "syla",
                "none",
                "a/c/file.syla",
                "/",
            ],
        ),
    ];

    for (name, src, expected) in cases {
        let p = tmp.join(format!("{}.syla", name));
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

    let p = tmp.join("trap.syla");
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

#[test]
fn differential_parity_numeric_semantics_and_division_by_zero() {
    let tmp = std::env::temp_dir().join(format!("syle_diff_numeric_{}", std::process::id()));
    let _ = fs::remove_dir_all(&tmp);
    fs::create_dir_all(&tmp).unwrap();

    let num_file = tmp.join("numeric.syla");
    let src = r#"Edition 2026.
Yield -7 / 2.
Yield -7 % 2.
Yield 7 / -2.
Yield 7 % -2.
Yield 2 + 3 * 4.
Yield 2 ** 3 ** 2.
Yield to_int("  -42  ").
Yield match parse_int("  123\t\n") { Ok(n) => n, Err(_) => -1 }.
Yield match text::parse_int(" +77 ") { Ok(n) => n, Err(_) => -1 }.
Yield match text::parse_int("abc") { Ok(n) => n, Err(_) => -999 }.
"#;
    fs::write(&num_file, src).unwrap();

    let actual = assert_all_three_backends_match(&num_file, &tmp, "numeric");
    assert_eq!(
        actual,
        vec!["-3", "-1", "-3", "1", "14", "512", "-42", "123", "77", "-999"]
    );

    // Divide-by-zero trap must fail cleanly across VM, Native, and WASM
    let div0_file = tmp.join("div0.syla");
    fs::write(&div0_file, "Edition 2026.\nLet z be 0.\nYield 10 / z.\n").unwrap();

    let vm_div0 = Command::new(syle_bin())
        .args(["run", div0_file.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(!vm_div0.status.success(), "Expected VM div-by-zero error");

    let nat_div0_exe = tmp.join(if cfg!(windows) { "div0.exe" } else { "div0" });
    let nb = Command::new(syle_bin())
        .args(["build", div0_file.to_str().unwrap(), "--target", "native", "-o", nat_div0_exe.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(nb.status.success());
    let n_div0 = Command::new(&nat_div0_exe).output().unwrap();
    assert!(!n_div0.status.success(), "Expected Native div-by-zero error");

    let wasm_div0 = tmp.join("div0.wasm");
    let wb = Command::new(syle_bin())
        .args(["build", div0_file.to_str().unwrap(), "--target", "wasm", "-o", wasm_div0.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(wb.status.success());
    let w_div0 = Command::new("node")
        .arg("-e")
        .arg("const fs=require('fs');const b=fs.readFileSync(process.argv[1]);let m;WebAssembly.instantiate(b,{env:{syle_yield_i64:()=>{},syle_yield_f64:()=>{},syle_yield_bool:()=>{},syle_yield_str:()=>{}}}).then(r=>{m=r.instance.exports.memory;r.instance.exports._start();}).catch(()=>process.exit(1));")
        .arg(&wasm_div0)
        .output()
        .unwrap();
    assert!(!w_div0.status.success(), "Expected WASM div-by-zero trap in Node");

    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn differential_parity_explicit_console_read_line_and_parse_int() {
    use std::io::Write;
    use std::process::Stdio;

    let tmp = std::env::temp_dir().join(format!("syle_diff_readline_{}", std::process::id()));
    let _ = fs::remove_dir_all(&tmp);
    fs::create_dir_all(&tmp).unwrap();

    let prog = tmp.join("even_odd.syla");
    let src = r#"Edition 2026.
Require capability Console.
Use module std::sys.
Use module std::text.

Let raw be sys::read_line("Number: ").
Match text::parse_int(raw):
    case Ok(n) => Yield if n % 2 == 0 then "Even" else "Odd".
    case Err(msg) => Yield "Invalid: " + msg.
End.
"#;
    fs::write(&prog, src).unwrap();

    // Native binary + WASM binary
    let nat_exe = tmp.join(if cfg!(windows) { "even_odd.exe" } else { "even_odd" });
    let nb = Command::new(syle_bin())
        .args(["build", prog.to_str().unwrap(), "--target", "native", "-o", nat_exe.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(nb.status.success(), "{}", String::from_utf8_lossy(&nb.stderr));

    let wasm_path = tmp.join("even_odd.wasm");
    let wb = Command::new(syle_bin())
        .args(["build", prog.to_str().unwrap(), "--target", "wasm", "-o", wasm_path.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(wb.status.success(), "{}", String::from_utf8_lossy(&wb.stderr));

    // Also verify C99 source contains sys::read_line and text::parse_int handlers
    let c_out = Command::new(syle_bin())
        .args(["emit", "c", prog.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(c_out.status.success());
    let c_src = String::from_utf8_lossy(&c_out.stdout);
    assert!(c_src.contains("sys::read_line") && c_src.contains("text::parse_int"));

    let host_js = r#"
const fs = require('fs');
const bin = fs.readFileSync(process.argv[1]);
const inputVal = process.argv[2];
let mem;
const enc = new TextEncoder();
const fmtF64 = v => Number.isInteger(v) ? v.toFixed(1) : String(v);
WebAssembly.instantiate(bin, {
  env: {
    syle_yield_i64: v => console.log(v.toString()),
    syle_yield_f64: v => console.log(fmtF64(v)),
    syle_yield_bool: v => console.log(v !== 0 ? 'true' : 'false'),
    syle_yield_str: (p, l) => console.log(Buffer.from(mem.buffer, p, l).toString('utf8')),
    syle_read_line: (pp, pl, op, oc) => {
      const b = enc.encode(inputVal);
      const n = Math.min(b.length, oc);
      new Uint8Array(mem.buffer, op, oc).set(b.subarray(0, n));
      return n;
    },
  }
}).then(res => {
  mem = res.instance.exports.memory;
  res.instance.exports._start();
}).catch(err => {
  console.error(err);
  process.exit(1);
});
"#;

    for (stdin_line, expected_line) in [("42", "Even"), (" 7 ", "Odd")] {
        // VM
        let mut vm_child = Command::new(syle_bin())
            .args(["run", prog.to_str().unwrap()])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        vm_child
            .stdin
            .as_mut()
            .unwrap()
            .write_all(format!("{}\n", stdin_line).as_bytes())
            .unwrap();
        let vm_out = vm_child.wait_with_output().unwrap();
        assert!(vm_out.status.success());
        let vm_s = String::from_utf8_lossy(&vm_out.stdout);
        assert!(
            vm_s.lines().any(|l| l.trim().ends_with(expected_line)),
            "VM expected `{}` in `{}`",
            expected_line,
            vm_s
        );

        // Native
        let mut nat_child = Command::new(&nat_exe)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        nat_child
            .stdin
            .as_mut()
            .unwrap()
            .write_all(format!("{}\n", stdin_line).as_bytes())
            .unwrap();
        let nat_out = nat_child.wait_with_output().unwrap();
        assert!(nat_out.status.success());
        let nat_s = String::from_utf8_lossy(&nat_out.stdout);
        assert!(
            nat_s.lines().any(|l| l.trim().ends_with(expected_line)),
            "Native expected `{}` in `{}`",
            expected_line,
            nat_s
        );

        // WASM in Node
        let wasm_out = Command::new("node")
            .arg("-e")
            .arg(host_js)
            .arg(&wasm_path)
            .arg(stdin_line)
            .output()
            .unwrap();
        assert!(wasm_out.status.success(), "{}", String::from_utf8_lossy(&wasm_out.stderr));
        assert_eq!(normalize_lines(&wasm_out.stdout), vec![expected_line]);
    }

    let _ = fs::remove_dir_all(&tmp);
}
