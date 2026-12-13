//! Deterministic seeded zero-panic fuzz & robustness suite (M6 hardened).
//! Generates 2,600+ compiler inputs plus 1,500+ LSP JSON-RPC/framing inputs and
//! real CLI cache reader corruption permutations across lexer, parser, formatter,
//! sema, safety, IR, opt, IR verifier, WASM/C99/Native codegen, LSP JSON-RPC,
//! UTF-8/UTF-16 positions, and disk cache blobs (zero panics, bounded latency).

use std::fs;
use std::io::Cursor;
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

use syla_codegen::{c99, native, wasm};
use syla_diagnostics::SourceMap;
use syla_ir::lower;
use syla_ir::verify::verify as verify_ir;
use syla_lexer::{tokenize, tokenize_with_comments};
use syla_lsp::formatter::format_program_preserving_comments;
use syla_lsp::json::{JsonValue, parse_json};
use syla_lsp::position::{LineIndex, apply_content_changes};
use syla_lsp::{
    LspServerState, handle_message, handle_message_bytes, read_lsp_message, read_lsp_message_bytes,
};
use syla_opt::{OptLevel, optimize};
use syla_parser::{parse, parse_with_comments};
use syla_safety::verify;
use syla_sema::analyze;

struct SplitMix64(u64);

impl SplitMix64 {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e3779b97f4a7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d049bb133111eb);
        z ^ (z >> 31)
    }

    fn range(&mut self, bound: usize) -> usize {
        if bound == 0 {
            0
        } else {
            (self.next() as usize) % bound
        }
    }
}

