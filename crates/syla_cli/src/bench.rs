//! Comparative benchmark harness (`syla bench`).
//!
//! Measures the backends that actually execute SYLA programs today:
//! `syla_vm`, native via `rustc` (`-O0`/`-O2`), ISO C99 via the host C compiler
//! (`-O2`) and WebAssembly under Node.js.
//!
//! Two things are deliberately measured separately, because mixing them was the
//! defect recorded in `docs/reviews/SYLA-006-PERFORMANCE-BASELINE.md` §4:
//!
//! * **build time** — one measurement of producing the artifact (frontend + IR +
//!   backend/toolchain). For the VM the artifact is the optimized IR module, so
//!   its build figure is the compile only.
//! * **run time** — the mean of `N` executions of that artifact. The VM runs
//!   in-process; native/C99/WASM launch a process, so their figures include
//!   process creation. Startup is measured independently in the baseline
//!   document so it can be subtracted rather than guessed at.
//!
//! Artifact sizes are reported alongside build times. A backend that cannot run
//! a program (no host C compiler, no Node.js) is reported as `N/A` with the
//! reason, never as a zero or a fabricated number.

use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use syla_codegen::{c99, native, wasm};
use syla_opt::OptLevel;
use syla_stdlib::RuntimePolicy;
use syla_vm::execute;

use crate::pipeline::compile_file;
use crate::timing::PhaseTimings;

/// Why a backend produced no numbers.
#[derive(Debug)]
enum BackendError {
    /// The backend itself refused a construct with its documented message, for
    /// example `Unsupported builtin in C99 backend: text::split`. Recorded as
    /// `N/A` with the backend's own words.
    Limitation(String),
    /// A crash or an output mismatch: a defect, which fails the benchmark.
    Defect(String),
}

/// The C99 backend reports an unsupported builtin by trapping with this prefix.
const C99_LIMITATION_PREFIX: &str = "Unsupported builtin in C99 backend";

const WASM_NODE_RUNNER: &str = r#"
const fs = require('fs');
const bin = fs.readFileSync(process.argv[1]);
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
"#;

pub fn cmd_bench(args: &[String]) -> i32 {
    let mut target: Option<PathBuf> = None;
    let mut iterations: usize = 5;
    let mut out_file: Option<PathBuf> = None;
    let mut show_timings = false;
    // One untimed execution before the measured runs. Without it the first run
    // of a freshly written executable is dominated by OS/AV first-touch cost
    // (measured at 3-4x the steady-state time on this host), which made the
    // baseline in `SYLA-006-PERFORMANCE-BASELINE.md` incomparable to anything.
    let mut warmup: usize = 1;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--iterations" | "-n" => {
                if i + 1 >= args.len() {
                    eprintln!("Missing count after `{}`", args[i]);
                    return 1;
                }
                match args[i + 1].parse::<usize>() {
                    Ok(n) if n > 0 => iterations = n,
                    _ => {
                        eprintln!("Invalid iteration count `{}`", args[i + 1]);
                        return 1;
                    }
                }
                i += 2;
            }
            "--out" | "-o" => {
                if i + 1 >= args.len() {
                    eprintln!("Missing output path after `{}`", args[i]);
                    return 1;
                }
                out_file = Some(PathBuf::from(&args[i + 1]));
                i += 2;
            }
            "--timings" => {
                show_timings = true;
                i += 1;
            }
            "--warmup" => {
                if i + 1 >= args.len() {
                    eprintln!("Missing count after `--warmup`");
                    return 1;
                }
                match args[i + 1].parse::<usize>() {
                    Ok(n) => warmup = n,
                    Err(_) => {
                        eprintln!("Invalid warm-up count `{}`", args[i + 1]);
                        return 1;
                    }
                }
                i += 2;
            }
            "--help" | "-h" => {
                print_bench_help();
                return 0;
            }
            other => {
                target = Some(PathBuf::from(other));
                i += 1;
            }
        }
    }

    let files = match collect_bench_files(target.as_deref()) {
        Ok(f) => f,
        Err(e) => {
            eprintln!("{}", e);
            return 1;
        }
    };

    let has_node = Command::new("node")
        .arg("--version")
        .output()
        .is_ok_and(|o| o.status.success());
    let has_cc = c99::find_c_compiler().is_some();
    let temp_dir = std::env::temp_dir().join(format!(
        "syla_bench_{}_{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    ));
    if let Err(e) = fs::create_dir_all(&temp_dir) {
        eprintln!("Failed to create benchmark temp dir: {}", e);
        return 1;
    }

    let mut rows: Vec<BenchRow> = Vec::new();
    for file in files {
        match run_single_benchmark(&file, &temp_dir, iterations, warmup, has_node, has_cc) {
            Ok(row) => rows.push(row),
            Err(e) => {
                let _ = fs::remove_dir_all(&temp_dir);
                eprintln!("Benchmark failed for `{}`: {}", file.display(), e);
                return 1;
            }
        }
    }
    let _ = fs::remove_dir_all(&temp_dir);

    if show_timings {
        for row in &rows {
            eprintln!("[timings] {}", row.timings.line(&row.name));
        }
    }

    let report = render_report(&rows, iterations, warmup, has_node, has_cc);
    print!("{}", report);

    if let Some(out) = out_file
        && let Err(e) = fs::write(&out, &report)
    {
        eprintln!("Failed to write benchmark report `{}`: {}", out.display(), e);
        return 1;
    }
    0
}

fn print_bench_help() {
    println!(
        "Usage: syla bench [<file_or_dir>] [--iterations N] [--warmup N] [--out <report.md>] [--timings]"
    );
    println!("  Build time and run time are measured separately; see the report header.");
}

fn collect_bench_files(target: Option<&Path>) -> Result<Vec<PathBuf>, String> {
    let resolved = target
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("benchmarks"));
    if resolved.is_file() {
        return Ok(vec![resolved]);
    }
    if resolved.is_dir() {
        let mut files: Vec<PathBuf> = fs::read_dir(&resolved)
            .map_err(|e| format!("Failed reading `{}`: {}", resolved.display(), e))?
            .filter_map(|e| e.ok().map(|d| d.path()))
            .filter(|p| syla_diagnostics::is_canonical_source_path(p))
            .collect();
        files.sort();
        if files.is_empty() {
            return Err(format!(
                "No `.syla` benchmarks found in `{}`.",
                resolved.display()
            ));
        }
        return Ok(files);
    }
    Err(format!(
        "Benchmark path `{}` does not exist.",
        resolved.display()
    ))
}

