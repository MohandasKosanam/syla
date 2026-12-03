//! Differential & structural conformance tests for the portable ISO C99 backend
//! (`syle build --target c`, `syle build --target native-c`, `syle emit c`).

use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

use syle_codegen::c99;

fn syle_bin() -> &'static str {
    env!("CARGO_BIN_EXE_syle")
}

fn unique_temp_dir(prefix: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!("{}_{}_{}", prefix, std::process::id(), nanos));
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

#[test]
fn c99_backend_emits_valid_c99_for_core_features_and_matches_vm_when_cc_present() {
    let dir = unique_temp_dir("syle_c99_test");
    let prog = dir.join("c99_showcase.syla");
    let src = r#"Edition 2026.

Define record Point with
    x: Integer,
    y: Integer
End.

Define choice Outcome with
    Value(Integer),
    Empty
End.

Define function safe_div(a: Integer, b: Integer) returning Result<Integer, String>:
    If b == 0 then:
        Return Err("divide by zero").
    End.
    Return Ok(a / b).
End.

Define function compute_ratio(a: Integer, b: Integer) returning Result<Integer, String>:
    Let q be safe_div(a, b)?.
    Return Ok(q * 2).
End.

Let p be Point { x: 10, y: 32 }.
Let sum be p.x + p.y.
Yield sum.

Let ratio_f be 3.5 * 2.0.
Yield ratio_f.

Let flag be sum == 42 and ratio_f > 6.0.
Yield flag.

Let msg be "C99-" + to_string(sum).
Yield msg.

Let mutable xs be [1, 2, 3].
xs.push(4).
Let mutable acc be 0.
For each n in xs do:
    Set acc to acc + n.
End.
Yield acc.

Let o be Outcome::Value(99).
Match o:
    case Outcome::Value(v) => Yield v.
    case Outcome::Empty => Yield 0.
End.

Match compute_ratio(20, 4):
    case Ok(v) => Yield v.
    case Err(e) => Yield e.
End.

Match compute_ratio(20, 0):
    case Ok(v) => Yield v.
    case Err(e) => Yield e.
End.
"#;
    fs::write(&prog, src).expect("write c99_showcase.syla");

    // 1. VM reference run
    let vm_out = Command::new(syle_bin())
        .args(["run", &prog.to_string_lossy()])
        .output()
        .expect("run VM");
    assert!(
        vm_out.status.success(),
        "VM failed: {}",
        String::from_utf8_lossy(&vm_out.stderr)
    );
    let vm_stdout = String::from_utf8_lossy(&vm_out.stdout)
        .replace("\r\n", "\n")
        .trim()
        .to_string();
    assert_eq!(vm_stdout, "42\n7.0\ntrue\nC99-42\n10\n99\n10\ndivide by zero");

    // 2. Emit C99 source via `syle build --target c` and `syle emit c`
    let c_out_path = dir.join("c99_showcase.c");
    let build_c = Command::new(syle_bin())
        .args([
            "build",
            &prog.to_string_lossy(),
            "--target",
            "c",
            "-o",
            &c_out_path.to_string_lossy(),
        ])
        .output()
        .expect("build --target c");
    assert!(
        build_c.status.success(),
        "build --target c failed: {}",
        String::from_utf8_lossy(&build_c.stderr)
    );
    let c_code = fs::read_to_string(&c_out_path).expect("read generated C99");

    // Validate generated C99 structural invariants
    assert!(c_code.contains("#include <stdint.h>"));
    assert!(c_code.contains("#include <stdbool.h>"));
    assert!(c_code.contains("static SyleVal syle_dispatch("));
    assert!(c_code.contains("syle_new_record(\"Point\")"));
    assert!(c_code.contains("syle_new_variant(\"Outcome\", \"Value\""));
    assert!(c_code.contains("syle_new_list("));
    assert!(c_code.contains("int main(void)"));

    let emit_c = Command::new(syle_bin())
        .args(["emit", "c", &prog.to_string_lossy()])
        .output()
        .expect("emit c");
    assert!(emit_c.status.success());
    assert_eq!(
        String::from_utf8_lossy(&emit_c.stdout).replace("\r\n", "\n"),
        c_code.replace("\r\n", "\n")
    );

    // 3. Differential native-c execution if a C99 compiler (`cc`/`clang`/`gcc`/`cl`) is installed
    if let Some(_cc) = c99::find_c_compiler() {
        let exe_path = dir.join(if cfg!(windows) {
            "c99_app.exe"
        } else {
            "c99_app"
        });
        let nat_c = Command::new(syle_bin())
            .args([
                "build",
                &prog.to_string_lossy(),
                "--target",
                "native-c",
                "-o",
                &exe_path.to_string_lossy(),
            ])
            .output()
            .expect("build --target native-c");
        assert!(
            nat_c.status.success(),
            "`syle build --target native-c` failed: {}",
            String::from_utf8_lossy(&nat_c.stderr)
        );
        let run_nat = Command::new(&exe_path).output().expect("run c99 binary");
        assert!(run_nat.status.success());
        let nat_stdout = String::from_utf8_lossy(&run_nat.stdout)
            .replace("\r\n", "\n")
            .trim()
            .to_string();
        assert_eq!(nat_stdout, vm_stdout, "C99 native vs VM parity mismatch");
    } else if std::env::var("SYLE_REQUIRE_CC").as_deref() == Ok("1") {
        panic!("SYLE_REQUIRE_CC=1 is set but no C compiler (`cc`/`clang`/`gcc`/`cl`) was found on PATH");
    } else {
        eprintln!(
            "SKIPPED live C99 runtime differential execution: no C compiler found on PATH (`--target c` structure verified only)"
        );
    }

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn c99_backend_executes_traits_combinators_tuples_and_paths_matching_vm() {
    let dir = unique_temp_dir("syle_c99_adv");
    let prog = dir.join("c99_adv.syla");
    let src = r#"Edition 2026.

trait Summary {
    fn summarize(self) -> Text.
}

Define record Item with
    label: Text,
    weight: Integer
End.

impl Summary for Item {
    fn summarize(self) -> Text {
        return self.label.
    }
}

fn identity<T>(x: T) -> T {
    return x.
}

Let items be [Item { label: "alpha", weight: 3 }, Item { label: "beta", weight: 7 }].
Yield identity(items[1].summarize()).

Let nums be [1, 2, 3, 4].
Let mapped be nums.map(|x| x * 10).
Let filtered be mapped.filter(|x| x >= 20).
Let total be filtered.fold(0, |acc, x| acc + x).
Yield total.

Let found be nums.find(|x| x > 2).
Yield match found {
    Some(v) => v,
    None => -1,
}.

Let pairs be ["a", "b"].enumerate().
Yield pairs[1].1.

Let zipped be [10, 20].zip([1, 2]).
Yield zipped[0].0 + zipped[1].1.

Yield match text::split_once("key=value", "=") {
    Some(kv) => kv.0 + ":" + kv.1,
    None => "none",
}.

Yield path::join("workspace/sub", "file.syla").
"#;
    fs::write(&prog, src).expect("write adv program");

    let vm = Command::new(syle_bin())
        .args(["run", &prog.to_string_lossy()])
        .output()
        .expect("run vm adv");
    assert!(
        vm.status.success(),
        "VM adv run failed: {}",
        String::from_utf8_lossy(&vm.stderr)
    );
    let vm_stdout = String::from_utf8_lossy(&vm.stdout)
        .replace("\r\n", "\n")
        .trim()
        .to_string();
    assert_eq!(
        vm_stdout,
        "beta\n90\n3\nb\n12\nkey:value\nworkspace/sub/file.syla"
    );

    if let Some(_cc) = c99::find_c_compiler() {
        let exe_path = dir.join(if cfg!(windows) {
            "c99_adv.exe"
        } else {
            "c99_adv"
        });
        let nat_c = Command::new(syle_bin())
            .args([
                "build",
                &prog.to_string_lossy(),
                "--target",
                "native-c",
                "-o",
                &exe_path.to_string_lossy(),
            ])
            .output()
            .expect("build adv --target native-c");
        assert!(
            nat_c.status.success(),
            "`syle build --target native-c` adv failed: {}",
            String::from_utf8_lossy(&nat_c.stderr)
        );
        let run_nat = Command::new(&exe_path).output().expect("run c99 adv");
        assert!(run_nat.status.success());
        let nat_stdout = String::from_utf8_lossy(&run_nat.stdout)
            .replace("\r\n", "\n")
            .trim()
            .to_string();
        assert_eq!(nat_stdout, vm_stdout, "C99 adv native vs VM parity mismatch");
    } else if std::env::var("SYLE_REQUIRE_CC").as_deref() == Ok("1") {
        panic!("SYLE_REQUIRE_CC=1 is set but no C compiler was found");
    }

    let _ = fs::remove_dir_all(&dir);
}

/// Application-level C99 parity: the rule engine (records, loops, string
/// building) and the data pipeline (closures, maps, sorting, Unicode-correct
/// string methods) must produce exactly the VM's output through the C backend.
#[test]
fn c99_backend_executes_application_programs_with_vm_parity() {
    if c99::find_c_compiler().is_none() {
        if std::env::var("SYLE_REQUIRE_CC").as_deref() == Ok("1") {
            panic!("SYLE_REQUIRE_CC=1 is set but no C compiler was found on PATH");
        }
        eprintln!("SKIPPED live C99 application parity: no C compiler found");
        return;
    }
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..");
    let dir = unique_temp_dir("syle_c99_apps");
    for app in ["09_rule_engine.syla", "10_data_pipeline.syla"] {
        let program = root.join("examples").join("apps").join(app);
        let vm = Command::new(syle_bin())
            .args(["run", &program.to_string_lossy()])
            .output()
            .expect("run vm");
        assert!(vm.status.success(), "VM run failed for {}: {}", app, String::from_utf8_lossy(&vm.stderr));

        let exe = dir.join(format!("{}.exe", app.trim_end_matches(".syla")));
        let build = Command::new(syle_bin())
            .args([
                "build",
                &program.to_string_lossy(),
                "--target",
                "native-c",
                "-o",
                &exe.to_string_lossy(),
            ])
            .output()
            .expect("build native-c");
        assert!(
            build.status.success(),
            "native-c build failed for {}: {}",
            app,
            String::from_utf8_lossy(&build.stderr)
        );
        let native = Command::new(&exe).output().expect("run c99 binary");
        assert!(
            native.status.success(),
            "C99 run failed for {}: {}",
            app,
            String::from_utf8_lossy(&native.stderr)
        );
        assert_eq!(
            String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n").trim(),
            String::from_utf8_lossy(&vm.stdout).replace("\r\n", "\n").trim(),
            "C99 vs VM output mismatch for {}",
            app
        );
    }
    let _ = fs::remove_dir_all(&dir);
}
