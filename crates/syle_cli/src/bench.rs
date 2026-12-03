//! Pure-std comparative benchmark harness (`syle bench`):
//! Measures execution speed and output parity across `syle_vm`, `native -O0`,
//! `native -O2`, and WebAssembly (Node.js).

use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use syle_codegen::{native, wasm};
use syle_opt::OptLevel;
use syle_stdlib::RuntimePolicy;
use syle_vm::execute;

use crate::pipeline::compile_file;

const WASM_NODE_RUNNER: &str = r#"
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

pub fn cmd_bench(args: &[String]) -> i32 {
    let mut target: Option<PathBuf> = None;
    let mut iterations: usize = 5;
    let mut out_file: Option<PathBuf> = None;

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

    let has_node = Command::new("node").arg("--version").output().is_ok_and(|o| o.status.success());
    let temp_dir = std::env::temp_dir().join(format!(
        "syle_bench_{}_{}",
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

    let mut report = String::new();
    let _ = writeln!(report, "# Syle Multi-Backend Benchmark Suite\n");
    let _ = writeln!(
        report,
        "Iterations per backend: `{}` | Targets: `syle_vm`, Native (`-O0`), Native (`-O2`), WebAssembly (`node`)\n",
        iterations
    );
    let _ = writeln!(
        report,
        "| Benchmark | VM (ms) | Native -O0 (ms) | Native -O2 (ms) | WASM Node (ms) | Output Parity |"
    );
    let _ = writeln!(
        report,
        "| --- | ---: | ---: | ---: | ---: | --- |"
    );

    for file in files {
        match run_single_benchmark(&file, &temp_dir, iterations, has_node) {
            Ok(row) => {
                let _ = writeln!(
                    report,
                    "| `{}` | {:.3} | {:.3} | {:.3} | {} | `{}` |",
                    row.name,
                    row.vm_ms,
                    row.native_o0_ms,
                    row.native_o2_ms,
                    row.wasm_ms
                        .map(|ms| format!("{:.3}", ms))
                        .unwrap_or_else(|| "N/A".to_string()),
                    row.output
                );
            }
            Err(e) => {
                let _ = fs::remove_dir_all(&temp_dir);
                eprintln!("Benchmark failed for `{}`: {}", file.display(), e);
                return 1;
            }
        }
    }

    let _ = fs::remove_dir_all(&temp_dir);
    print!("{}", report);

    if let Some(out) = out_file
        && let Err(e) = fs::write(&out, &report) {
            eprintln!("Failed to write benchmark report `{}`: {}", out.display(), e);
            return 1;
        }
    0
}

fn print_bench_help() {
    println!("Usage: syle bench [<file_or_dir>] [--iterations N] [--out <report.md>]");
}

fn collect_bench_files(target: Option<&Path>) -> Result<Vec<PathBuf>, String> {
    let resolved = target.map(PathBuf::from).unwrap_or_else(|| PathBuf::from("benchmarks"));
    if resolved.is_file() {
        return Ok(vec![resolved]);
    }
    if resolved.is_dir() {
        let mut files: Vec<PathBuf> = fs::read_dir(&resolved)
            .map_err(|e| format!("Failed reading `{}`: {}", resolved.display(), e))?
            .filter_map(|e| e.ok().map(|d| d.path()))
            .filter(|p| p.extension().and_then(|s| s.to_str()) == Some("syl"))
            .collect();
        files.sort();
        if files.is_empty() {
            return Err(format!("No `.syl` benchmarks found in `{}`.", resolved.display()));
        }
        return Ok(files);
    }
    Err(format!("Benchmark path `{}` does not exist.", resolved.display()))
}

struct BenchRow {
    name: String,
    vm_ms: f64,
    native_o0_ms: f64,
    native_o2_ms: f64,
    wasm_ms: Option<f64>,
    output: String,
}

fn run_single_benchmark(
    file: &Path,
    temp_dir: &Path,
    iterations: usize,
    has_node: bool,
) -> Result<BenchRow, String> {
    let stem = file
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("bench")
        .to_string();

    let unit_unopt = compile_file(file, OptLevel::None)?;
    let ir_unopt = unit_unopt
        .ir
        .ok_or_else(|| unit_unopt.diagnostics.render_all_human(&unit_unopt.source_map))?;

    let unit_opt = compile_file(file, OptLevel::Standard)?;
    let ir_opt = unit_opt
        .ir
        .ok_or_else(|| unit_opt.diagnostics.render_all_human(&unit_opt.source_map))?;

    // 1. VM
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
    let vm_ms = t_vm.elapsed().as_secs_f64() * 1000.0 / (iterations as f64);

    // 2. Native -O0
    let exe_o0 = temp_dir.join(format!("{}_o0{}", stem, if cfg!(windows) { ".exe" } else { "" }));
    native::compile_native_binary(&ir_unopt, &exe_o0, 0)?;
    let mut o0_out = String::new();
    let t_o0 = Instant::now();
    for _ in 0..iterations {
        let out = Command::new(&exe_o0)
            .output()
            .map_err(|e| format!("Failed running `{}`: {}", exe_o0.display(), e))?;
        if !out.status.success() {
            return Err(format!(
                "Native -O0 crashed: {}",
                String::from_utf8_lossy(&out.stderr)
            ));
        }
        o0_out = normalize_stdout(&out.stdout);
    }
    let native_o0_ms = t_o0.elapsed().as_secs_f64() * 1000.0 / (iterations as f64);
    if o0_out != vm_out {
        return Err(format!("Output parity mismatch (VM=`{}`, Native -O0=`{}`)", vm_out, o0_out));
    }

    // 3. Native -O2
    let exe_o2 = temp_dir.join(format!("{}_o2{}", stem, if cfg!(windows) { ".exe" } else { "" }));
    native::compile_native_binary(&ir_opt, &exe_o2, 2)?;
    let mut o2_out = String::new();
    let t_o2 = Instant::now();
    for _ in 0..iterations {
        let out = Command::new(&exe_o2)
            .output()
            .map_err(|e| format!("Failed running `{}`: {}", exe_o2.display(), e))?;
        if !out.status.success() {
            return Err(format!(
                "Native -O2 crashed: {}",
                String::from_utf8_lossy(&out.stderr)
            ));
        }
        o2_out = normalize_stdout(&out.stdout);
    }
    let native_o2_ms = t_o2.elapsed().as_secs_f64() * 1000.0 / (iterations as f64);
    if o2_out != vm_out {
        return Err(format!("Output parity mismatch (VM=`{}`, Native -O2=`{}`)", vm_out, o2_out));
    }

    // 4. WebAssembly via Node.js
    let wasm_ms = if has_node {
        let wasm_path = temp_dir.join(format!("{}.wasm", stem));
        let bytes = wasm::emit_wasm_binary(&ir_opt);
        fs::write(&wasm_path, bytes)
            .map_err(|e| format!("Failed writing `{}`: {}", wasm_path.display(), e))?;
        let mut w_out = String::new();
        let t_w = Instant::now();
        for _ in 0..iterations {
            let out = Command::new("node")
                .arg("-e")
                .arg(WASM_NODE_RUNNER)
                .arg(&wasm_path)
                .output()
                .map_err(|e| format!("Failed running node on WASM: {}", e))?;
            if !out.status.success() {
                return Err(format!(
                    "WASM execution failed: {}",
                    String::from_utf8_lossy(&out.stderr)
                ));
            }
            w_out = normalize_stdout(&out.stdout);
        }
        if w_out != vm_out {
            return Err(format!("Output parity mismatch (VM=`{}`, WASM=`{}`)", vm_out, w_out));
        }
        Some(t_w.elapsed().as_secs_f64() * 1000.0 / (iterations as f64))
    } else {
        None
    };

    Ok(BenchRow {
        name: stem,
        vm_ms,
        native_o0_ms,
        native_o2_ms,
        wasm_ms,
        output: vm_out,
    })
}

fn normalize_stdout(raw: &[u8]) -> String {
    String::from_utf8_lossy(raw)
        .lines()
        .map(|l| l.trim_end_matches('\r'))
        .collect::<Vec<_>>()
        .join(" | ")
}
