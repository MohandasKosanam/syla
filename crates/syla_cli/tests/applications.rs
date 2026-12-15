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

fn app(name: &str) -> PathBuf {
    repo_root().join("examples").join("apps").join(name)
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

fn run_vm_in(file: &Path, cwd: &Path) -> Output {
    Command::new(syla_bin())
        .args(["run", file.to_str().unwrap()])
        .current_dir(cwd)
        .output()
        .expect("spawn `syla run`")
}

fn build_native(file: &Path, out: &Path) -> Output {
    Command::new(syla_bin())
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
        &app("02_invoice_discount.syla"),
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
fn concurrent_pipeline_application_qualifies() {
    // Jobs 1..3 and 4..6 are each doubled once by their assigned worker, so the
    // sorted result multiset is 2,4,6,8,10,12 regardless of thread scheduling.
    assert_app_matches(
        "concurrent_pipeline",
        &app("13_concurrent_pipeline.syla"),
        &["2,4,6,8,10,12", "6"],
    );
}

#[test]
fn parallel_analytics_application_qualifies() {
    // Sum of i^2 for i in 1..=1000 is 1000*1001*2001/6 = 333833500.
    assert_app_matches(
        "parallel_analytics",
        &app("14_parallel_analytics.syla"),
        &["333833500", "true"],
    );
}

#[test]
fn event_inventory_application_qualifies() {
    // 10 + 5 = 15, -4 = 11, shipping 20 rejected, recount 9, -3 = 6.
    assert_app_matches(
        "event_inventory",
        &app("15_event_inventory.syla"),
        &["4", "6", "widget"],
    );
}

#[test]
fn pricing_recompute_application_qualifies() {
    // 19.5*4 = 78 + 10% = 85.8; 19.5*10 = 195 + 10% = 214.5; difference 128.7.
    assert_app_matches(
        "pricing_recompute",
        &app("16_pricing_recompute.syla"),
        &["85.8", "214.5", "128.7"],
    );
}

#[test]
fn student_results_application_qualifies() {
    assert_app_matches(
        "students",
        &app("03_student_results.syla"),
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
        &app("04_csv_processing.syla"),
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
        &app("05_json_config.syla"),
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
        &app("06_inventory_multimodule.syla"),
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
        &app("07_generic_collections_lib.syla"),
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
    let source = app("08_fs_automation.syla");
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
    let mut child = Command::new(syla_bin())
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
    let source = app("01_interactive_calculator.syla");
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
    // `invoice` and `students` have all three surface forms; `text_stats` has the
    // original English/concise pair.
    let pairs: [(&str, &[&str]); 3] = [
        ("invoice", &["english", "hybrid", "concise"]),
        ("students", &["english", "hybrid", "concise"]),
        ("text_stats", &["english", "concise"]),
    ];
    for (pair, forms) in pairs {
        let english = app(&format!("dual/{}_english.syla", pair));
        let concise = app(&format!("dual/{}_concise.syla", pair));

        let ir_en = Command::new(syla_bin())
            .args(["emit", "ir", english.to_str().unwrap()])
            .output()
            .expect("emit english ir");
        assert!(ir_en.status.success());
        let vm_en = run_vm_in(&english, &dir);
        assert!(vm_en.status.success());

        for form in forms {
            let source = app(&format!("dual/{}_{}.syla", pair, form));
            let ir = Command::new(syla_bin())
                .args(["emit", "ir", source.to_str().unwrap()])
                .output()
                .expect("emit form ir");
            let vm = run_vm_in(&source, &dir);
            assert!(
                ir.status.success() && vm.status.success(),
                "`{}` {} form failed: {}",
                pair,
                form,
                String::from_utf8_lossy(&vm.stderr)
            );
            assert_eq!(
                String::from_utf8_lossy(&ir.stdout).replace("\r\n", "\n"),
                String::from_utf8_lossy(&ir_en.stdout).replace("\r\n", "\n"),
                "`{}` {} form must lower to identical IR",
                pair,
                form
            );
            assert_eq!(
                lines(&vm.stdout),
                lines(&vm_en.stdout),
                "`{}` {} form must produce identical output",
                pair,
                form
            );
        }

        let ir_con = Command::new(syla_bin())
            .args(["emit", "ir", concise.to_str().unwrap()])
            .output()
            .expect("emit concise ir");
        assert!(ir_con.status.success());

        let vm_con = run_vm_in(&concise, &dir);
        assert!(vm_con.status.success());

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
            &["words 8", "longest deterministic", "vowels 18", "lines 2"],
        ),
    ];
    let dir = work_dir("dual_expected");
    for (pair, expected) in cases {
        let english = app(&format!("dual/{}_english.syla", pair));
        let out = run_vm_in(&english, &dir);
        assert!(out.status.success());
        let expected: Vec<String> = expected.iter().map(|s| s.to_string()).collect();
        assert_eq!(lines(&out.stdout), expected, "unexpected `{}` output", pair);
    }
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn rule_engine_application_qualifies() {
    // Independent arithmetic: O-200 violates country (5) and expedited review (3);
    // O-300 violates minimum total (2) and item limit (1).
    assert_app_matches(
        "rule_engine",
        &app("09_rule_engine.syla"),
        &[
            "O-100 approve score 0 findings 0",
            "O-200 block score 8 findings 2",
            "  - approved country (5): country not on the approved list",
            "  - expedited review (3): expedited order above 100000 cents",
            "O-300 review score 3 findings 2",
            "  - minimum total (2): order below 5000 cents",
            "  - item limit (1): more than 10 items",
            "O-400 approve score 0 findings 0",
            "summary approved 2 review 1 blocked 1 exposure 240000",
        ],
    );
}

#[test]
fn data_pipeline_application_qualifies() {
    // 250 + 120 + 500 + 300 = 1170, average 292, SOFTWARE 120 + 500 = 620.
    assert_app_matches(
        "data_pipeline",
        &app("10_data_pipeline.syla"),
        &[
            "processed 4",
            "filtered 2",
            "total 1170",
            "average 292",
            "largest SOFTWARE 620",
            "top 500, 300, 250",
            "category HARDWARE 250",
            "category SOFTWARE 620",
            "category TRAVEL 300",
        ],
    );
}

#[test]
fn expense_tracker_multi_module_application_qualifies() {
    // 120000 + 43500 + 6000 + 4800 = 174300; average 43575; food 48300.
    assert_app_matches(
        "expense_tracker",
        &app("11_expense_tracker/main.syla"),
        &[
            "rejected: non-positive amount for adjustment",
            "valid 4 rejected 1",
            "total 174300 average 43575",
            "largest rent 120000",
            "category food 48300",
            "category housing 120000",
            "category utilities 6000",
        ],
    );
}

#[test]
fn sales_report_application_qualifies() {
    // 120*25=3000, 80*40=3200, 45*30=1350; total 7550; shares 39/42/17 percent.
    assert_app_matches(
        "sales_report",
        &app("12_sales_report.syla"),
        &[
            "Sales report",
            "region    units  revenue  share",
            "-------------------------------",
            "North       120     3000    39%",
            "South        80     3200    42%",
            "East         45     1350    17%",
            "-------------------------------",
            "total       245     7550   100%",
            "top South 3200",
            "best margin South 40",
        ],
    );
}

#[test]
fn bounded_pipeline_application_qualifies() {
    // Jobs 3,6,9,12,15 through capacity 2: total 45, queue empty, close idempotent.
    assert_app_matches(
        "bounded_pipeline",
        &app("17_bounded_pipeline.syla"),
        &["45|produced|consumed:5", "0", "false", "true"],
    );
}

#[test]
fn structured_parallel_application_qualifies() {
    // Sum of i^2 for i in 1..=200 = 200*201*401/6 = 2,686,700; no task outlives
    // its scope; run_limited(2) recycles a slot for a third child.
    assert_app_matches(
        "structured_parallel",
        &app("18_structured_parallel.syla"),
        &["2686700", "0", "600"],
    );
}

#[test]
fn cancellation_recovery_application_qualifies() {
    // A failing sibling cancels the scope token, which wakes the parked receiver
    // with `Cancelled`; the scope reports failure and leaves no active task.
    assert_app_matches(
        "cancellation_recovery",
        &app("19_cancellation_recovery.syla"),
        &["true", "woke:Cancelled", "0", "true"],
    );
}

#[test]
fn typed_channel_mesh_application_qualifies() {
    // SYLA-005 Phase A/P: typed channels only accept their declared element type.
    // Jobs 4, 5, 6 square to 16, 25, 36 -> 77; the batch [2, 3, 5, 7] sums to 17
    // and has 4 elements after being drained from a `Channel<List<Integer>>`.
    assert_app_matches(
        "typed_channel_mesh",
        &app("21_typed_channel_mesh.syla"),
        &[
            "77|v=4 square=16|v=5 square=25|v=6 square=36",
            "17",
            "0",
        ],
    );
}

#[test]
fn typed_event_dispatch_application_qualifies() {
    // Guard/Apply/Audit in registration order over six events: 5 accepted,
    // 1 rejected (+70 over the 100 limit), balance -20, 5 audited.
    assert_app_matches(
        "typed_event_dispatch",
        &app("20_typed_event_dispatch.syla"),
        &[
            "5",
            "1",
            "-20",
            "5",
            "ok:added|rejected:added:over-limit|ok:removed|ok:reset|ok:added|ok:removed",
        ],
    );
}