struct BenchRow {
    name: String,
    /// Mean in-process IR execution time per iteration.
    vm_run_ms: f64,
    native_o0_run_ms: f64,
    native_o2_run_ms: f64,
    c99_run_ms: Option<f64>,
    wasm_run_ms: Option<f64>,
    /// One-shot artifact build times.
    vm_build_ms: f64,
    native_o0_build_ms: f64,
    native_o2_build_ms: f64,
    c99_build_ms: Option<f64>,
    wasm_build_ms: Option<f64>,
    wasm_bytes: Option<u64>,
    c99_bytes: Option<u64>,
    native_bytes: u64,
    /// Optimized-program phase timings, for `--timings`.
    timings: PhaseTimings,
    output: String,
    /// Why a backend has no numbers. Only an explicit backend limitation (a
    /// documented `Err` from the backend) lands here; a crash or an output
    /// mismatch is a defect and fails the benchmark instead.
    notes: Vec<String>,
}

fn fsize(path: &Path) -> Option<u64> {
    fs::metadata(path).ok().map(|m| m.len())
}

fn run_single_benchmark(
    file: &Path,
    temp_dir: &Path,
    iterations: usize,
    warmup: usize,
    has_node: bool,
    has_cc: bool,
) -> Result<BenchRow, String> {
    let stem = file
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("bench")
        .to_string();
    let exe_suffix = if cfg!(windows) { ".exe" } else { "" };

    let unit_unopt = compile_file(file, OptLevel::None)?;
    let ir_unopt = unit_unopt
        .ir
        .ok_or_else(|| unit_unopt.diagnostics.render_all_human(&unit_unopt.source_map))?;

    let t = Instant::now();
    let unit_opt = compile_file(file, OptLevel::Standard)?;
    let vm_build_ms = t.elapsed().as_secs_f64() * 1000.0;
    let timings = unit_opt.timings;
    let ir_opt = unit_opt
        .ir
        .ok_or_else(|| unit_opt.diagnostics.render_all_human(&unit_opt.source_map))?;

    // 1. VM: in-process execution of the optimized IR module.
    let mut vm_out = String::new();
    let t_vm = Instant::now();
    for _ in 0..iterations {
        let mut policy = RuntimePolicy::default();
        for cap in &ir_opt.capabilities {
            policy.allowed.insert(*cap);
        }
        let res = execute(&ir_opt, policy, false)?;
        vm_out = res.yielded.join(" | ");
    }
    let vm_run_ms = t_vm.elapsed().as_secs_f64() * 1000.0 / (iterations as f64);

    // 2. Native -O0 / -O2: build once, then time process executions only.
    let exe_o0 = temp_dir.join(format!("{}_o0{}", stem, exe_suffix));
    let t = Instant::now();
    native::compile_native_binary(&ir_unopt, &exe_o0, 0)?;
    let native_o0_build_ms = t.elapsed().as_secs_f64() * 1000.0;
    let (native_o0_run_ms, o0_out) = run_process(&exe_o0, iterations, warmup, "Native -O0", None)
        .map_err(|e| match e {
            BackendError::Defect(m) | BackendError::Limitation(m) => m,
        })?;
    if o0_out != vm_out {
        return Err(format!(
            "Output parity mismatch (VM=`{}`, Native -O0=`{}`)",
            vm_out, o0_out
        ));
    }

    let exe_o2 = temp_dir.join(format!("{}_o2{}", stem, exe_suffix));
    let t = Instant::now();
    native::compile_native_binary(&ir_opt, &exe_o2, 2)?;
    let native_o2_build_ms = t.elapsed().as_secs_f64() * 1000.0;
    let (native_o2_run_ms, o2_out) = run_process(&exe_o2, iterations, warmup, "Native -O2", None)
        .map_err(|e| match e {
            BackendError::Defect(m) | BackendError::Limitation(m) => m,
        })?;
    if o2_out != vm_out {
        return Err(format!(
            "Output parity mismatch (VM=`{}`, Native -O2=`{}`)",
            vm_out, o2_out
        ));
    }
    let native_bytes = fsize(&exe_o2).unwrap_or(0);

    let mut notes = Vec::new();

    // 3. ISO C99 via the host C compiler, when one is available. A backend that
    // explicitly refuses a construct (`Unsupported builtin in C99 backend`) is a
    // recorded limitation, not a benchmark result; it is reported as `N/A` with
    // the backend's own message.
    let mut c99_build_ms = None;
    let mut c99_run_ms = None;
    let mut c99_bytes = None;
    if has_cc {
        let exe_c = temp_dir.join(format!("{}_c99{}", stem, exe_suffix));
        let t = Instant::now();
        match c99::compile_c99_binary(&ir_opt, &exe_c, 2) {
            Ok(()) => {
                c99_build_ms = Some(t.elapsed().as_secs_f64() * 1000.0);
                c99_bytes = fsize(&exe_c);
                match run_process(
                    &exe_c,
                    iterations,
                    warmup,
                    "C99 -O2",
                    Some(C99_LIMITATION_PREFIX),
                ) {
                    Ok((mean, out)) => {
                        if out != vm_out {
                            return Err(format!(
                                "Output parity mismatch (VM=`{}`, C99=`{}`)",
                                vm_out, out
                            ));
                        }
                        c99_run_ms = Some(mean);
                    }
                    Err(BackendError::Limitation(msg)) => {
                        notes.push(format!("C99 -O2: N/A ({})", msg.trim()));
                    }
                    Err(BackendError::Defect(msg)) => return Err(msg),
                }
            }
            Err(e) => notes.push(format!("C99 -O2: N/A (backend limitation: {})", e.trim())),
        }
    }

    // 4. WebAssembly under Node.js, when Node is available.
    let mut wasm_build_ms = None;
    let mut wasm_run_ms = None;
    let mut wasm_bytes = None;
    if has_node {
        let wasm_path = temp_dir.join(format!("{}.wasm", stem));
        let t = Instant::now();
        let bytes = wasm::emit_wasm_binary(&ir_opt);
        fs::write(&wasm_path, &bytes)
            .map_err(|e| format!("Failed writing `{}`: {}", wasm_path.display(), e))?;
        wasm_build_ms = Some(t.elapsed().as_secs_f64() * 1000.0);
        wasm_bytes = Some(bytes.len() as u64);
        let (mean, out) = run_wasm(&wasm_path, iterations, warmup)?;
        if out != vm_out {
            return Err(format!(
                "Output parity mismatch (VM=`{}`, WASM=`{}`)",
                vm_out, out
            ));
        }
        wasm_run_ms = Some(mean);
    }

    Ok(BenchRow {
        name: stem,
        vm_run_ms,
        native_o0_run_ms,
        native_o2_run_ms,
        c99_run_ms,
        wasm_run_ms,
        vm_build_ms,
        native_o0_build_ms,
        native_o2_build_ms,
        c99_build_ms,
        wasm_build_ms,
        wasm_bytes,
        c99_bytes,
        native_bytes,
        timings,
        output: vm_out,
        notes,
    })
}

