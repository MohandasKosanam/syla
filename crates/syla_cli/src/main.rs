//! SYLA CLI (`syla`) — Compiler, VM Runner, Builder, Formatter, Test Runner, and REPL.

mod bench;
mod cache;
mod manifest;
mod pipeline;
mod pkg;
mod playground;
mod timing;
mod tools;

use std::io::{self, BufRead, Write};
use std::path::{Path, PathBuf};
use std::process;
use manifest::{SylaManifest, scaffold_project};
use pipeline::{
    FormatStyle, compile_file, compile_file_with_manifest, compile_source, format_program,
};
use syla_ai_bridge::{OfflineRuleTranslator, suggest_and_verify};
use syla_codegen::{c99, emit_c_header, native, wasm, x64};
use syla_opt::OptLevel;
use syla_stdlib::RuntimePolicy;
use syla_types::Capability;
use syla_vm::{bytecode, execute, run_tests};

const VERSION: &str = concat!(env!("CARGO_PKG_VERSION"), " (Edition 2026)");

/// Stack reserved for the command thread. Lexing, parsing and lowering recurse
/// over the syntax tree, so the depth a program can reach is bounded by this
/// stack; a self-hosting compiler source or a deep generated AST needs far more
/// than the default main-thread stack (which overflowed on `selfhost/syla0`).
const COMMAND_STACK_BYTES: usize = 128 * 1024 * 1024;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    // Run the command on a thread with a generous stack so a deeply nested or
    // very large program cannot exhaust the default one.
    let exit_code = match std::thread::Builder::new()
        .name("syla-command".to_string())
        .stack_size(COMMAND_STACK_BYTES)
        .spawn(move || run_cli(args))
    {
        Ok(handle) => handle.join().unwrap_or(101),
        // If the thread cannot be created, fall back to the calling thread.
        Err(_) => run_cli(std::env::args().collect()),
    };

    if exit_code != 0 {
        process::exit(exit_code);
    }
}

fn run_cli(args: Vec<String>) -> i32 {
    if args.len() < 2 {
        print_help();
        return 0;
    }

    let cmd = args[1].as_str();
    let rest = &args[2..];

    match cmd {
        "init" => cmd_init(rest),
        "run" => cmd_run(rest),
        "check" => cmd_check(rest),
        "build" => cmd_build(rest),
        "emit" => cmd_emit(rest),
        "fmt" => cmd_fmt(rest),
        "test" => cmd_test(rest),
        "pkg" => pkg::cmd_pkg(rest),
        "playground" => playground::cmd_playground(rest),
        "bench" => bench::cmd_bench(rest),
        "cache" => cmd_cache(rest),
        "doc" => tools::cmd_doc(rest),
        "graph" => tools::cmd_graph(rest),
        "lsp" => {
            syla_lsp::run_stdio();
            0
        }
        "repl" => cmd_repl(),
        "assist" => cmd_assist(rest),
        "version" | "--version" | "-V" => {
            println!("SYLA {}", VERSION);
            0
        }
        "help" | "--help" | "-h" => {
            print_help();
            0
        }
        other => {
            // Allow `syla file.syla` / `syla file.sylabc` shorthand directly
            let p = Path::new(other);
            let is_bc = p.extension().is_some_and(|e| e == "sylabc");
            if (syla_diagnostics::is_supported_source_path(p) || is_bc) && p.exists() {
                cmd_run(&args[1..])
            } else {
                eprintln!("Unknown command `{}`. Run `syla --help` for usage.", other);
                1
            }
        }
    }
}

fn print_warnings(unit: &pipeline::CompilationUnit) {
    for diag in unit.diagnostics.items() {
        if diag.severity == syla_diagnostics::Severity::Warning {
            eprint!("{}", diag.render_human(&unit.source_map));
        }
    }
}

fn print_help() {
    println!("SYLA {} — Human Expression. Machine Precision.", VERSION);
    println!();
    println!("USAGE:");
    println!("  syla <command> [options] [arguments]");
    println!();
    println!("COMMANDS:");
    println!("  init <name>");
    println!("      Scaffold a new SYLA project (syla.toml, src/main.syla, tests/basic_test.syla, .gitignore)");
    println!("  run [<file.syla|file.sylabc>] [--no-opt] [--deny-capability <Cap>] [-- <args...>]");
    println!("      Compile and execute a SYLA program or validated .sylabc bytecode");
    println!("  check [<file.syla>] [--diagnostic-format human|json]");
    println!("      Lex, parse, typecheck, and verify ownership/capabilities without running");
    println!("  build [<file.syla>] [-o <out>] [--target native|native-c|c|x64|wasm|wat|bytecode|rust|c-header] [--no-opt]");
    println!("      wasm/wat concurrency requires `--execution-profile single-threaded` (explicit deterministic profile)");
    println!("      Compile SYLA IR (`native` via rustc; `native-c` via cc; `x64` direct PE32+/ELF64; `wasm`/`bytecode` binary)");
    println!("  emit <tokens|ast|ir|ir-opt|wat|c|rust|c-header|bytecode> <file.syla>");
    println!("      Inspect intermediate compiler representations");
    println!("  fmt <file.syla> [--write] [--style preserve|english|conventional]");
    println!("      Format or normalize SYLA source code");
    println!("  test [<file_or_dir>]");
    println!("      Execute all `Test` blocks in `.syla` file(s) or manifest project");
    println!("  pkg <lock|audit> [<dir>]");
    println!("      Generate SHA-256 `syla.lock` or audit transitive dependency capabilities");
    println!("  playground [--port <N>] [--export-static <dir>]");
    println!("      Start the interactive browser WASM playground server or export static bundle");
    println!("  bench [<file_or_dir>] [--iterations N] [--out <file.md>]");
    println!("  cache <info|clear> [project-dir]");
    println!("      Inspect or clear the incremental build cache");
    println!("      Benchmark VM vs Native (-O0/-O2) vs WebAssembly across `.syla` workloads");
    println!("  doc [<file_or_dir>] [-o <out.md>]");
    println!("      Extract doc comments, signatures, and capabilities into Markdown docs");
    println!("  graph [<file.syla>] [-o <out.mmd>]");
    println!("      Emit a Mermaid diagram of module imports and required capabilities");
    println!("  lsp");
    println!("      Start the SYLA Language Server Protocol (JSON-RPC 2.0 over stdio)");
    println!("  repl");
    println!("      Start an interactive deterministic SYLA REPL session");
    println!("  assist \"<instruction>\"");
    println!("      Translate an informal prompt via the optional AI bridge & validate with compiler");
    println!("  version");
    println!("      Show SYLA version and edition information");
}

