//! End-to-end integration tests for Phase 4 module system improvements:
//! - Cross-module `public`/`private` visibility enforcement (`E0225`)
//! - Module alias resolution (`Use mod as alias.`, `alias::fn`, `alias::Record`, `alias::Choice::Variant`)
//! - Colliding symbol isolation across multiple modules (`mod_a::calc_score` vs `mod_b::calc_score`)
//! - Circular module import detection (`E0123`) vs valid diamond DAG imports
//! - Shared path confinement helper parity between CLI and LSP

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

use syla_diagnostics::{module_path_is_confined, rel_path_has_escape};
use syla_lsp::analysis::analyze_document;
use syla_lsp::position::path_to_uri;

fn unique_temp_dir(prefix: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!("{}_{}_{}", prefix, std::process::id(), nanos));
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

fn syla_bin() -> &'static str {
    env!("CARGO_BIN_EXE_syla")
}

fn run_vm(entry: &Path) -> Vec<String> {
    let out = Command::new(syla_bin())
        .args(["run", entry.to_str().unwrap()])
        .output()
        .expect("spawn syla run");
    assert!(
        out.status.success(),
        "syla run failed for `{}`:\nstderr: {}\nstdout: {}",
        entry.display(),
        String::from_utf8_lossy(&out.stderr),
        String::from_utf8_lossy(&out.stdout)
    );
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .map(|l| l.trim_end_matches('\r').to_string())
        .collect()
}

fn run_native(entry: &Path, work_dir: &Path, stem: &str) -> Vec<String> {
    let exe_name = if cfg!(windows) {
        format!("{}_nat.exe", stem)
    } else {
        format!("{}_nat", stem)
    };
    let exe = work_dir.join(exe_name);
    let build = Command::new(syla_bin())
        .args(["build", entry.to_str().unwrap(), "--target", "native", "-o", exe.to_str().unwrap()])
        .output()
        .expect("spawn native build");
    assert!(
        build.status.success(),
        "native build failed:\nstderr: {}",
        String::from_utf8_lossy(&build.stderr)
    );
    let exec = Command::new(&exe).output().expect("execute native binary");
    assert!(exec.status.success(), "native exec failed");
    String::from_utf8_lossy(&exec.stdout)
        .lines()
        .map(|l| l.trim_end_matches('\r').to_string())
        .collect()
}

fn run_wasm(entry: &Path, work_dir: &Path, stem: &str) -> Vec<String> {
    let wasm = work_dir.join(format!("{}.wasm", stem));
    let build = Command::new(syla_bin())
        .args(["build", entry.to_str().unwrap(), "--target", "wasm", "-o", wasm.to_str().unwrap()])
        .output()
        .expect("spawn wasm build");
    assert!(
        build.status.success(),
        "wasm build failed:\nstderr: {}",
        String::from_utf8_lossy(&build.stderr)
    );
    let runner_js = r#"
const fs = require('fs');
const bytes = fs.readFileSync(process.argv[2]);
let mem = null;
const dec = new TextDecoder('utf-8');
const env = {
  syla_yield_i64: (v) => console.log(v.toString()),
  syla_yield_f64: (v) => console.log(Object.is(v, -0) ? '0' : String(v)),
  syla_yield_bool: (v) => console.log(v ? 'true' : 'false'),
  syla_yield_str: (ptr, len) => {
    const view = new Uint8Array(mem.buffer, ptr, len);
    console.log(dec.decode(view));
  },
};
WebAssembly.instantiate(bytes, { env }).then(({ instance }) => {
  mem = instance.exports.memory;
  instance.exports._start();
});
"#;
    let runner_path = work_dir.join("run_wasm.js");
    fs::write(&runner_path, runner_js).expect("write runner");
    let node = Command::new("node")
        .args([runner_path.to_str().unwrap(), wasm.to_str().unwrap()])
        .output()
        .expect("spawn node");
    assert!(
        node.status.success(),
        "wasm node exec failed:\nstderr: {}",
        String::from_utf8_lossy(&node.stderr)
    );
    String::from_utf8_lossy(&node.stdout)
        .lines()
        .map(|l| l.trim_end_matches('\r').to_string())
        .collect()
}