/// Runs `exe` `iterations` times and returns the mean wall-clock milliseconds
/// together with the last run's output. A non-zero exit is a defect and fails
/// the benchmark; output comparison happens in the caller so that a mismatch is
/// reported separately from a backend limitation.
fn run_process(
    exe: &Path,
    iterations: usize,
    warmup: usize,
    label: &str,
    limitation_prefix: Option<&str>,
) -> Result<(f64, String), BackendError> {
    let mut last = String::new();
    for _ in 0..warmup {
        let out = Command::new(exe).output().map_err(|e| {
            BackendError::Defect(format!("Failed running `{}`: {}", exe.display(), e))
        })?;
        if !out.status.success() {
            let stderr = String::from_utf8_lossy(&out.stderr).to_string();
            if let Some(prefix) = limitation_prefix
                && stderr.contains(prefix)
            {
                return Err(BackendError::Limitation(stderr));
            }
            return Err(BackendError::Defect(format!("{} crashed: {}", label, stderr)));
        }
        last = normalize_stdout(&out.stdout);
    }
    let t = Instant::now();
    for _ in 0..iterations {
        let out = Command::new(exe).output().map_err(|e| {
            BackendError::Defect(format!("Failed running `{}`: {}", exe.display(), e))
        })?;
        if !out.status.success() {
            let stderr = String::from_utf8_lossy(&out.stderr).to_string();
            if let Some(prefix) = limitation_prefix
                && stderr.contains(prefix)
            {
                return Err(BackendError::Limitation(stderr));
            }
            return Err(BackendError::Defect(format!("{} crashed: {}", label, stderr)));
        }
        last = normalize_stdout(&out.stdout);
    }
    Ok((
        t.elapsed().as_secs_f64() * 1000.0 / (iterations as f64),
        last,
    ))
}

