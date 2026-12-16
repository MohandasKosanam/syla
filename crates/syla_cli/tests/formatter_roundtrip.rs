//! SYLA-003 Phase 7: lossless source formatting.
//!
//! `syla fmt` preserves every comment verbatim, is idempotent, keeps canonical
//! IR and program output identical, refuses style conversion when that would drop
//! comments, and never overwrites the original file when validation fails.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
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

fn fmt_with(path: &Path, extra: &[&str]) -> std::process::Output {
    let mut args = vec!["fmt".to_string(), path.to_str().unwrap().to_string()];
    args.extend(extra.iter().map(|s| s.to_string()));
    Command::new(syla_bin())
        .args(&args)
        .output()
        .expect("spawn fmt")
}

fn fmt(path: &Path) -> std::process::Output {
    fmt_with(path, &[])
}

/// Comment texts captured by the real lexer, so the assertion cannot drift from
/// the language definition.
fn comments_of(source: &str) -> Vec<String> {
    let (_, _, comments) =
        syla_lexer::tokenize_with_comments(syla_diagnostics::FileId(0), source);
    comments.into_iter().map(|c| c.text).collect()
}

fn emit_ir(path: &Path) -> Vec<String> {
    let out = Command::new(syla_bin())
        .args(["emit", "ir", path.to_str().unwrap()])
        .output()
        .expect("spawn emit ir");
    assert!(
        out.status.success(),
        "emit ir failed for {}: {}",
        path.display(),
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout)
        .replace("\r\n", "\n")
        .lines()
        .map(|l| l.to_string())
        .collect()
}

fn run(path: &Path) -> Vec<String> {
    let out = Command::new(syla_bin())
        .args(["run", path.to_str().unwrap()])
        .output()
        .expect("spawn run");
    assert!(
        out.status.success(),
        "run failed for {}: {}",
        path.display(),
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout)
        .replace("\r\n", "\n")
        .lines()
        .map(|l| l.to_string())
        .collect()
}

fn copy_tree(from: &Path, to: &Path) {
    fs::create_dir_all(to).expect("create copy dir");
    for entry in fs::read_dir(from).expect("read source tree").flatten() {
        let src = entry.path();
        let dst = to.join(entry.file_name());
        if src.is_dir() {
            copy_tree(&src, &dst);
        } else if src.extension().and_then(|e| e.to_str()) == Some("syla") {
            fs::copy(&src, &dst).expect("copy example");
        }
    }
}

fn syl_sources(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(dir).expect("read dir").flatten() {
        let path = entry.path();
        if path.is_dir() {
            syl_sources(&path, out);
        } else if path.extension().and_then(|e| e.to_str()) == Some("syla") {
            out.push(path);
        }
    }
}