fn cmd_init(args: &[String]) -> i32 {
    let Some(name) = args.first() else {
        eprintln!("Usage: syla init <name>");
        return 1;
    };
    match scaffold_project(name) {
        Ok(dir) => {
            println!("Initialized SYLA project at `{}`:", dir.display());
            println!("  {}", dir.join("syla.toml").display());
            println!("  {}", dir.join("src").join("main.syla").display());
            println!("  {}", dir.join("tests").join("basic_test.syla").display());
            println!("  {}", dir.join(".gitignore").display());
            0
        }
        Err(e) => {
            eprintln!("{}", e);
            1
        }
    }
}

fn resolve_entry_and_manifest(
    file: Option<&str>,
    usage: &str,
) -> Result<(PathBuf, Option<SylaManifest>), String> {
    if let Some(path_str) = file {
        let path = PathBuf::from(path_str);
        let manifest = SylaManifest::discover(&path)?;
        return Ok((path, manifest));
    }
    let cwd = std::env::current_dir()
        .map_err(|e| format!("Failed to read current directory: {}", e))?;
    if let Some(manifest) = SylaManifest::discover(&cwd)? {
        return Ok((manifest.entry_path(), Some(manifest)));
    }
    Err(usage.to_string())
}

fn cmd_run(args: &[String]) -> i32 {
    let mut file: Option<String> = None;
    let mut opt = OptLevel::Standard;
    let mut policy = RuntimePolicy::default();
    let mut passthrough = false;

    let mut i = 0;
    while i < args.len() {
        let arg = &args[i];
        if passthrough {
            policy.cli_args.push(arg.clone());
            i += 1;
            continue;
        }
        match arg.as_str() {
            "--" => {
                passthrough = true;
                i += 1;
            }
            "--no-opt" => {
                opt = OptLevel::None;
                i += 1;
            }
            "--deny-capability" => {
                if i + 1 >= args.len() {
                    eprintln!("Missing capability name after `--deny-capability`");
                    return 1;
                }
                let cap_str = &args[i + 1];
                if let Some(c) = Capability::from_name(cap_str) {
                    policy.denied.insert(c);
                } else {
                    eprintln!("Unknown capability `{}`", cap_str);
                    return 1;
                }
                i += 2;
            }
            s if s.starts_with("--deny-capability=") => {
                let cap_str = &s["--deny-capability=".len()..];
                if let Some(c) = Capability::from_name(cap_str) {
                    policy.denied.insert(c);
                } else {
                    eprintln!("Unknown capability `{}`", cap_str);
                    return 1;
                }
                i += 1;
            }
            _ => {
                if file.is_none() {
                    file = Some(arg.clone());
                } else {
                    policy.cli_args.push(arg.clone());
                }
                i += 1;
            }
        }
    }

    let (target_path, manifest) = match resolve_entry_and_manifest(
        file.as_deref(),
        "Usage: syla run <file.syla> [--no-opt] [--deny-capability <Cap>] [-- <args...>]",
    ) {
        Ok(res) => res,
        Err(e) => {
            eprintln!("{}", e);
            return 1;
        }
    };

    if let Some(m) = &manifest {
        m.apply_to_runtime_policy(&mut policy);
    }

    if target_path.extension().is_some_and(|e| e == "sylabc") {
        let bytes = match std::fs::read(&target_path) {
            Ok(b) => b,
            Err(e) => {
                eprintln!("Failed to read `{}`: {}", target_path.display(), e);
                return 1;
            }
        };
        return match bytecode::execute_bytecode(&bytes, policy, true) {
            Ok(_) => 0,
            Err(e) => {
                eprintln!("{}", e);
                1
            }
        };
    }

    let unit = match compile_file_with_manifest(&target_path, opt, manifest.as_ref()) {
        Ok(u) => u,
        Err(e) => {
            eprintln!("{}", e);
            return 1;
        }
    };
    timing::emit("run", &unit.timings);
    if unit.diagnostics.has_errors() {
        eprint!("{}", unit.diagnostics.render_all_human(&unit.source_map));
        return 1;
    }
    print_warnings(&unit);
    let Some(ir) = unit.ir else {
        return 1;
    };
    match execute(&ir, policy, true) {
        Ok(_) => 0,
        Err(e) => {
            eprintln!("{}", e);
            1
        }
    }
}

fn cmd_check(args: &[String]) -> i32 {
    let mut file: Option<String> = None;
    let mut json_mode = false;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--diagnostic-format" => {
                if i + 1 < args.len() && args[i + 1] == "json" {
                    json_mode = true;
                }
                i += 2;
            }
            "--diagnostic-format=json" | "--json" => {
                json_mode = true;
                i += 1;
            }
            other => {
                file = Some(other.to_string());
                i += 1;
            }
        }
    }
    let (target_path, manifest) = match resolve_entry_and_manifest(
        file.as_deref(),
        "Usage: syla check <file.syla> [--diagnostic-format human|json]",
    ) {
        Ok(res) => res,
        Err(e) => {
            eprintln!("{}", e);
            return 1;
        }
    };
    let unit = match compile_file_with_manifest(&target_path, OptLevel::Standard, manifest.as_ref()) {
        Ok(u) => u,
        Err(e) => {
            eprintln!("{}", e);
            return 1;
        }
    };
    timing::emit("check", &unit.timings);
    if json_mode {
        println!("{}", unit.diagnostics.render_all_json(&unit.source_map));
        return if unit.diagnostics.has_errors() { 1 } else { 0 };
    }
    if unit.diagnostics.has_errors() {
        eprint!("{}", unit.diagnostics.render_all_human(&unit.source_map));
        1
    } else {
        print_warnings(&unit);
        println!(
            "OK: `{}` passed lexical, syntactic, type, ownership, and capability checks.",
            target_path.display()
        );
        0
    }
}

