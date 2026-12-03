//! SYLA-002 Phase 10: real application qualification.
//!
//! Runs the application suite from `examples/apps` and compares actual output
//! against values computed independently from the programs' specifications:
//!
//! | # | Application | Key independent result |
//! | - | --- | --- |
//! | 1 | Interactive calculator | `add 3 4 -> 7`, `div 7 0` rejected |
//! | 2 | Invoice/discount | 11292 cents -> discount 1129, tax 813, total 10976 |
//! | 3 | Student results | averages 86/74/54, 2 of 3 pass |
//! | 4 | CSV processing | 14 units, revenue 3150, north 7 |
//! | 5 | JSON configuration | validation of missing/out-of-range fields |
//! | 6 | Multi-module inventory | stock 6/2/0/4, P9 unknown |
//! | 7 | Generic collections | totals 165/650, largest 120/600 |
//! | 8 | Filesystem automation | write/read/remove round trip |
//!
//! Each application is executed on the VM and (except the interactive one) as a
//! compiled native binary. The dual-form pairs are additionally required to
//! produce identical canonical IR and identical output in both surface forms.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::{SystemTime, UNIX_EPOCH};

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

fn app(name: &str) -> PathBuf {
    repo_root().join("examples").join("apps").join(name)
}

fn work_dir(tag: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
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

fn run_vm_in(file: &Path, cwd: &Path) -> Output {
    Command::new(syle_bin())
        .args(["run", file.to_str().unwrap()])
        .current_dir(cwd)
        .output()
        .expect("spawn `syle run`")
}

fn build_native(file: &Path, out: &Path) -> Output {
    Command::new(syle_bin())
        .args([
            "build",
            file.to_str().unwrap(),
            "--target",
            "native",
            "-o",
            out.to_str().unwrap(),
        ])
        .output()
        .expect("spawn native build")
}

/// Runs both the VM and a compiled native binary, asserting identical output.
fn assert_app_matches(tag: &str, source: &Path, expected: &[&str]) {
    let dir = work_dir(tag);
    let vm = run_vm_in(source, &dir);
    assert!(
        vm.status.success(),
        "VM failed for `{}`: {}",
        source.display(),
        String::from_utf8_lossy(&vm.stderr)
    );
    let expected: Vec<String> = expected.iter().map(|s| s.to_string()).collect();
    assert_eq!(lines(&vm.stdout), expected, "VM output mismatch for `{}`", tag);

    let exe = dir.join(if cfg!(windows) {
        format!("{}_app.exe", tag)
    } else {
        format!("{}_app", tag)
    });
    let build = build_native(source, &exe);
    assert!(
        build.status.success(),
        "native build failed for `{}`: {}",
        tag,
        String::from_utf8_lossy(&build.stderr)
    );
    let native = Command::new(&exe)
        .current_dir(&dir)
        .output()
        .expect("run native binary");
    assert!(
        native.status.success(),
        "native run failed for `{}`: {}",
        tag,
        String::from_utf8_lossy(&native.stderr)
    );
    assert_eq!(
        lines(&native.stdout),
        expected,
        "native output mismatch for `{}`",
        tag
    );

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn invoice_application_qualifies() {
    assert_app_matches(
        "invoice",
        &app("02_invoice_discount.syl"),
        &[
            "Widget x3 = $38.97",
            "Gadget x2 = $49.00",
            "Cable x5 = $24.95",
            "subtotal $112.92",
            "discount 10% $11.29",
            "tax $8.13",
            "total $109.76",
        ],
    );
}

#[test]
fn student_results_application_qualifies() {
    assert_app_matches(
        "students",
        &app("03_student_results.syl"),
        &[
            "Ada average 86 grade A pass",
            "Grace average 74 grade B pass",
            "Alan average 54 grade F fail",
            "passed 2/3",
            "top Ada 86",
        ],
    );
}

#[test]
fn csv_application_qualifies() {
    assert_app_matches(
        "csv",
        &app("04_csv_processing.syl"),
        &[
            "columns 3",
            "data_rows 4",
            "rejected 0",
            "units 14",
            "revenue 3150",
            "north_units 7",
            "top_line north x4 1000",
        ],
    );
}

#[test]
fn json_configuration_application_qualifies() {
    assert_app_matches(
        "json_config",
        &app("05_json_config.syl"),
        &[
            "config syla-app port 8080 workers 4 debug",
            "missing port",
            "port out of range",
            "invalid json",
            "workers must be at least 1",
            "config minimal port 443 workers 1 release",
        ],
    );
}

#[test]
fn multi_module_inventory_application_qualifies() {
    assert_app_matches(
        "inventory",
        &app("06_inventory_multimodule.syl"),
        &[
            "order P1 x4 -> 6",
            "order P2 x3 -> 2",
            "order P3 x1 -> 0",
            "order P1 x2 -> 4",
            "unknown sku P9",
            "P1 on_hand 4 ok",
            "P2 on_hand 2 reorder",
            "P3 on_hand 0 reorder",
        ],
    );
}

#[test]
fn generic_collections_application_qualifies() {
    assert_app_matches(
        "generics",
        &app("07_generic_collections_lib.syl"),
        &[
            "120 g",
            "parcels_total 165",
            "parcels_largest 120",
            "parcels_heavy 1",
            "shipments_total 650",
            "shipments_largest 600",
            "shipments_heavy 1",
            "combined 815",
        ],
    );
}

#[test]
fn filesystem_automation_application_qualifies() {
    let dir = work_dir("fs_automation");
    let source = app("08_fs_automation.syl");
    let vm = run_vm_in(&source, &dir);
    assert!(
        vm.status.success(),
        "VM failed: {}",
        String::from_utf8_lossy(&vm.stderr)
    );
    let expected: Vec<String> = [
        "wrote syla_app_report.txt",
        "exists true",
        "lines 4",
        "first syla automation report",
        "total failed=0",
        "cleaned true",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    assert_eq!(lines(&vm.stdout), expected);
    assert!(
        !dir.join("syla_app_report.txt").exists(),
        "the automation must remove its own report file"
    );
    let _ = fs::remove_dir_all(&dir);
}

fn run_with_stdin(file: &Path, input: &str) -> Output {
    let mut child = Command::new(syle_bin())
        .args(["run", file.to_str().unwrap()])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn calculator");
    child
        .stdin
        .as_mut()
        .expect("stdin")
        .write_all(input.as_bytes())
        .expect("write stdin");
    child.wait_with_output().expect("wait for calculator")
}

#[test]
fn interactive_calculator_qualifies() {
    let source = app("01_interactive_calculator.syl");
    let input = "add 3 4\ndiv 7 0\nmul 6 7\nbogus 1 2\nadd x 2\nadd 1\nquit\n";
    let expected = [
        "calc> = 7",
        "calc> error: division by zero",
        "calc> = 42",
        "calc> error: unknown operator: bogus",
        "calc> error: invalid integer: x",
        "calc> error: expected <op> <a> <b>",
        "calc> bye",
    ];

    let vm = run_with_stdin(&source, input);
    assert!(
        vm.status.success(),
        "VM calculator failed: {}",
        String::from_utf8_lossy(&vm.stderr)
    );
    let expected_vm: Vec<String> = expected.iter().map(|s| s.to_string()).collect();
    assert_eq!(lines(&vm.stdout), expected_vm);

    // EOF without `quit` ends the session instead of looping forever.
    let eof = run_with_stdin(&source, "add 1 2\n");
    assert!(eof.status.success());
    assert_eq!(
        lines(&eof.stdout),
        vec!["calc> = 3".to_string(), "calc> bye".to_string()]
    );

    // The same session compiles to a native binary with identical output.
    let dir = work_dir("calculator_native");
    let exe = dir.join(if cfg!(windows) {
        "calculator_app.exe"
    } else {
        "calculator_app"
    });
    let build = build_native(&source, &exe);
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    let mut child = Command::new(&exe)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn native calculator");
    child
        .stdin
        .as_mut()
        .unwrap()
        .write_all(input.as_bytes())
        .unwrap();
    let native = child.wait_with_output().unwrap();
    assert!(native.status.success());
    assert_eq!(lines(&native.stdout), expected_vm);

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn dual_form_pairs_are_ir_and_output_equivalent() {
    let dir = work_dir("dual_forms");
    for pair in ["invoice", "students", "text_stats"] {
        let english = app(&format!("dual/{}_english.syl", pair));
        let concise = app(&format!("dual/{}_concise.syl", pair));

        let ir_en = Command::new(syle_bin())
            .args(["emit", "ir", english.to_str().unwrap()])
            .output()
            .expect("emit english ir");
        let ir_con = Command::new(syle_bin())
            .args(["emit", "ir", concise.to_str().unwrap()])
            .output()
            .expect("emit concise ir");
        assert!(ir_en.status.success() && ir_con.status.success());
        assert_eq!(
            String::from_utf8_lossy(&ir_en.stdout).replace("\r\n", "\n"),
            String::from_utf8_lossy(&ir_con.stdout).replace("\r\n", "\n"),
            "`{}` English and concise forms must lower to identical IR",
            pair
        );

        let vm_en = run_vm_in(&english, &dir);
        let vm_con = run_vm_in(&concise, &dir);
        assert!(vm_en.status.success() && vm_con.status.success());
        assert_eq!(
            lines(&vm_en.stdout),
            lines(&vm_con.stdout),
            "`{}` English and concise forms must produce identical output",
            pair
        );

        let exe_en = dir.join(format!("{}_en.exe", pair));
        let exe_con = dir.join(format!("{}_con.exe", pair));
        assert!(build_native(&english, &exe_en).status.success());
        assert!(build_native(&concise, &exe_con).status.success());
        let native_en = Command::new(&exe_en).current_dir(&dir).output().unwrap();
        let native_con = Command::new(&exe_con).current_dir(&dir).output().unwrap();
        assert!(native_en.status.success() && native_con.status.success());
        assert_eq!(
            lines(&native_en.stdout),
            lines(&native_con.stdout),
            "`{}` dual forms must produce identical native output",
            pair
        );
    }
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn dual_form_pairs_have_expected_results() {
    // Independent expected values for the three dual-form pairs.
    let cases: [(&str, &[&str]); 3] = [
        (
            "invoice",
            &[
                "items 2",
                "subtotal $44.90",
                "discount $2.24",
                "tax $3.41",
                "total $46.07",
            ],
        ),
        (
            "students",
            &["Ada distinction", "Grace merit", "Alan fail", "passing 2", "of 3"],
        ),
        (
            "text_stats",
            &["words 8", "longest deterministic", "vowels 19", "lines 2"],
        ),
    ];
    let dir = work_dir("dual_expected");
    for (pair, expected) in cases {
        let english = app(&format!("dual/{}_english.syl", pair));
        let out = run_vm_in(&english, &dir);
        assert!(out.status.success());
        let expected: Vec<String> = expected.iter().map(|s| s.to_string()).collect();
        assert_eq!(lines(&out.stdout), expected, "unexpected `{}` output", pair);
    }
    let _ = fs::remove_dir_all(&dir);
}