fn run_pipeline_no_panic(
    idx: usize,
    src: &str,
    rng: &mut SplitMix64,
    lsp_state: &mut LspServerState,
) {
    let mut sm = SourceMap::new();
    let fid = sm.add_file(format!("fuzz_{}.syla", idx), src);
    let (toks, lex_diags) = tokenize(fid, src);
    let parsed = parse(&toks);

    let (ctoks, clex_diags, comments) = tokenize_with_comments(fid, src);
    let cparsed = parse_with_comments(&ctoks, comments);
    if clex_diags.is_empty() && cparsed.diagnostics.is_empty() {
        let _formatted = format_program_preserving_comments(&cparsed.program);
    }

    if lex_diags.is_empty() && parsed.diagnostics.is_empty() {
        let checked = analyze(&parsed.program);
        if !checked
            .diagnostics
            .iter()
            .any(|d| matches!(d.severity, syla_diagnostics::Severity::Error))
        {
            let safety = verify(&checked);
            if safety.diagnostics.is_empty() {
                let mut ir = lower(&checked);
                optimize(&mut ir, OptLevel::Standard);
                let _verified = verify_ir(&ir);
                let _wasm = wasm::emit_wasm_binary(&ir);
                let _wat = wasm::emit_wat(&ir);
                let _c99 = c99::emit_c99(&ir);
                let _rust = native::emit_rust(&ir);
            }
        }
    }

    // Exercise LSP analysis + hover + definition + completion + formatting + codeAction + rename periodically
    if idx.is_multiple_of(8) {
        let uri = format!("file:///fuzz_{}.syla", idx);
        let open_msg = JsonValue::object([
            ("jsonrpc", JsonValue::String("2.0".into())),
            ("method", JsonValue::String("textDocument/didOpen".into())),
            (
                "params",
                JsonValue::object([(
                    "textDocument",
                    JsonValue::object([
                        ("uri", JsonValue::String(uri.clone())),
                        ("languageId", JsonValue::String("syla".into())),
                        ("version", JsonValue::Int(1)),
                        ("text", JsonValue::String(src.into())),
                    ]),
                )]),
            ),
        ])
        .to_string();
        let _ = handle_message(lsp_state, &open_msg);

        let line = rng.range(12) as i64;
        let col = rng.range(36) as i64;
        let pos = JsonValue::object([
            ("line", JsonValue::Int(line)),
            ("character", JsonValue::Int(col)),
        ]);
        for (req_id, method) in [
            (10, "textDocument/hover"),
            (11, "textDocument/definition"),
            (12, "textDocument/completion"),
            (13, "textDocument/references"),
        ] {
            let msg = JsonValue::object([
                ("jsonrpc", JsonValue::String("2.0".into())),
                ("id", JsonValue::Int(req_id)),
                ("method", JsonValue::String(method.into())),
                (
                    "params",
                    JsonValue::object([
                        (
                            "textDocument",
                            JsonValue::object([("uri", JsonValue::String(uri.clone()))]),
                        ),
                        ("position", pos.clone()),
                    ]),
                ),
            ])
            .to_string();
            let _ = handle_message(lsp_state, &msg);
        }

        let fmt_msg = JsonValue::object([
            ("jsonrpc", JsonValue::String("2.0".into())),
            ("id", JsonValue::Int(14)),
            ("method", JsonValue::String("textDocument/formatting".into())),
            (
                "params",
                JsonValue::object([(
                    "textDocument",
                    JsonValue::object([("uri", JsonValue::String(uri.clone()))]),
                )]),
            ),
        ])
        .to_string();
        let _ = handle_message(lsp_state, &fmt_msg);

        let doc_sym_msg = JsonValue::object([
            ("jsonrpc", JsonValue::String("2.0".into())),
            ("id", JsonValue::Int(15)),
            ("method", JsonValue::String("textDocument/documentSymbol".into())),
            (
                "params",
                JsonValue::object([(
                    "textDocument",
                    JsonValue::object([("uri", JsonValue::String(uri.clone()))]),
                )]),
            ),
        ])
        .to_string();
        let _ = handle_message(lsp_state, &doc_sym_msg);

        let inc_msg = JsonValue::object([
            ("jsonrpc", JsonValue::String("2.0".into())),
            ("method", JsonValue::String("textDocument/didChange".into())),
            (
                "params",
                JsonValue::object([
                    (
                        "textDocument",
                        JsonValue::object([
                            ("uri", JsonValue::String(uri.clone())),
                            ("version", JsonValue::Int(2)),
                        ]),
                    ),
                    (
                        "contentChanges",
                        JsonValue::Array(vec![JsonValue::object([
                            (
                                "range",
                                JsonValue::object([
                                    ("start", pos.clone()),
                                    ("end", pos),
                                ]),
                            ),
                            ("text", JsonValue::String("x.".into())),
                        ])]),
                    ),
                ]),
            ),
        ])
        .to_string();
        let _ = handle_message(lsp_state, &inc_msg);

        let close_msg = JsonValue::object([
            ("jsonrpc", JsonValue::String("2.0".into())),
            ("method", JsonValue::String("textDocument/didClose".into())),
            (
                "params",
                JsonValue::object([(
                    "textDocument",
                    JsonValue::object([("uri", JsonValue::String(uri))]),
                )]),
            ),
        ])
        .to_string();
        let _ = handle_message(lsp_state, &close_msg);
    }
}