/// Does the module rely on task or channel execution?
///
/// WebAssembly in this runtime has no threads, so these programs cannot obtain
/// concurrent progress. They are rejected unless the deterministic
/// single-threaded profile is selected explicitly.
fn wasm_uses_concurrency(ir: &syla_ir::IrModule) -> bool {
    ir.functions.iter().flat_map(|f| f.blocks.iter()).any(|block| {
        block.instrs.iter().any(|instr| match instr {
            syla_ir::IrInstr::Spawn { .. } | syla_ir::IrInstr::Await { .. } => true,
            syla_ir::IrInstr::Call {
                callee: syla_ir::CallTarget::Named(name),
                ..
            } => matches!(
                name.as_str(),
                "channel"
                    | "Channel::new"
                    | "Channel::bounded"
                    | "TaskScope::run"
                    | "TaskScope::run_limited"
                    | "CancellationToken::new"
                    | "Concurrency::active_tasks"
                    | "Concurrency::max_tasks"
                    | "Concurrency::max_channel_capacity"
                    | "Concurrency::is_cancelled"
                    | "Concurrency::check_cancelled"
            ),
            _ => false,
        })
    })
}

fn wasm_profile_help() -> &'static str {
    "Pass `--execution-profile single-threaded` to build the explicit deterministic \
     WebAssembly profile: `spawn` bodies execute inline before the task value exists, \
     `await` returns the already-computed result, channels are in-memory queues, and \
     `recv` on an empty channel traps instead of blocking. Use the VM or native target \
     when the program depends on concurrent progress."
}

/// Validate the requested WebAssembly execution profile against the program.
/// Returns `Err(message)` when the build must be refused.
fn check_wasm_execution_profile(
    ir: &syla_ir::IrModule,
    profile: Option<&str>,
) -> Result<(), String> {
    let uses_concurrency = wasm_uses_concurrency(ir);
    match profile {
        None if uses_concurrency => Err(format!(
            "error[E0412]: WebAssembly cannot execute concurrent tasks\n  \
             This program uses `spawn`, `await` or a channel, but the WebAssembly target has no \
             threads and cannot make concurrent progress.\n  = help: {}",
            wasm_profile_help()
        )),
        Some("concurrent") if uses_concurrency => Err(
            "error[E0412]: the `concurrent` execution profile is not supported on WebAssembly\n  \
             Build for `--target native` (or run on the VM) for verified thread concurrency.\n  \
             = help: use `--execution-profile single-threaded` only when the program does not \
             depend on concurrent progress."
                .to_string(),
        ),
        Some("single-threaded") => {
            if uses_concurrency {
                eprintln!(
                    "note: building the explicit single-threaded WebAssembly execution profile; \
                     spawned bodies run inline and empty-channel receive traps. This is not \
                     concurrent execution."
                );
            }
            Ok(())
        }
        Some(other) => Err(format!(
            "Unknown execution profile `{}` (expected `single-threaded` or `concurrent`).",
            other
        )),
        None => Ok(()),
    }
}

fn mark_executable(path: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if let Ok(meta) = std::fs::metadata(path) {
            let mut perms = meta.permissions();
            perms.set_mode(perms.mode() | 0o755);
            let _ = std::fs::set_permissions(path, perms);
        }
    }
    #[cfg(not(unix))]
    let _ = path;
}