#[test]
fn formatter_preserves_comments_idempotently_and_keeps_semantics() {
    let dir = work_dir("fmt_roundtrip");
    // Format a working copy so sibling module imports still resolve, and
    // write the actual formatter output into a separate copy so IR and
    // execution checks run on real formatted source.
    let copy = dir.join("examples");
    let formatted_copy = dir.join("formatted");
    copy_tree(&repo_root().join("examples"), &copy);
    copy_tree(&repo_root().join("examples"), &formatted_copy);

    let mut sources = Vec::new();
    syl_sources(&copy, &mut sources);
    sources.sort();
    assert!(sources.len() >= 20, "expected the example corpus to be copied");

    let mut checked = 0;
    let mut commented = 0;
    for formatted_path in sources {
        let relative = formatted_path.strip_prefix(&copy).unwrap().to_path_buf();
        let original = repo_root().join("examples").join(&relative);
        let name = relative.display().to_string();

        let ir_before = emit_ir(&original);
        let output_before = run(&original);
        let original_comments = comments_of(&fs::read_to_string(&original).unwrap());

        let first = fmt(&formatted_path);
        assert!(
            first.status.success(),
            "fmt failed for `{}`: {}",
            name,
            String::from_utf8_lossy(&first.stderr)
        );
        let formatted = String::from_utf8_lossy(&first.stdout).to_string();
        let out_path = formatted_copy.join(&relative);
        fs::write(&out_path, &formatted).expect("write formatted example");

        // Every comment survives, verbatim and in order.
        assert_eq!(
            comments_of(&formatted),
            original_comments,
            "comments changed or were lost for `{}`",
            name
        );
        if !original_comments.is_empty() {
            commented += 1;
        }

        // Idempotence: formatting the formatted output is a fixed point.
        let second = fmt(&out_path);
        assert!(
            second.status.success(),
            "second fmt failed for `{}`: {}",
            name,
            String::from_utf8_lossy(&second.stderr)
        );
        let reformatted = String::from_utf8_lossy(&second.stdout).to_string();
        assert_eq!(
            formatted, reformatted,
            "formatter is not idempotent for `{}`",
            name
        );

        // Semantic round trip: identical canonical IR and identical output.
        assert_eq!(
            ir_before,
            emit_ir(&out_path),
            "formatting changed the IR of `{}`",
            name
        );
        assert_eq!(
            output_before,
            run(&out_path),
            "formatting changed the behavior of `{}`",
            name
        );
        checked += 1;
    }
    assert!(checked >= 20, "expected to check the whole example corpus");
    assert!(
        commented >= 10,
        "expected the corpus to exercise comments (found {})",
        commented
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn formatter_places_nested_and_trailing_comments_on_their_constructs() {
    let dir = work_dir("fmt_comments");
    let path = dir.join("nested.syla");
    let src = "\
# file header
Edition 2026.

// docs for greet
fn greet(name: String) -> String {
    // inside the body
    return \"hi \" + name. // trailing on return
}
/* block note */
Yield greet(\"Ada\"). // trailing on yield
";
    fs::write(&path, src).expect("write commented source");

    let out = fmt(&path);
    assert!(
        out.status.success(),
        "fmt must accept commented sources: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let formatted = String::from_utf8_lossy(&out.stdout).to_string();

    for comment in comments_of(src) {
        assert!(
            formatted.contains(&comment),
            "comment `{}` was lost:\n{}",
            comment,
            formatted
        );
    }
    // Nested body comment keeps its block indentation, and trailing comments stay
    // on the line of the construct they annotate.
    let body_line = formatted
        .lines()
        .find(|l| l.trim_start().starts_with("// inside the body"))
        .expect("body comment present");
    assert!(
        body_line.starts_with("    //"),
        "body comment lost its indentation: {:?}",
        body_line
    );
    assert!(
        formatted
            .lines()
            .any(|l| l.trim_end().ends_with("Return \"hi \" + name. // trailing on return")),
        "trailing comment moved off its statement:\n{}",
        formatted
    );

    // The formatted source still runs identically.
    let original_run = run(&path);
    let formatted_path = dir.join("nested_formatted.syla");
    fs::write(&formatted_path, &formatted).unwrap();
    assert_eq!(original_run, run(&formatted_path));

    // A second format is a fixed point.
    let again = fmt(&formatted_path);
    assert!(again.status.success());
    assert_eq!(
        formatted,
        String::from_utf8_lossy(&again.stdout).to_string()
    );

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn formatter_refuses_style_conversion_that_would_drop_comments() {
    let dir = work_dir("fmt_style");
    let path = dir.join("commented.syla");
    let src = "Edition 2026.\n// important rationale\nYield 1.\n";
    fs::write(&path, src).expect("write commented source");

    let refused = fmt_with(&path, &["--style", "conventional"]);
    assert!(
        !refused.status.success(),
        "style conversion must not silently drop comments"
    );
    let rendered = String::from_utf8_lossy(&refused.stderr).to_string();
    assert!(
        rendered.contains("does not preserve comments"),
        "expected an explicit explanation, got: {}",
        rendered
    );
    assert_eq!(
        fs::read_to_string(&path).unwrap(),
        src,
        "a refused format must leave the file untouched"
    );

    let stripped = fmt_with(&path, &["--strip-comments"]);
    assert!(stripped.status.success());
    let text = String::from_utf8_lossy(&stripped.stdout);
    assert!(!text.contains("important rationale"));
    assert!(text.contains("Yield 1."));

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn formatter_never_overwrites_malformed_source() {
    let dir = work_dir("fmt_malformed");
    let path = dir.join("broken.syla");
    let src = "Edition 2026.\nlet x = .\n// note\n";
    fs::write(&path, src).expect("write malformed source");

    let out = fmt_with(&path, &["--write"]);
    assert!(!out.status.success(), "malformed source must not format");
    assert_eq!(
        fs::read_to_string(&path).unwrap(),
        src,
        "failed formatting must not modify the source file"
    );

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn formatter_write_back_is_validated_and_publishes_comments() {
    let dir = work_dir("fmt_write");
    let path = dir.join("app.syla");
    fs::write(
        &path,
        "Edition 2026.\n// keep me\nlet price = 10.\nlet qty = 3.\nYield price * qty. // total\n",
    )
    .expect("write source");

    let out = fmt_with(&path, &["--write"]);
    assert!(
        out.status.success(),
        "fmt --write failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let published = fs::read_to_string(&path).unwrap();
    assert_eq!(comments_of(&published).len(), 2);
    assert!(published.contains("keep me"));
    assert!(!dir.join("app.syla.fmt.tmp").exists(), "staging file left behind");
    assert_eq!(run(&path), vec!["30"]);

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn formatter_write_on_module_using_file_is_idempotent_and_preserves_import() {
    let dir = work_dir("fmt_module");
    fs::write(
        dir.join("helpers.syla"),
        "Edition 2026.\nModule Helpers.\n\nDefine function square_int(n: Integer) returning Integer:\n    Return n * n.\nEnd.\n",
    )
    .unwrap();
    let main = dir.join("main.syla");
    let original = "Edition 2026.\nUse module helpers.\n\nYield square_int(9).\n";
    fs::write(&main, original).unwrap();

    let first = fmt_with(&main, &["--write"]);
    assert!(
        first.status.success(),
        "fmt --write failed: {}",
        String::from_utf8_lossy(&first.stderr)
    );
    let pass1 = fs::read_to_string(&main).unwrap();
    assert!(pass1.contains("Use module helpers"), "module import lost:\n{pass1}");
    assert!(!pass1.contains("Module Helpers"), "imported module source was inlined:\n{pass1}");
    assert_eq!(run(&main), vec!["81"]);

    let second = fmt_with(&main, &["--write"]);
    assert!(
        second.status.success(),
        "second fmt --write failed: {}",
        String::from_utf8_lossy(&second.stderr)
    );
    let pass2 = fs::read_to_string(&main).unwrap();
    assert_eq!(pass1, pass2, "fmt --write is not idempotent for a module-using file");
    assert_eq!(run(&main), vec!["81"]);
    let _ = fs::remove_dir_all(&dir);
}