fn run_wasm(wasm_path: &Path, iterations: usize, warmup: usize) -> Result<(f64, String), String> {
    let mut last = String::new();
    for _ in 0..warmup {
        let out = Command::new("node")
            .arg("-e")
            .arg(WASM_NODE_RUNNER)
            .arg(wasm_path)
            .output()
            .map_err(|e| format!("Failed running node on WASM: {}", e))?;
        if !out.status.success() {
            return Err(format!(
                "WASM execution failed: {}",
                String::from_utf8_lossy(&out.stderr)
            ));
        }
        last = normalize_stdout(&out.stdout);
    }
    let t = Instant::now();
    for _ in 0..iterations {
        let out = Command::new("node")
            .arg("-e")
            .arg(WASM_NODE_RUNNER)
            .arg(wasm_path)
            .output()
            .map_err(|e| format!("Failed running node on WASM: {}", e))?;
        if !out.status.success() {
            return Err(format!(
                "WASM execution failed: {}",
                String::from_utf8_lossy(&out.stderr)
            ));
        }
        last = normalize_stdout(&out.stdout);
    }
    Ok((t.elapsed().as_secs_f64() * 1000.0 / (iterations as f64), last))
}

fn opt_ms(v: Option<f64>) -> String {
    v.map(|ms| format!("{:.3}", ms))
        .unwrap_or_else(|| "N/A".to_string())
}

fn opt_size(v: Option<u64>) -> String {
    v.map(|b| b.to_string()).unwrap_or_else(|| "N/A".to_string())
}