fn cmd_build(args: &[String]) -> i32 {
    let mut file: Option<String> = None;
    let mut out_path: Option<String> = None;
    let mut target = "native".to_string();
    let mut opt = OptLevel::Standard;
    let mut execution_profile: Option<String> = None;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "-o" | "--output" => {
                if i + 1 < args.len() {
                    out_path = Some(args[i + 1].clone());
                    i += 2;
                } else {
                    eprintln!("Missing path after `-o`");
                    return 1;
                }
            }
            "--target" => {
                if i + 1 < args.len() {
                    target = args[i + 1].clone();
                    i += 2;
                } else {
                    eprintln!("Missing target after `--target`");
                    return 1;
                }
            }
            "--execution-profile" => {
                if i + 1 < args.len() {
                    execution_profile = Some(args[i + 1].clone());
                    i += 2;
                } else {
                    eprintln!("Missing profile after `--execution-profile`");
                    return 1;
                }
            }
            "--no-opt" => {
                opt = OptLevel::None;
                i += 1;
            }
            other => {
                file = Some(other.to_string());
                i += 1;
            }
        }
    }

    let (target_path, manifest) = match resolve_entry_and_manifest(
        file.as_deref(),
        "Usage: syla build <file.syla> -o <output> [--target native|native-c|c|x64|x64-pe|x64-elf|x64-obj|wasm|wat|bytecode|rust|c-header]",
    ) {
        Ok(res) => res,
        Err(e) => {
            eprintln!("{}", e);
            return 1;
        }
    };

    let is_wasm_target = matches!(target.as_str(), "wasm" | "wat");
    if execution_profile.is_some() && !is_wasm_target {
        eprintln!(
            "`--execution-profile` applies only to the `wasm` and `wat` targets; the VM and native \
             targets use the default concurrent execution model."
        );
        return 1;
    }

    let default_out = match target.as_str() {
        "wasm" => target_path.with_extension("wasm"),
        "wat" => target_path.with_extension("wat"),
        "bytecode" => target_path.with_extension("sylabc"),
        "c" | "c99" => target_path.with_extension("c"),
        "rust" => target_path.with_extension("rs"),
        "c-header" => target_path.with_extension("h"),
        "x64-pe" => target_path.with_extension("exe"),
        "x64-elf" => target_path.with_extension("elf"),
        "x64-obj" => target_path.with_extension("obj"),
        _ => {
            if cfg!(windows) {
                target_path.with_extension("exe")
            } else {
                target_path.with_extension("")
            }
        }
    };
    let final_out = out_path.map(PathBuf::from).unwrap_or(default_out);

    let cache = if cache::BuildCache::disabled_by_env() {
        None
    } else {
        cache::BuildCache::for_entry(&target_path, manifest.as_ref())
    };
    let cache_key = cache.as_ref().and_then(|c| {
        c.fingerprint(&target_path, &target, opt, execution_profile.as_deref())
            .ok()
    });
    if let (Some(cache), Some(key)) = (&cache, &cache_key)
        && let Some(bytes) = cache.load(key, &target)
    {
        if let Err(e) = std::fs::write(&final_out, &bytes) {
            eprintln!("Write failed: {}", e);
            return 1;
        }
        // A cached native binary written with `fs::write` has no execute
        // bit on Unix; the caller would then fail with PermissionDenied
        // (EACCES) when running it. Restore it for executable targets.
        if matches!(target.as_str(), "native" | "native-c" | "x64" | "x64-elf") {
            mark_executable(&final_out);
        }
        println!(
            "Built `{}` -> `{}` (target: {}, cached)",
            target_path.display(),
            final_out.display(),
            target
        );
        return 0;
    }

    let unit = match compile_file_with_manifest(&target_path, opt, manifest.as_ref()) {
        Ok(u) => u,
        Err(e) => {
            eprintln!("{}", e);
            return 1;
        }
    };
    timing::emit("build", &unit.timings);
    if unit.diagnostics.has_errors() {
        eprint!("{}", unit.diagnostics.render_all_human(&unit.source_map));
        return 1;
    }
    print_warnings(&unit);
    let cache_storable = !unit
        .diagnostics
        .items()
        .iter()
        .any(|d| d.severity == syla_diagnostics::Severity::Warning);
    let ir = unit.ir.expect("verified compilation produces IR");
    if is_wasm_target
        && let Err(message) = check_wasm_execution_profile(&ir, execution_profile.as_deref())
    {
        eprintln!("{}", message);
        return 1;
    }

    match target.as_str() {
        "native" => {
            let opt_num = if opt == OptLevel::Standard { 2 } else { 0 };
            if let Err(e) = native::compile_native_binary(&ir, &final_out, opt_num) {
                eprintln!("{}", e);
                return 1;
            }
        }
        "native-c" => {
            let opt_num = if opt == OptLevel::Standard { 2 } else { 0 };
            if let Err(e) = c99::compile_c99_binary(&ir, &final_out, opt_num) {
                eprintln!("{}", e);
                return 1;
            }
        }
        "c" | "c99" => {
            let code = c99::emit_c99(&ir);
            if let Err(e) = std::fs::write(&final_out, code) {
                eprintln!("Write failed: {}", e);
                return 1;
            }
        }
        "rust" => {
            let code = native::emit_rust(&ir);
            if let Err(e) = std::fs::write(&final_out, code) {
                eprintln!("Write failed: {}", e);
                return 1;
            }
        }
        "wasm" => {
            let bytes = wasm::emit_wasm_binary(&ir);
            if let Err(e) = std::fs::write(&final_out, bytes) {
                eprintln!("Write failed: {}", e);
                return 1;
            }
        }
        "wat" => {
            let text = wasm::emit_wat(&ir);
            if let Err(e) = std::fs::write(&final_out, text) {
                eprintln!("Write failed: {}", e);
                return 1;
            }
        }
        "c-header" => {
            let hdr = emit_c_header(&ir, "SYLA_EXPORTS_H");
            if let Err(e) = std::fs::write(&final_out, hdr) {
                eprintln!("Write failed: {}", e);
                return 1;
            }
        }
        "x64" => {
            if cfg!(windows) {
                if let Err(e) = x64::compile_x64_pe(&ir, &final_out) {
                    eprintln!("{}", e);
                    return 1;
                }
            } else {
                let bytes = match x64::emit_elf64_x86_64(&ir) {
                    Ok(b) => b,
                    Err(e) => {
                        eprintln!("{}", e);
                        return 1;
                    }
                };
                if let Err(e) = std::fs::write(&final_out, bytes) {
                    eprintln!("Write failed: {}", e);
                    return 1;
                }
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    let _ = std::fs::set_permissions(
                        &final_out,
                        std::fs::Permissions::from_mode(0o755),
                    );
                }
            }
        }
        "x64-pe" => {
            if let Err(e) = x64::compile_x64_pe(&ir, &final_out) {
                eprintln!("{}", e);
                return 1;
            }
        }
        "x64-elf" => {
            let bytes = match x64::emit_elf64_x86_64(&ir) {
                Ok(b) => b,
                Err(e) => {
                    eprintln!("{}", e);
                    return 1;
                }
            };
            if let Err(e) = std::fs::write(&final_out, bytes) {
                eprintln!("Write failed: {}", e);
                return 1;
            }
        }
        "x64-obj" => {
            let bytes = match x64::emit_coff_x64_object(&ir) {
                Ok(b) => b,
                Err(e) => {
                    eprintln!("{}", e);
                    return 1;
                }
            };
            if let Err(e) = std::fs::write(&final_out, bytes) {
                eprintln!("Write failed: {}", e);
                return 1;
            }
        }
        "bytecode" => {
            let bytes = match bytecode::compile_to_bytecode(&ir) {
                Ok(b) => b,
                Err(e) => {
                    eprintln!("{}", e);
                    return 1;
                }
            };
            if let Err(e) = std::fs::write(&final_out, bytes) {
                eprintln!("Write failed: {}", e);
                return 1;
            }
        }
        other => {
            eprintln!(
                "Unknown build target `{}` (expected native, native-c, c, x64, x64-pe, x64-elf, x64-obj, wasm, wat, bytecode, rust, c-header)",
                other
            );
            return 1;
        }
    }

    if cache_storable
        && let (Some(cache), Some(key)) = (&cache, &cache_key)
        && let Ok(bytes) = std::fs::read(&final_out)
    {
        // A cache failure must never fail an otherwise successful build.
        let _ = cache.store(key, &target, &bytes);
    }

    println!("Built `{}` -> `{}` (target: {})", target_path.display(), final_out.display(), target);
    0
}

