//! M4 Cross-Backend & C99 Concurrency Verification Tests:
//! - Emitted C99 source compiles with zero warnings under MSVC `cl /W3 /WX` and gcc/clang (`-Wall -Wextra -Werror`)
//! - Genuine OS threads in C99 (mutual bounded-channel ping-pong impossible under sequential execution)
//! - Structured TaskScope::run_limited, child error propagation, and cross-thread CancellationToken waking blocked Channel & async executor

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::{SystemTime, UNIX_EPOCH};

fn syla_bin() -> &'static str {
    env!("CARGO_BIN_EXE_syla")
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
    let dir = std::env::temp_dir().join(format!("syla_m4_{}_{}_{}", tag, std::process::id(), nanos));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("create work dir");
    dir
}

fn out_lines(out: &Output) -> Vec<String> {
    String::from_utf8_lossy(&out.stdout)
        .replace("\r\n", "\n")
        .trim()
        .lines()
        .map(|l| l.to_string())
        .collect()
}

fn run_vm(prog: &Path) -> Output {
    Command::new(syla_bin()).args(["run", prog.to_str().unwrap()]).output().expect("vm")
}

fn run_native(prog: &Path, dir: &Path, name: &str) -> Output {
    let exe = dir.join(if cfg!(windows) { format!("{}_nat.exe", name) } else { format!("{}_nat", name) });
    let build = Command::new(syla_bin())
        .args(["build", prog.to_str().unwrap(), "--target", "native", "-o", exe.to_str().unwrap()])
        .output()
        .expect("build native");
    assert!(build.status.success(), "native build failed: {}", String::from_utf8_lossy(&build.stderr));
    Command::new(&exe).output().expect("run native")
}

fn run_c99(prog: &Path, dir: &Path, name: &str) -> Option<Output> {
    let exe = dir.join(if cfg!(windows) { format!("{}_c99.exe", name) } else { format!("{}_c99", name) });
    let build = Command::new(syla_bin())
        .args(["build", prog.to_str().unwrap(), "--target", "native-c", "-o", exe.to_str().unwrap()])
        .output()
        .expect("build c99");
    if build.status.success() {
        Some(Command::new(&exe).output().expect("run c99"))
    } else if std::env::var("SYLA_REQUIRE_CC").as_deref() == Ok("1") {
        panic!("SYLA_REQUIRE_CC=1 but C99 build failed:\n{}", String::from_utf8_lossy(&build.stderr));
    } else {
        let err = String::from_utf8_lossy(&build.stderr);
        assert!(err.contains("No C99 compiler found"), "unexpected C99 failure:\n{}", err);
        None
    }
}