fn render_report(
    rows: &[BenchRow],
    iterations: usize,
    warmup: usize,
    has_node: bool,
    has_cc: bool,
) -> String {
    let mut report = String::new();
    let _ = writeln!(report, "# SYLA Multi-Backend Benchmark Suite\n");
    let _ = writeln!(
        report,
        "Iterations per backend: `{}` (plus `{}` untimed warm-up run(s)) | Backends: `syla_vm`, Native (`-O0`), Native (`-O2`), C99 (`-O2`), WebAssembly (`node`)\n",
        iterations, warmup
    );
    let _ = writeln!(
        report,
        "**Method.** Build time is one measurement of producing the artifact, including the \
         backend toolchain (`rustc` / host C compiler). Run time is the mean of `{}` timed \
         executions after `{}` untimed warm-up run(s); the warm-up removes first-touch cost of a \
         freshly written executable (measured at 3-4x steady state on the development host). The \
         VM executes an in-memory IR module in-process; native, C99 and WASM launch a process, so \
         their run times include process creation while the VM figure does not. Subtract the \
         startup baseline in `docs/reviews/SYLA-006-PERFORMANCE-BASELINE.md` before comparing VM \
         run time to process-based backends. Comparisons are only valid at equal `-n` and \
         `--warmup`.\n",
        iterations, warmup
    );
    if !has_cc {
        let _ = writeln!(
            report,
            "> C99 unavailable: no host C compiler found (`cc`, `clang`, `gcc`, `cl`, or `SYLA_CC`).\n"
        );
    }
    if !has_node {
        let _ = writeln!(report, "> WASM unavailable: `node` was not found on `PATH`.\n");
    }

    let _ = writeln!(report, "## Execution time (mean ms per iteration)\n");
    let _ = writeln!(
        report,
        "| Benchmark | VM | Native -O0 | Native -O2 | C99 -O2 | WASM node | Output parity |"
    );
    let _ = writeln!(report, "| --- | ---: | ---: | ---: | ---: | ---: | --- |");
    for row in rows {
        let _ = writeln!(
            report,
            "| `{}` | {:.3} | {:.3} | {:.3} | {} | {} | `{}` |",
            row.name,
            row.vm_run_ms,
            row.native_o0_run_ms,
            row.native_o2_run_ms,
            opt_ms(row.c99_run_ms),
            opt_ms(row.wasm_run_ms),
            row.output
        );
    }

    let _ = writeln!(report, "\n## Build time (one measurement, ms) and artifact size (bytes)\n");
    let _ = writeln!(
        report,
        "| Benchmark | VM IR (opt) | Native -O0 | Native -O2 | C99 -O2 | WASM emit | wasm | c99 exe | native exe |"
    );
    let _ = writeln!(
        report,
        "| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |"
    );
    for row in rows {
        let _ = writeln!(
            report,
            "| `{}` | {:.3} | {:.3} | {:.3} | {} | {} | {} | {} | {} |",
            row.name,
            row.vm_build_ms,
            row.native_o0_build_ms,
            row.native_o2_build_ms,
            opt_ms(row.c99_build_ms),
            opt_ms(row.wasm_build_ms),
            opt_size(row.wasm_bytes),
            opt_size(row.c99_bytes),
            row.native_bytes
        );
    }

    let notes: Vec<&str> = rows.iter().flat_map(|r| r.notes.iter().map(String::as_str)).collect();
    if !notes.is_empty() {
        let _ = writeln!(report, "\n## Backend notes\n");
        for note in notes {
            let _ = writeln!(report, "- {}", note);
        }
    }

    let _ = writeln!(report, "\n## Compiler phase timings (optimized build, ms)\n");
    let _ = writeln!(
        report,
        "Recorded always; pass `--timings` to also print these lines to stderr.\n"
    );
    let _ = writeln!(
        report,
        "| Benchmark | lex | parse | modules | sema | safety | lower | optimize | overhead | total |"
    );
    let _ = writeln!(
        report,
        "| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |"
    );
    let mut aggregate = PhaseTimings::default();
    for row in rows {
        aggregate.accumulate(&row.timings);
        let _ = writeln!(
            report,
            "| `{}` | {:.3} | {:.3} | {:.3} | {:.3} | {:.3} | {:.3} | {:.3} | {:.3} | {:.3} |",
            row.name,
            row.timings.lex.as_secs_f64() * 1000.0,
            row.timings.parse.as_secs_f64() * 1000.0,
            row.timings.modules.as_secs_f64() * 1000.0,
            row.timings.sema.as_secs_f64() * 1000.0,
            row.timings.safety.as_secs_f64() * 1000.0,
            row.timings.lower.as_secs_f64() * 1000.0,
            row.timings.optimize.as_secs_f64() * 1000.0,
            row.timings.overhead().as_secs_f64() * 1000.0,
            row.timings.total.as_secs_f64() * 1000.0
        );
    }
    if rows.len() > 1 {
        let _ = writeln!(
            report,
            "| **total ({})** | {:.3} | {:.3} | {:.3} | {:.3} | {:.3} | {:.3} | {:.3} | {:.3} | {:.3} |",
            rows.len(),
            aggregate.lex.as_secs_f64() * 1000.0,
            aggregate.parse.as_secs_f64() * 1000.0,
            aggregate.modules.as_secs_f64() * 1000.0,
            aggregate.sema.as_secs_f64() * 1000.0,
            aggregate.safety.as_secs_f64() * 1000.0,
            aggregate.lower.as_secs_f64() * 1000.0,
            aggregate.optimize.as_secs_f64() * 1000.0,
            aggregate.overhead().as_secs_f64() * 1000.0,
            aggregate.total.as_secs_f64() * 1000.0
        );
    }
    report
}

fn normalize_stdout(raw: &[u8]) -> String {
    String::from_utf8_lossy(raw)
        .lines()
        .map(|l| l.trim_end_matches('\r'))
        .collect::<Vec<_>>()
        .join(" | ")
}