fn cmd_cache(args: &[String]) -> i32 {
    let action = args.first().map(String::as_str).unwrap_or("info");
    let root = args
        .get(1)
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    match action {
        "info" => {
            let stats = cache::stats(&root);
            let dir = root.join(".syla-cache");
            println!("Incremental cache: {}", dir.display());
            println!("  entries: {}", stats.entries);
            println!("  bytes:   {}", stats.bytes);
            0
        }
        "clear" => match cache::clear(&root) {
            Ok(n) => {
                println!("Removed {} incremental cache entr{}.", n, if n == 1 { "y" } else { "ies" });
                0
            }
            Err(e) => {
                eprintln!("{}", e);
                1
            }
        },
        other => {
            eprintln!("Usage: syla cache <info|clear> [project-dir] (got `{}`)", other);
            1
        }
    }
}

fn cmd_emit(args: &[String]) -> i32 {
    if args.len() < 2 {
        eprintln!("Usage: syla emit <tokens|ast|ir|ir-opt|wat|c|rust|c-header|bytecode> <file.syla>");
        return 1;
    }
    let stage = args[0].as_str();
    let path = Path::new(&args[1]);
    let opt = if stage == "ir" { OptLevel::None } else { OptLevel::Standard };
    let unit = match compile_file(path, opt) {
        Ok(u) => u,
        Err(e) => {
            eprintln!("{}", e);
            return 1;
        }
    };
    if stage == "tokens" {
        for tok in &unit.tokens {
            println!("{:?}", tok);
        }
        return 0;
    }
    if stage == "ast" {
        println!("{:#?}", unit.program);
        return 0;
    }
    if unit.diagnostics.has_errors() {
        eprint!("{}", unit.diagnostics.render_all_human(&unit.source_map));
        return 1;
    }
    print_warnings(&unit);
    let ir = unit.ir.unwrap();
    match stage {
        "ir" | "ir-opt" => print!("{}", ir.pretty_print()),
        "wat" => print!("{}", wasm::emit_wat(&ir)),
        "c" | "c99" => print!("{}", c99::emit_c99(&ir)),
        "rust" => print!("{}", native::emit_rust(&ir)),
        "c-header" => print!("{}", emit_c_header(&ir, "SYLA_EXPORTS_H")),
        "bytecode" => match bytecode::compile_to_bytecode(&ir).and_then(|b| bytecode::disassemble_bytecode(&b)) {
            Ok(dis) => print!("{}", dis),
            Err(e) => {
                eprintln!("{}", e);
                return 1;
            }
        },
        other => {
            eprintln!("Unknown emit stage `{}`", other);
            return 1;
        }
    }
    0
}

/// Returns true when the source contains a `//` line comment outside string and
/// character literals. The SYLA AST carries no comment trivia, so the formatter
/// cannot re-emit comments; callers use this to refuse silent data loss.
fn source_contains_comments(src: &str) -> bool {
    let bytes = src.as_bytes();
    let mut i = 0;
    let mut in_string = false;
    let mut in_char = false;
    while i < bytes.len() {
        let c = bytes[i];
        if in_string || in_char {
            if c == b'\\' {
                i += 2;
                continue;
            }
            if (in_string && c == b'"') || (in_char && c == b'\'') {
                in_string = false;
                in_char = false;
            }
            i += 1;
            continue;
        }
        match c {
            b'"' => in_string = true,
            b'\'' => in_char = true,
            b'/' if i + 1 < bytes.len() && bytes[i + 1] == b'/' => return true,
            _ => {}
        }
        i += 1;
    }
    false
}

fn cmd_fmt(args: &[String]) -> i32 {
    let mut file: Option<String> = None;
    let mut write_back = false;
    let mut strip_comments = false;
    let mut style = FormatStyle::Preserve;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--write" | "-w" => {
                write_back = true;
                i += 1;
            }
            "--strip-comments" => {
                strip_comments = true;
                i += 1;
            }
            "--style" => {
                if i + 1 < args.len() {
                    style = match args[i + 1].as_str() {
                        "english" => FormatStyle::English,
                        "conventional" => FormatStyle::Conventional,
                        _ => FormatStyle::Preserve,
                    };
                    i += 2;
                } else {
                    i += 1;
                }
            }
            other => {
                file = Some(other.to_string());
                i += 1;
            }
        }
    }

    let Some(path_str) = file else {
        eprintln!("Usage: syla fmt <file.syla> [--write] [--strip-comments] [--style preserve|english|conventional]");
        return 1;
    };
    let source = match std::fs::read_to_string(&path_str) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("Failed to read `{}`: {}", path_str, e);
            return 1;
        }
    };
    // Format the single source file exactly as written. Do not run module
    // loading or semantic expansion here: formatting an imported file must
    // not inline its dependency sources into the file being formatted (that
    // made the formatter non-idempotent for module-using programs).
    let mut source_map = syla_diagnostics::SourceMap::new();
    let fid = source_map.add_file(&path_str, &source);
    let (tokens, lex_diags, comments) = syla_lexer::tokenize_with_comments(fid, &source);
    let parsed = syla_parser::parse_with_comments(&tokens, comments);
    let mut bag = syla_diagnostics::DiagnosticBag::new();
    bag.extend(lex_diags);
    bag.extend(parsed.diagnostics);
    if bag.has_errors() {
        eprint!("{}", bag.render_all_human(&source_map));
        return 1;
    }
    let program = parsed.program;
    if strip_comments {
        // The caller explicitly asked for the comments to be dropped; the
        // formatter never discards them on its own.
    } else if style != FormatStyle::Preserve && !program.comments.is_empty() {
        eprintln!(
            "error: `--style` conversion does not preserve comments yet ({} comment(s) found).\n  Re-run with `--style preserve` to keep them, or `--strip-comments` to drop them deliberately.",
            program.comments.len()
        );
        return 1;
    } else if source_contains_comments(&source) && program.comments.is_empty() {
        eprintln!(
            "error: comments were found in the source but not captured by the frontend; refusing to format so they cannot be lost."
        );
        return 1;
    }

    let mut format_program_ast = program.clone();
    if strip_comments {
        format_program_ast.comments.clear();
    }
    let formatted = format_program(&format_program_ast, style);

    // Validate the result before publishing it: it must re-parse cleanly and
    // retain every comment that the source contained.
    let fid = syla_diagnostics::FileId(0);
    let (toks, lex_diags, out_comments) = syla_lexer::tokenize_with_comments(fid, &formatted);
    let reparsed = syla_parser::parse_with_comments(&toks, out_comments.clone());
    let invalid = lex_diags
        .iter()
        .chain(reparsed.diagnostics.iter())
        .any(|d| d.severity == syla_diagnostics::Severity::Error);
    if invalid {
        eprintln!(
            "error: formatted output failed to re-parse; the original file was left unchanged."
        );
        return 1;
    }
    if !strip_comments && out_comments.len() != program.comments.len() {
        eprintln!(
            "error: formatted output retained {} of {} comments; the original file was left unchanged.",
            out_comments.len(),
            program.comments.len()
        );
        return 1;
    }

    if write_back {
        let path = std::path::Path::new(&path_str);
        let tmp = std::path::PathBuf::from(format!("{}.fmt.tmp", path.display()));
        if let Err(e) = std::fs::write(&tmp, &formatted) {
            eprintln!("Failed to stage formatted output for `{}`: {}", path_str, e);
            return 1;
        }
        if std::fs::rename(&tmp, path).is_err() {
            // Windows cannot rename over an existing file; publish with a copy
            // of the already-validated content and clean up the staging file.
            let published = std::fs::write(path, &formatted);
            let _ = std::fs::remove_file(&tmp);
            if let Err(e) = published {
                eprintln!("Failed to write `{}`: {}", path_str, e);
                return 1;
            }
        }
        println!("Formatted `{}`", path_str);
    } else {
        print!("{}", formatted);
    }
    0
}