#[test]
fn deterministic_zero_panic_compiler_and_lsp_fuzz_suite() {
    let seeds = [
        "Edition 2026.\nLet x be 1 + 2 * 3.\nYield x.\n",
        "Define function f(a: Integer) returning Integer: If a > 0 then: Return f(a - 1). End. Return 0. End.\nYield f(3).\n",
        "Define record R with v: String End.\nLet r be R { v: \"héllo 🌍\" }.\nYield r.v.\n",
        "Define choice C with A(Integer), B End.\nMatch C::A(7): case C::A(v) => Yield v. case C::B => Yield 0. End.\n",
        "Let m be {\"k\": [1, 2, 3]}.\nLet view be Borrow m.\nYield view.\n",
        "Extern \"C\" from \"lib\" fn foo(a: Integer) -> Text.\nRequire capability Ffi, Process.\n",
        "Use extension \"finance\" version \"1.0\".\nExtend grammar rule \"double <x>\" => x * 2.\n",
        "fn g(x) { let y = if x > 0 then x else -x. return y?. }\n",
        "trait S { fn score(self) -> Integer. }\nrecord Box { v: Integer, }\nimpl S for Box { fn score(self) -> Integer { return self.v. } }\nYield Box { v: 4 }.score().\n",
        "fn id<T>(x: T) -> T { return x. }\nlet f = fn(a: Integer) -> Integer { return a + 1. }.\nYield id(f(9)).\n",
        "Use module math.\nLet y be math::sqrt(16.0).\nYield y.\n",
    ];

    let fragments = [
        "Let ", "Calculate ", "Set ", "Yield ", "Return ", "If ", "Else: ", "End.",
        "Define ", "record ", "choice ", "trait ", "function ", "fn ", "impl ", "Match ", "case ",
        "For ", "While ", "Repeat ", "times:", "do:", "from ", "to ", "inclusive ",
        "Borrow ", "Mutably borrow ", "Clone ", "Move ", "Await ", "spawn ", "Extern ",
        "Use module ", "Use extension ", "Require capability ", "PythonHost",
        ".", ";", ":", "::", ",", "(", ")", "{", "}", "[", "]", "=>", "->", "|>",
        "+", "-", "*", "/", "%", "**", "==", "!=", "<=", ">=", "&&", "||", "!", "?",
        "\"unterminated", "\"esc\\n\\t\\\"\"", "'\\n'", "'x'", "0xDEADBEEF", "0b101010",
        "999999999999999999999999999999", "1.2.3.4", "-3.14e-2.", "..", "a.b.c.",
        "/* unterminated", "// comment\n", "🦀", "é", "\0", "\r\n", "\t",
        "the quick brown fox", "be", "as", "equals", "is equal to", "divided by",
    ];

    let mut rng = SplitMix64(0x5A1E_F002_2026_0001);
    let mut lsp_state = LspServerState::default();
    let start = Instant::now();

    let total_cases = 2600usize;
    for i in 0..total_cases {
        let case_src = match i % 5 {
            // 0: Mutated seed corpus (byte-level / token-level splicing)
            0 => {
                let base = seeds[rng.range(seeds.len())];
                let mut chars: Vec<char> = base.chars().collect();
                let edits = 1 + rng.range(6);
                for _ in 0..edits {
                    if chars.is_empty() {
                        break;
                    }
                    let pos = rng.range(chars.len());
                    match rng.range(3) {
                        0 => {
                            let frag: Vec<char> = fragments[rng.range(fragments.len())].chars().collect();
                            chars.splice(pos..pos, frag);
                        }
                        1 => {
                            chars.remove(pos);
                        }
                        _ => {
                            chars[pos] = fragments[rng.range(fragments.len())].chars().next().unwrap_or('.');
                        }
                    }
                }
                chars.into_iter().collect::<String>()
            }
            // 1: Truncated prefixes along arbitrary Unicode scalar boundaries
            1 => {
                let base = seeds[rng.range(seeds.len())];
                let chars: Vec<char> = base.chars().collect();
                let take = rng.range(chars.len() + 1);
                chars.into_iter().take(take).collect()
            }
            // 2: Deeply nested expressions / parentheses / lists / blocks (up to depth 120)
            2 => {
                let depth = 10 + rng.range(110);
                let mut s = String::from("Edition 2026.\nLet x be ");
                match rng.range(3) {
                    0 => {
                        for _ in 0..depth {
                            s.push('(');
                        }
                        s.push_str("1 + 2");
                        for _ in 0..depth {
                            s.push(')');
                        }
                    }
                    1 => {
                        for _ in 0..depth {
                            s.push('[');
                        }
                        s.push('1');
                        for _ in 0..depth {
                            s.push(']');
                        }
                    }
                    _ => {
                        for _ in 0..depth {
                            s.push_str("if true then ");
                        }
                        s.push('1');
                        for _ in 0..depth {
                            s.push_str(" else 2");
                        }
                    }
                }
                s.push_str(".\nYield x.\n");
                s
            }
            // 3: Pathological dot & numeric edge combinations
            3 => {
                let n = 4 + rng.range(18);
                let mut s = String::new();
                for _ in 0..n {
                    s.push_str(fragments[rng.range(fragments.len())]);
                }
                s
            }
            // 4: Arbitrary English + symbolic hybrid sentences + Unicode
            _ => {
                let count = 3 + rng.range(24);
                let mut s = String::new();
                for _ in 0..count {
                    s.push_str(fragments[rng.range(fragments.len())]);
                    if rng.range(3) == 0 {
                        s.push(' ');
                    }
                }
                s
            }
        };

        run_pipeline_no_panic(i, &case_src, &mut rng, &mut lsp_state);
    }

    let elapsed = start.elapsed();
    assert!(
        elapsed.as_secs_f64() < 30.0,
        "Fuzz suite exceeded bounded runtime budget: {:.2}s for {} inputs",
        elapsed.as_secs_f64(),
        total_cases
    );
}