#[test]
fn c99_emitted_source_compiles_with_zero_warnings_and_full_m4_parity() {
    let src = r#"Edition 2026.

async fn coop_step(ch: Channel<Integer>) -> Integer {
    Let a be (await ch.recv_async()).unwrap().
    await async::yield_now().
    return a + 5.
}

Let ch: Channel<Integer> be Channel::bounded(2).
Let scope_res be TaskScope::run(|scope| {
    Let t1 be scope.spawn(|| {
        ch.send(10).
        return 1.
    }).
    Let t2 be scope.spawn(|| {
        ch.send(20).
        return 2.
    }).
    return join(t1) + join(t2).
}).
Yield scope_res.unwrap().
Yield ch.recv() + ch.recv().

# Dynamic Signal + Async Future inside same emitted C99 module
Let mutable s be reactive::cell("alpha").
Let d be reactive::derive(s, |txt| txt + "!").
Yield reactive::get(d).
reactive::set(Mutably borrow s, "beta").
Yield reactive::get(d).

ch.send(37).
Yield async::block_on(coop_step(ch)).
"#;
    let dir = work_dir("w3_wx");
    let prog = dir.join("main.syla");
    fs::write(&prog, src).expect("write");
    let vm = run_vm(&prog);
    assert!(vm.status.success(), "vm failed: {}", String::from_utf8_lossy(&vm.stderr));
    let expected = vec!["3", "30", "alpha!", "beta!", "42"];
    assert_eq!(out_lines(&vm), expected);
    assert_eq!(out_lines(&run_native(&prog, &dir, "m4")), expected);
    if let Some(c99) = run_c99(&prog, &dir, "m4") {
        assert!(c99.status.success(), "c99 failed: {}", String::from_utf8_lossy(&c99.stderr));
        assert_eq!(out_lines(&c99), expected);
    }

    // Emit standalone .c file and verify zero warnings under strict host C compilers if installed.
    let c_path = dir.join("emitted.c");
    let emit = Command::new(syla_bin())
        .args(["emit", "c", prog.to_str().unwrap()])
        .output()
        .expect("emit c");
    assert!(emit.status.success(), "emit c failed: {}", String::from_utf8_lossy(&emit.stderr));
    fs::write(&c_path, &emit.stdout).expect("write emitted c");

    // Check MSVC cl /W3 /WX via vcvars64.bat (vswhere discovery) on Windows or cl on PATH
    if Command::new("cl").arg("/?").output().is_ok() {
        let obj = dir.join("strict.obj");
        let exe = dir.join("strict_msvc.exe");
        let strict = Command::new("cl")
            .args([
                "/nologo",
                "/std:c11",
                "/utf-8",
                "/W3",
                "/WX",
                &format!("/Fo:{}", obj.display()),
                c_path.to_str().unwrap(),
                &format!("/Fe:{}", exe.display()),
            ])
            .output()
            .expect("cl strict");
        assert!(
            strict.status.success(),
            "cl /W3 /WX failed:\n{}{}",
            String::from_utf8_lossy(&strict.stdout),
            String::from_utf8_lossy(&strict.stderr)
        );
        let run = Command::new(&exe).output().expect("run strict");
        assert_eq!(out_lines(&run), expected);
    } else if cfg!(windows) {
        let vswhere = PathBuf::from(r"C:\Program Files (x86)\Microsoft Visual Studio\Installer\vswhere.exe");
        if vswhere.is_file()
            && let Ok(vo) = Command::new(&vswhere)
                .args(["-latest", "-products", "*", "-property", "installationPath"])
                .output()
            && let Some(vs_root) = String::from_utf8_lossy(&vo.stdout).lines().next().map(|s| s.trim()).filter(|s| !s.is_empty())
        {
            let vcvars = PathBuf::from(vs_root).join(r"VC\Auxiliary\Build\vcvars64.bat");
            if vcvars.is_file() {
                let obj = dir.join("strict.obj");
                let exe = dir.join("strict_msvc.exe");
                let bat = dir.join("run_cl.bat");
                let bat_src = format!(
                    "@echo off\r\ncall \"{}\" >nul\r\ncl /nologo /std:c11 /utf-8 /W3 /WX /Fo:\"{}\" \"{}\" /Fe:\"{}\"\r\n",
                    vcvars.display(),
                    obj.display(),
                    c_path.display(),
                    exe.display()
                );
                fs::write(&bat, bat_src).expect("write bat");
                let strict = Command::new("cmd").args(["/C", bat.to_str().unwrap()]).output().expect("cl vcvars strict");
                assert!(
                    strict.status.success(),
                    "MSVC cl /W3 /WX failed:\n{}{}",
                    String::from_utf8_lossy(&strict.stdout),
                    String::from_utf8_lossy(&strict.stderr)
                );
                let run = Command::new(&exe).output().expect("run strict");
                assert_eq!(out_lines(&run), expected);
            }
        }
    }

    // Check gcc / clang with -std=c99 -Wall -Wextra -Werror if on PATH.
    // On Windows a bare `clang` on PATH (MinGW) cannot link without the
    // MSVC environment, and the MSVC `/W3 /WX` path above already covers
    // the strict compile there, so only run gcc/clang off Windows.
    #[cfg(not(windows))]
    for cc in ["gcc", "clang"] {
        if Command::new(cc).arg("--version").output().is_ok() {
            let exe = dir.join(format!("strict_{}", cc));
            let mut cmd = Command::new(cc);
            cmd.args([
                "-std=c99",
                "-Wall",
                "-Wextra",
                "-Werror",
                c_path.to_str().unwrap(),
                "-o",
                exe.to_str().unwrap(),
                "-lm",
            ]);
            #[cfg(not(windows))]
            cmd.arg("-lpthread");
            let strict = cmd.output().expect("gcc/clang strict");
            assert!(
                strict.status.success(),
                "{} -Wall -Wextra -Werror failed:\n{}",
                cc,
                String::from_utf8_lossy(&strict.stderr)
            );
            let run = Command::new(&exe).output().expect("run strict");
            assert_eq!(out_lines(&run), expected);
        }
    }

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn c99_genuine_os_threads_lockstep_ping_pong_and_cancellation_wakeup() {
    // Two tasks exchange 5 rounds in lockstep across two bounded(1) channels.
    // Any sequential executor (without genuine OS threads) deadlocks immediately on round 1.
    let ping_pong_src = r#"Edition 2026.
Let ping: Channel<Integer> be Channel::bounded(1).
Let pong: Channel<Integer> be Channel::bounded(1).

Let res be TaskScope::run(|scope| {
    Let a be scope.spawn(|| {
        Let mutable acc be 0.
        Let mutable round be 1.
        While round <= 5 {
            ping.send(round).
            Let reply be pong.recv().
            acc = acc + reply.
            round = round + 1.
        }
        return acc.
    }).
    Let b be scope.spawn(|| {
        Let mutable round be 1.
        While round <= 5 {
            Let req be ping.recv().
            pong.send(req * 10).
            round = round + 1.
        }
        return 1.
    }).
    return join(a) + join(b).
}).
Yield res.unwrap().

# Cross-thread cancellation wakes both blocked sync recv() and async with_cancel()
Let blocked_ch: Channel<Integer> be Channel::bounded(1).
Let sc_cancel be TaskScope::run(|scope| {
    Let waiter be scope.spawn(fn() {
        Let r be blocked_ch.recv_result().
        return match r:
            case Ok(v) => to_string(v)
            case Err(e) => e
        end.
    }).
    Let killer be scope.spawn(fn() {
        scope.cancel().
        return "cancelled_by_peer".
    }).
    Let wmsg be join(waiter).
    Let kmsg be join(killer).
    return wmsg + ":" + kmsg.
}).
Yield sc_cancel.unwrap().

# Cross-thread OS thread wakes FutureExecutor waiting on Channel::recv_async()
Let async_ch: Channel<Integer> be Channel::bounded(1).
Let outer be TaskScope::run(|scope| {
    Let sender be scope.spawn(|| {
        async_ch.send(123).
        return 1.
    }).
    Let got be async::block_on(async_ch.recv_async()).unwrap().
    Let _d be join(sender).
    return got.
}).
Yield outer.unwrap().
"#;
    let dir = work_dir("os_threads");
    let prog = dir.join("main.syla");
    fs::write(&prog, ping_pong_src).expect("write");
    // 10+20+30+40+50 = 150, +1 = 151
    let expected = vec![
        "151".to_string(),
        "Cancelled:cancelled_by_peer".to_string(),
        "123".to_string(),
    ];

    let vm = run_vm(&prog);
    assert!(vm.status.success(), "vm failed: {}", String::from_utf8_lossy(&vm.stderr));
    assert_eq!(out_lines(&vm), expected);

    let nat = run_native(&prog, &dir, "ost");
    assert!(nat.status.success(), "native failed: {}", String::from_utf8_lossy(&nat.stderr));
    assert_eq!(out_lines(&nat), expected);

    if let Some(c99) = run_c99(&prog, &dir, "ost") {
        assert!(c99.status.success(), "c99 failed: {}", String::from_utf8_lossy(&c99.stderr));
        assert_eq!(out_lines(&c99), expected);
    }

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn c99_task_scope_run_limited_and_child_error_propagation_parity() {
    let src = r#"Edition 2026.
Let r be TaskScope::run_limited(2, |scope| {
    Let gate: Channel<Integer> be Channel::bounded(1).
    Let t1 be scope.spawn(|| {
        gate.send(1).
        return 10.
    }).
    Let v1 be join(t1).
    Let _g be gate.recv().
    Let t2 be scope.spawn(|| {
        return 20.
    }).
    Let t3 be scope.spawn(|| {
        return 30.
    }).
    return v1 + join(t2) + join(t3).
}).
Yield r.unwrap().

Let fail_scope be TaskScope::run(|scope| {
    Let _t be scope.spawn(|| {
        Assert false, "child boom".
        return 0.
    }).
    return 1.
}).
Yield match fail_scope:
    case Ok(_) => "unexpected"
    case Err(e) => if e.contains("child boom") then "propagated" else e
end.
"#;
    let dir = work_dir("scope_lim");
    let prog = dir.join("main.syla");
    fs::write(&prog, src).expect("write");
    let expected = vec!["60".to_string(), "propagated".to_string()];

    let vm = run_vm(&prog);
    assert!(vm.status.success(), "vm failed: {}", String::from_utf8_lossy(&vm.stderr));
    assert_eq!(out_lines(&vm), expected);

    let nat = run_native(&prog, &dir, "lim");
    assert!(nat.status.success(), "native failed: {}", String::from_utf8_lossy(&nat.stderr));
    assert_eq!(out_lines(&nat), expected);

    if let Some(c99) = run_c99(&prog, &dir, "lim") {
        assert!(c99.status.success(), "c99 failed: {}", String::from_utf8_lossy(&c99.stderr));
        assert_eq!(out_lines(&c99), expected);
    }

    let _ = fs::remove_dir_all(&dir);
}