fn cmd_test(args: &[String]) -> i32 {
    let mut files = Vec::new();
    let display_target: String;

    if let Some(target) = args.first() {
        display_target = target.clone();
        let path = Path::new(target);
        if path.is_file() {
            files.push(path.to_path_buf());
        } else if path.is_dir() {
            collect_syl_files(path, &mut files);
        } else {
            eprintln!("Path `{}` does not exist.", target);
            return 1;
        }
    } else {
        let cwd = match std::env::current_dir() {
            Ok(d) => d,
            Err(e) => {
                eprintln!("Failed to read current directory: {}", e);
                return 1;
            }
        };
        let root_manifest = match SylaManifest::discover(&cwd) {
            Ok(m) => m,
            Err(e) => {
                eprintln!("{}", e);
                return 1;
            }
        };
        if let Some(m) = root_manifest {
            display_target = m.root_dir.display().to_string();
            collect_syl_files(&m.root_dir, &mut files);
        } else {
            display_target = ".".to_string();
            collect_syl_files(Path::new("."), &mut files);
        }
    }

    if files.is_empty() {
        println!("No .syla test files found in `{}`.", display_target);
        return 0;
    }

    let mut passed = 0usize;
    let mut failed = 0usize;
    for f in files {
        let file_manifest = match SylaManifest::discover(&f) {
            Ok(m) => m,
            Err(e) => {
                eprintln!("{}", e);
                failed += 1;
                continue;
            }
        };
        let unit = match compile_file_with_manifest(&f, OptLevel::Standard, file_manifest.as_ref()) {
            Ok(u) => u,
            Err(e) => {
                eprintln!("{}", e);
                failed += 1;
                continue;
            }
        };
        if unit.diagnostics.has_errors() {
            eprintln!("Compilation failed for `{}`:", f.display());
            eprint!("{}", unit.diagnostics.render_all_human(&unit.source_map));
            failed += 1;
            continue;
        }
        print_warnings(&unit);
        let ir = unit.ir.unwrap();
        if ir.tests.is_empty() {
            continue;
        }
        let mut policy = RuntimePolicy::default();
        if let Some(m) = &file_manifest {
            m.apply_to_runtime_policy(&mut policy);
        }
        println!("Running tests in `{}`:", f.display());
        let outcomes = run_tests(&ir, policy);
        for o in outcomes {
            if o.passed {
                passed += 1;
                println!("  [PASS] {}", o.name);
            } else {
                failed += 1;
                println!("  [FAIL] {}: {}", o.name, o.error.unwrap_or_default());
            }
        }
    }

    println!("\nTest summary: {} passed, {} failed", passed, failed);
    if failed > 0 { 1 } else { 0 }
}

fn collect_syl_files(dir: &Path, out: &mut Vec<PathBuf>) {
    if let Ok(entries) = std::fs::read_dir(dir) {
        for entry in entries.flatten() {
            let p = entry.path();
            if p.is_dir() {
                let skip = p
                    .file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n == "target" || n.starts_with('.'));
                if !skip {
                    collect_syl_files(&p, out);
                }
            } else if syla_diagnostics::is_canonical_source_path(&p) {
                out.push(p);
            }
        }
    }
    out.sort();
}

fn cmd_repl() -> i32 {
    let stdin = io::stdin();
    let stdout = io::stdout();
    let stderr = io::stderr();
    let mut reader = io::BufReader::new(stdin.lock());
    let mut out = stdout.lock();
    let mut err = stderr.lock();
    run_repl_with_io(&mut reader, &mut out, &mut err)
}