#[test]
fn fuzz_lsp_json_rpc_framing_and_positions() {
    let mut rng = SplitMix64(0x15F_2026_0002);
    let mut state = LspServerState::new();
    let start = Instant::now();

    let json_seeds: [&[u8]; 8] = [
        b"{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"initialize\",\"params\":{}}",
        b"{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"textDocument/hover\",\"params\":{\"textDocument\":{\"uri\":\"file:///x.syla\"},\"position\":{\"line\":0,\"character\":0}}}",
        b"{\"text\":\"\\u12\xf0\x9f\xa6\x80\"}",
        b"{\"a\":\"\\uD800\\uZZZZ\"}",
        b"{\"method\":\xff\xfe\xfd}",
        b"[[[[[[[[[[[[[[[[[[[[1]]]]]]]]]]]]]]]]]]]]",
        b"1e999999999999999999",
        b"",
    ];

    for i in 0..1500usize {
        let mut raw = json_seeds[rng.range(json_seeds.len())].to_vec();
        match i % 5 {
            0 => {
                // Random byte mutations + invalid UTF-8 bytes
                let edits = 1 + rng.range(6);
                for _ in 0..edits {
                    let b = (rng.next() & 0xff) as u8;
                    if raw.is_empty() || rng.range(2) == 0 {
                        let p = rng.range(raw.len() + 1);
                        raw.insert(p, b);
                    } else {
                        let p = rng.range(raw.len());
                        raw[p] = b;
                    }
                }
            }
            1 => {
                // Deep JSON nesting exceeding MAX_JSON_DEPTH
                let depth = 260 + rng.range(64);
                raw = vec![b'['; depth];
                raw.push(b'0');
                raw.extend(vec![b']'; depth]);
            }
            2 => {
                // Framing torture tests
                let header = match rng.range(6) {
                    0 => "Content-Length: 999999999999\r\n\r\n{}".as_bytes().to_vec(),
                    1 => "Content-Length: -1\r\n\r\n{}".as_bytes().to_vec(),
                    2 => format!("X-Long: {}\r\n\r\n{{}}", "A".repeat(20_000)).into_bytes(),
                    3 => b"Content-Length: 20\r\n\r\n{\"json".to_vec(),
                    4 => b"No-Content-Length: 1\r\n\r\n{}".to_vec(),
                    _ => {
                        let mut frame = format!("Content-Length: {}\r\n\r\n", raw.len()).into_bytes();
                        frame.extend_from_slice(&raw);
                        frame
                    }
                };
                let mut cur1 = Cursor::new(header.clone());
                let _ = read_lsp_message(&mut cur1);
                let mut cur2 = Cursor::new(header);
                let _ = read_lsp_message_bytes(&mut cur2);
            }
            3 => {
                // Random UTF-16 & byte boundary positions
                let sample = "Edition 2026.\nLet 🦀 be \"é😀a\".\nYield 🦀.\n";
                let idx = LineIndex::new(sample);
                let off = rng.range(sample.len() + 20);
                let _pos = idx.offset_to_position(sample, off);
                let line = rng.range(8) as u32;
                let ch = rng.range(40) as u32;
                let _o = idx.position_to_offset(
                    sample,
                    syla_lsp::position::LspPosition {
                        line,
                        character: ch,
                    },
                );
                let chg = JsonValue::object([
                    (
                        "range",
                        JsonValue::object([
                            (
                                "start",
                                JsonValue::object([
                                    ("line", JsonValue::Int(rng.range(6) as i64)),
                                    ("character", JsonValue::Int(rng.range(25) as i64)),
                                ]),
                            ),
                            (
                                "end",
                                JsonValue::object([
                                    ("line", JsonValue::Int(rng.range(6) as i64)),
                                    ("character", JsonValue::Int(rng.range(25) as i64)),
                                ]),
                            ),
                        ]),
                    ),
                    ("text", JsonValue::String("Z".into())),
                ]);
                let _ = apply_content_changes(sample, &[chg]);
            }
            _ => {
                let s = String::from_utf8_lossy(&raw).into_owned();
                let _ = parse_json(&s);
            }
        }

        let _ = handle_message_bytes(&mut state, &raw);
    }

    assert!(start.elapsed().as_secs_f64() < 15.0);
}