#[test]
fn module_aliases_visibility_and_colliding_names_parity() {
    let dir = unique_temp_dir("syla_mod_alias_vis");

    let mod_a = r#"
Edition 2026.
Module mod_a.

private constant SECRET_A as 100.
public constant TAG_A as 11.

private fn internal_double(n: Integer) -> Integer {
    return n * 2.
}

public fn calc_score(x: Integer) -> Integer {
    return internal_double(x) + 1.
}

public record Box {
    val: Integer,
}

impl Box {
    public fn doubled(self) -> Integer {
        return internal_double(self.val).
    }
}

public choice Mode {
    Fast(Integer),
    Slow,
}
"#;
    let mod_b = r#"
Edition 2026.
Module mod_b.

public constant TAG_B as 22.

Define private function secret_offset() returning Integer:
    Return 5.
End.

Define public function calc_score(x: Integer) returning Integer:
    Return x + secret_offset().
End.

Define public record Box with
    val: Integer
End.

Implement Box with
    public fn doubled(self) -> Integer {
        return self.val * 3.
    }
End.
"#;
    let main_src = r#"
Edition 2026.
Use module mod_a as a.
Use module mod_b as b.

Let ba be a::Box { val: 7 }.
Let bb be b::Box { val: 7 }.
Let ma be a::Mode::Fast(9).
Let ma_val be match ma {
    a::Mode::Fast(v) => v,
    a::Mode::Slow => 0,
}.
Yield a::calc_score(10).
Yield b::calc_score(10).
Yield ba.doubled().
Yield bb.doubled().
Yield a::TAG_A + b::TAG_B.
Yield ma_val.
"#;

    fs::write(dir.join("mod_a.syla"), mod_a).expect("write mod_a");
    fs::write(dir.join("mod_b.syla"), mod_b).expect("write mod_b");
    let main_path = dir.join("main.syla");
    fs::write(&main_path, main_src).expect("write main");

    let expected = vec![
        "21".to_string(),
        "15".to_string(),
        "14".to_string(),
        "21".to_string(),
        "33".to_string(),
        "9".to_string(),
    ];
    let vm_out = run_vm(&main_path);
    assert_eq!(vm_out, expected, "VM output mismatch");
    let nat_out = run_native(&main_path, &dir, "mod_parity");
    assert_eq!(nat_out, expected, "Native output mismatch");
    let wasm_out = run_wasm(&main_path, &dir, "mod_parity");
    assert_eq!(wasm_out, expected, "WASM output mismatch");

    // Verify LSP sees zero errors on valid cross-module alias usage
    let analysis = analyze_document(
        &path_to_uri(&main_path),
        main_src,
        &HashMap::new(),
        std::slice::from_ref(&dir),
    );
    assert!(
        analysis.diagnostics.is_empty(),
        "Unexpected LSP diagnostics: {:?}",
        analysis.diagnostics
    );

    // Verify private item access fails deterministically with E0225 in CLI & LSP
    let illegal_src = r#"
Edition 2026.
Use module mod_a as a.
Yield a::internal_double(5).
"#;
    let illegal_path = dir.join("illegal.syla");
    fs::write(&illegal_path, illegal_src).expect("write illegal");
    let check_out = Command::new(syla_bin())
        .args(["check", illegal_path.to_str().unwrap(), "--diagnostic-format", "json"])
        .output()
        .expect("run syla check");
    assert!(!check_out.status.success());
    let stdout_s = String::from_utf8_lossy(&check_out.stdout);
    assert!(
        stdout_s.contains("\"code\":\"E0225\""),
        "Expected E0225 on private function call via alias, got:\n{}",
        stdout_s
    );
    let lsp_illegal = analyze_document(
        &path_to_uri(&illegal_path),
        illegal_src,
        &HashMap::new(),
        std::slice::from_ref(&dir),
    );
    assert!(
        lsp_illegal.diagnostics.iter().any(|d| d.code == "E0225"),
        "LSP expected E0225, got {:?}",
        lsp_illegal.diagnostics
    );

    // Private constant access unqualified also fails with E0225
    let illegal_const = r#"
Edition 2026.
Use module mod_a.
Yield SECRET_A.
"#;
    let illegal_const_path = dir.join("illegal_const.syla");
    fs::write(&illegal_const_path, illegal_const).expect("write illegal_const");
    let check_const = Command::new(syla_bin())
        .args(["check", illegal_const_path.to_str().unwrap(), "--diagnostic-format", "json"])
        .output()
        .expect("check illegal_const");
    assert!(!check_const.status.success());
    assert!(
        String::from_utf8_lossy(&check_const.stdout).contains("\"code\":\"E0225\""),
        "Expected E0225 on private constant"
    );

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn circular_imports_report_e0123_while_diamonds_succeed() {
    let dir = unique_temp_dir("syla_mod_cycles");

    // 1. Direct & indirect import cycle: main -> cyc_a -> cyc_b -> cyc_a
    fs::write(
        dir.join("cyc_a.syla"),
        "Edition 2026.\nUse module cyc_b.\nfn fa() -> Integer { return 1. }\n",
    )
    .expect("write cyc_a");
    fs::write(
        dir.join("cyc_b.syla"),
        "Edition 2026.\nUse module cyc_a.\nfn fb() -> Integer { return 2. }\n",
    )
    .expect("write cyc_b");
    let cyc_main = dir.join("cyc_main.syla");
    let cyc_main_src = "Edition 2026.\nUse module cyc_a.\nYield fa().\n";
    fs::write(&cyc_main, cyc_main_src).expect("write cyc_main");

    let cyc_check = Command::new(syla_bin())
        .args(["check", cyc_main.to_str().unwrap(), "--diagnostic-format", "json"])
        .output()
        .expect("check cycle");
    assert!(!cyc_check.status.success());
    let json = String::from_utf8_lossy(&cyc_check.stdout);
    assert!(
        json.contains("\"code\":\"E0123\""),
        "CLI expected E0123 for import cycle, got:\n{}",
        json
    );

    let lsp_cyc = analyze_document(
        &path_to_uri(&cyc_main),
        cyc_main_src,
        &HashMap::new(),
        std::slice::from_ref(&dir),
    );
    assert!(
        lsp_cyc.diagnostics.iter().any(|d| d.code == "E0123"),
        "LSP expected E0123 for import cycle, got {:?}",
        lsp_cyc.diagnostics
    );

    // 2. Diamond import DAG: main -> (left, right), both -> shared
    fs::write(
        dir.join("shared.syla"),
        "Edition 2026.\nModule shared.\npublic fn base_val() -> Integer { return 100. }\n",
    )
    .expect("write shared");
    fs::write(
        dir.join("left.syla"),
        "Edition 2026.\nModule left.\nUse module shared.\npublic fn from_left() -> Integer { return base_val() + 1. }\n",
    )
    .expect("write left");
    fs::write(
        dir.join("right.syla"),
        "Edition 2026.\nModule right.\nUse module shared.\npublic fn from_right() -> Integer { return shared::base_val() + 2. }\n",
    )
    .expect("write right");
    let diamond_main = dir.join("diamond.syla");
    fs::write(
        &diamond_main,
        "Edition 2026.\nUse module left as l.\nUse module right as r.\nYield l::from_left() + r::from_right().\n",
    )
    .expect("write diamond");

    let vm_out = run_vm(&diamond_main);
    assert_eq!(vm_out, vec!["203".to_string()]);

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn shared_diagnostics_confinement_helpers_enforce_root_boundaries() {
    let dir = unique_temp_dir("syla_confinement");
    let inside_dir = dir.join("proj");
    let outside_dir = dir.join("outside");
    fs::create_dir_all(&inside_dir).expect("mkdir inside");
    fs::create_dir_all(&outside_dir).expect("mkdir outside");
    let inside_file = inside_dir.join("ok.syla");
    let outside_file = outside_dir.join("secret.syla");
    fs::write(&inside_file, "Edition 2026.\nYield 1.\n").expect("write ok");
    fs::write(&outside_file, "Edition 2026.\nYield 2.\n").expect("write secret");

    assert!(rel_path_has_escape(Path::new("../secret.syla")));
    assert!(rel_path_has_escape(Path::new("/abs/path.syla")));
    assert!(!rel_path_has_escape(Path::new("sub/mod.syla")));

    assert!(module_path_is_confined(&inside_file, &[&inside_dir]));
    assert!(!module_path_is_confined(&outside_file, &[&inside_dir]));

    let _ = fs::remove_dir_all(&dir);
}