fn repl_needs_more_input(buf: &str) -> bool {
    let trimmed = buf.trim();
    if trimmed.is_empty() {
        return false;
    }
    let (toks, _) = syla_lexer::tokenize(syla_diagnostics::FileId(0), buf);
    let mut braces = 0i32;
    let mut parens = 0i32;
    let mut brackets = 0i32;
    let mut end_blocks = 0i32;
    let mut ends_colon = false;

    for (i, t) in toks.iter().enumerate() {
        if matches!(t.kind, syla_lexer::TokenKind::Eof) {
            continue;
        }
        ends_colon = matches!(t.kind, syla_lexer::TokenKind::Colon);
        match &t.kind {
            syla_lexer::TokenKind::LBrace => braces += 1,
            syla_lexer::TokenKind::RBrace => braces -= 1,
            syla_lexer::TokenKind::LParen => parens += 1,
            syla_lexer::TokenKind::RParen => parens -= 1,
            syla_lexer::TokenKind::LBracket => brackets += 1,
            syla_lexer::TokenKind::RBracket => brackets -= 1,
            syla_lexer::TokenKind::KwEnd => end_blocks -= 1,
            syla_lexer::TokenKind::KwDefine => {
                // Only `Define constant ...` doesn't need `End.` unless using `{`
                let next_is_constant = toks
                    .get(i + 1)
                    .is_some_and(|nt| matches!(&nt.kind, syla_lexer::TokenKind::Ident(w) if w.eq_ignore_ascii_case("constant")));
                let has_brace_before_newline = toks[i + 1..]
                    .iter()
                    .take_while(|nt| !matches!(nt.kind, syla_lexer::TokenKind::Newline | syla_lexer::TokenKind::Eof))
                    .any(|nt| matches!(nt.kind, syla_lexer::TokenKind::LBrace));
                if !next_is_constant && !has_brace_before_newline {
                    end_blocks += 1;
                }
            }
            syla_lexer::TokenKind::KwWhile
            | syla_lexer::TokenKind::KwFor
            | syla_lexer::TokenKind::KwRepeat
            | syla_lexer::TokenKind::KwTest => {
                let is_stmt_head = i == 0
                    || matches!(
                        toks.get(i - 1).map(|p| &p.kind),
                        Some(syla_lexer::TokenKind::Newline | syla_lexer::TokenKind::Dot | syla_lexer::TokenKind::Semicolon | syla_lexer::TokenKind::Colon | syla_lexer::TokenKind::RBrace)
                    );
                let has_brace = toks[i + 1..]
                    .iter()
                    .take_while(|nt| !matches!(nt.kind, syla_lexer::TokenKind::Newline | syla_lexer::TokenKind::Eof))
                    .any(|nt| matches!(nt.kind, syla_lexer::TokenKind::LBrace));
                if is_stmt_head && !has_brace {
                    end_blocks += 1;
                }
            }
            syla_lexer::TokenKind::KwIf => {
                let is_stmt_head = i == 0
                    || matches!(
                        toks.get(i - 1).map(|p| &p.kind),
                        Some(syla_lexer::TokenKind::Newline | syla_lexer::TokenKind::Dot | syla_lexer::TokenKind::Semicolon | syla_lexer::TokenKind::Colon | syla_lexer::TokenKind::RBrace)
                    );
                let has_brace = toks[i + 1..]
                    .iter()
                    .take_while(|nt| !matches!(nt.kind, syla_lexer::TokenKind::Newline | syla_lexer::TokenKind::Eof))
                    .any(|nt| matches!(nt.kind, syla_lexer::TokenKind::LBrace));
                if is_stmt_head && !has_brace {
                    end_blocks += 1;
                }
            }
            syla_lexer::TokenKind::Ident(w) if w == "To" || w.eq_ignore_ascii_case("implement") => {
                let is_stmt_head = i == 0
                    || matches!(
                        toks.get(i - 1).map(|p| &p.kind),
                        Some(syla_lexer::TokenKind::Newline | syla_lexer::TokenKind::Dot | syla_lexer::TokenKind::Semicolon | syla_lexer::TokenKind::RBrace)
                    );
                let has_brace = toks[i + 1..]
                    .iter()
                    .take_while(|nt| !matches!(nt.kind, syla_lexer::TokenKind::Newline | syla_lexer::TokenKind::Eof))
                    .any(|nt| matches!(nt.kind, syla_lexer::TokenKind::LBrace));
                if is_stmt_head && !has_brace {
                    end_blocks += 1;
                }
            }
            _ => {}
        }
    }

    braces > 0 || parens > 0 || brackets > 0 || end_blocks > 0 || ends_colon
}

fn repl_ensure_terminator(src: &str) -> String {
    let trimmed = src.trim();
    if trimmed.ends_with('.') || trimmed.ends_with(';') || trimmed.ends_with('}') {
        trimmed.to_string()
    } else {
        format!("{}.", trimmed)
    }
}