#[test]
fn fuzz_cli_cache_reader_zero_panic() {
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let dir = std::env::temp_dir().join(format!(
        "syla_fuzz_cache_cli_{}_{}",
        std::process::id(),
        SEQ.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    fs::write(
        dir.join("syla.toml"),
        "[package]\nname = \"cache_fuzz\"\nversion = \"0.1.0\"\nedition = \"2026\"\n",
    )
    .unwrap();
    fs::write(
        dir.join("helper.syla"),
        "Edition 2026.\npublic fn add1(x: Integer) -> Integer { return x + 1. }\n",
    )
    .unwrap();
    let main_path = dir.join("main.syla");
    fs::write(
        &main_path,
        "Edition 2026.\nUse module helper.\nYield add1(41).\n",
    )
    .unwrap();

    let syla = env!("CARGO_BIN_EXE_syla");
    let warm = Command::new(syla)
        .current_dir(&dir)
        .args(["build", "main.syla", "--target", "wasm", "-o", "out.wasm"])
        .output()
        .unwrap();
    assert!(warm.status.success(), "{:?}", String::from_utf8_lossy(&warm.stderr));

    let cache_dir = dir.join(".syla-cache");
    let modules_dir = cache_dir.join("modules");
    let mut targets = Vec::new();
    for entry in fs::read_dir(&cache_dir).into_iter().flatten().flatten() {
        if entry.path().is_file() {
            targets.push(entry.path());
        }
    }
    for entry in fs::read_dir(&modules_dir).into_iter().flatten().flatten() {
        if entry.path().is_file() {
            targets.push(entry.path());
        }
    }
    assert!(!targets.is_empty(), "expected seeded cache files");

    let mut rng = SplitMix64(0xCACE_B10B_2026);
    let start = Instant::now();
    for i in 0..24usize {
        let p = &targets[i % targets.len()];
        let payload: Vec<u8> = match i % 4 {
            0 => b"CORRUPT_HEADER\xff\xfe\x00\x01".to_vec(),
            1 => b"schema=999\ntransitive_hash=../../etc/passwd\ndep=../escape\n".to_vec(),
            2 => {
                let mut v = vec![0u8; 48];
                for b in &mut v {
                    *b = (rng.next() & 0xff) as u8;
                }
                v
            }
            _ => Vec::new(),
        };
        fs::write(p, payload).unwrap();

        let info = Command::new(syla)
            .current_dir(&dir)
            .args(["cache", "info"])
            .output()
            .unwrap();
        let info_err = String::from_utf8_lossy(&info.stderr);
        assert!(
            !info_err.contains("panicked at"),
            "`syla cache info` panicked: {}",
            info_err
        );

        let chk = Command::new(syla)
            .current_dir(&dir)
            .args(["check", "main.syla"])
            .output()
            .unwrap();
        let chk_err = String::from_utf8_lossy(&chk.stderr);
        assert!(
            !chk_err.contains("panicked at"),
            "`syla check` panicked: {}",
            chk_err
        );
        assert!(
            chk.status.success(),
            "`syla check` should recover cleanly from corrupt cache item {}: {}",
            i,
            chk_err
        );
    }

    assert!(start.elapsed().as_secs_f64() < 30.0);
    let _ = fs::remove_dir_all(&dir);
}