fn run_repl_with_io<R: BufRead, W: Write, E: Write>(
    reader: &mut R,
    out: &mut W,
    err: &mut E,
) -> i32 {
    let _ = writeln!(
        out,
        "SYLA {} Interactive REPL — type `:help` for commands, `:quit` to exit.",
        VERSION
    );
    let mut history = String::new();
    let mut last_yielded_count = 0usize;
    let mut buffer = String::new();

    loop {
        let prompt = if buffer.is_empty() { "syla> " } else { "....> " };
        let _ = write!(out, "{}", prompt);
        let _ = out.flush();
        let mut line = String::new();
        if reader.read_line(&mut line).unwrap_or(0) == 0 {
            if buffer.trim().is_empty() {
                break;
            }
        } else {
            let trimmed_line = line.trim();
            if buffer.is_empty() && trimmed_line.is_empty() {
                continue;
            }
            if buffer.is_empty() && trimmed_line.starts_with(':') {
                if trimmed_line == ":quit" || trimmed_line == ":exit" {
                    break;
                }
                if trimmed_line == ":help" {
                    let _ = writeln!(
                        out,
                        "REPL commands:\n  :type <expr>   Inspect static inferred type of expression\n  :ir [stmt]     Print canonical Common IR for current session or statement\n  :caps          List declared capabilities in current REPL session\n  :clear         Reset session history\n  :help          Show this help message\n  :quit / :exit  Exit the REPL"
                    );
                    continue;
                }
                if trimmed_line == ":clear" {
                    history.clear();
                    last_yielded_count = 0;
                    let _ = writeln!(out, "State cleared.");
                    continue;
                }
                if trimmed_line == ":caps" {
                    let candidate = if history.is_empty() {
                        "Edition 2026.\n".to_string()
                    } else {
                        history.clone()
                    };
                    let unit = compile_source("<repl>", &candidate, OptLevel::None);
                    let checked = syla_sema::analyze(&unit.program);
                    let mut cap_names: Vec<&str> = checked
                        .declared_capabilities
                        .iter()
                        .map(|c| c.canonical_name())
                        .collect();
                    cap_names.sort_unstable();
                    let _ = writeln!(out, "Capabilities: {}", cap_names.join(", "));
                    continue;
                }
                if let Some(expr_str) = trimmed_line.strip_prefix(":type ") {
                    let expr_clean = expr_str.trim().trim_end_matches(&['.', ';'][..]);
                    let candidate = format!("{}\nYield {}.\n", history, expr_clean);
                    let unit = compile_source("<repl>", &candidate, OptLevel::None);
                    if unit.diagnostics.has_errors() {
                        let _ = write!(err, "{}", unit.diagnostics.render_all_human(&unit.source_map));
                    } else {
                        let checked = syla_sema::analyze(&unit.program);
                        let inferred = unit.program.statements.last().and_then(|s| {
                            if let syla_ast::StmtKind::Yield(e) = &s.kind {
                                checked.expr_types.get(&(e.span.start, e.span.end))
                            } else {
                                None
                            }
                        });
                        if let Some(ty) = inferred {
                            let _ = writeln!(out, "{}", ty);
                        } else {
                            let _ = writeln!(out, "Unit");
                        }
                    }
                    continue;
                }
                if trimmed_line == ":ir" || trimmed_line.starts_with(":ir ") {
                    let arg = trimmed_line.strip_prefix(":ir").unwrap_or("").trim();
                    let candidate = if arg.is_empty() {
                        if history.is_empty() {
                            "Edition 2026.\n".to_string()
                        } else {
                            history.clone()
                        }
                    } else {
                        format!("{}\n{}\n", history, repl_ensure_terminator(arg))
                    };
                    let unit = compile_source("<repl>", &candidate, OptLevel::Standard);
                    if unit.diagnostics.has_errors() {
                        let _ = write!(err, "{}", unit.diagnostics.render_all_human(&unit.source_map));
                    } else if let Some(ir) = unit.ir {
                        let _ = write!(out, "{}", ir.pretty_print());
                    }
                    continue;
                }
                let _ = writeln!(err, "Unknown REPL command `{}`. Type `:help`.", trimmed_line);
                continue;
            }
            if trimmed_line == ":clear" {
                buffer.clear();
                history.clear();
                last_yielded_count = 0;
                let _ = writeln!(out, "Buffer and state cleared.");
                continue;
            }
            buffer.push_str(&line);
            if repl_needs_more_input(&buffer) {
                continue;
            }
        }

        let trimmed = buffer.trim().to_string();
        buffer.clear();
        if trimmed.is_empty() {
            continue;
        }
        let stmt_chunk = repl_ensure_terminator(&trimmed);
        let candidate = format!("{}\n{}\n", history, stmt_chunk);
        let unit = compile_source("<repl>", &candidate, OptLevel::Standard);
        if unit.diagnostics.has_errors() {
            let _ = write!(err, "{}", unit.diagnostics.render_all_human(&unit.source_map));
            continue;
        }
        if let Some(ir) = unit.ir {
            match execute(&ir, RuntimePolicy::default(), false) {
                Ok(res) => {
                    for line_out in res.yielded.iter().skip(last_yielded_count) {
                        let _ = writeln!(out, "{}", line_out);
                    }
                    last_yielded_count = res.yielded.len();
                    if !trimmed.starts_with("Yield ")
                        && !trimmed.starts_with("yield ")
                        && !trimmed.starts_with("Print ")
                    {
                        history = candidate;
                    }
                }
                Err(e) => {
                    let _ = writeln!(err, "{}", e);
                }
            }
        }
    }
    0
}

fn cmd_assist(args: &[String]) -> i32 {
    if args.is_empty() {
        eprintln!("Usage: syla assist \"<instruction>\"");
        return 1;
    }
    let prompt = args.join(" ");
    let translator = OfflineRuleTranslator;
    match suggest_and_verify(&translator, &prompt) {
        Ok(res) => {
            println!("Suggested SYLA source:\n{}\n", res.candidate_source);
            println!("Deterministic compiler accepted: {}", res.compiler_accepted);
            if !res.diagnostics_summary.is_empty() {
                print!("{}", res.diagnostics_summary);
            }
            if res.compiler_accepted { 0 } else { 1 }
        }
        Err(e) => {
            eprintln!("{}", e);
            1
        }
    }
}

#[cfg(test)]
mod repl_tests {
    use super::run_repl_with_io;
    use std::io::Cursor;

    #[test]
    fn repl_supports_multiline_blocks_and_meta_commands() {
        let input = "\
fn add_two(a: Integer, b: Integer) -> Integer {
    return a + b.
}
:type add_two(10, 20)
Yield add_two(10, 20).
:caps
:ir add_two(1, 2)
:clear
:help
:quit
";
        let mut reader = Cursor::new(input.as_bytes());
        let mut out = Vec::new();
        let mut err = Vec::new();
        let code = run_repl_with_io(&mut reader, &mut out, &mut err);
        assert_eq!(code, 0);
        let stdout_s = String::from_utf8_lossy(&out);
        let stderr_s = String::from_utf8_lossy(&err);
        assert!(stderr_s.is_empty(), "Unexpected REPL stderr:\n{}", stderr_s);
        assert!(stdout_s.contains("....> "), "Expected multiline prompt, got:\n{}", stdout_s);
        assert!(stdout_s.contains("Integer"), "Expected :type output, got:\n{}", stdout_s);
        assert!(stdout_s.contains("30"), "Expected Yield output 30, got:\n{}", stdout_s);
        assert!(stdout_s.contains("Capabilities: Console"), "Expected :caps output");
        assert!(stdout_s.contains("fn add_two"), "Expected :ir output, got:\n{}", stdout_s);
        assert!(stdout_s.contains("State cleared."), "Expected :clear output");
    }
}
