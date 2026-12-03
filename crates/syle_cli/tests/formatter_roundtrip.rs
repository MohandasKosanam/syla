//! SYLA-002 Phase 11: formatter idempotence and semantic round trips.
//!
//! `syle fmt` formats through the AST, which carries no comment trivia. Rather
//! than silently deleting comments, the CLI refuses to format commented sources
//! unless `--strip-comments` is passed. For comment-free sources the formatter
//! must be idempotent and must preserve both canonical IR and program output.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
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

fn fmt(path: &Path, strip_comments: bool) -> std::process::Output {
    let mut args = vec!["fmt".to_string(), path.to_str().unwrap().to_string()];
    if strip_comments {
        args.push("--strip-comments".to_string());
    }
    Command::new(syle_bin())
        .args(&args)
        .output()
        .expect("spawn fmt")
}

fn emit_ir(path: &Path) -> Vec<String> {
    let out = Command::new(syle_bin())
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
    let out = Command::new(syle_bin())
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
        } else if src.extension().and_then(|e| e.to_str()) == Some("syl") {
            fs::copy(&src, &dst).expect("copy example");
        }
    }
}

fn syl_sources(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(dir).expect("read dir").flatten() {
        let path = entry.path();
        if path.is_dir() {
            syl_sources(&path, out);
        } else if path.extension().and_then(|e| e.to_str()) == Some("syl") {
            out.push(path);
        }
    }
}

#[test]
fn formatter_is_idempotent_and_preserves_semantics() {
    let dir = work_dir("fmt_roundtrip");
    // Format a working copy so sibling module imports still resolve.
    let copy = dir.join("examples");
    copy_tree(&repo_root().join("examples"), &copy);

    let mut sources = Vec::new();
    syl_sources(&copy, &mut sources);
    sources.sort();
    assert!(sources.len() >= 20, "expected the example corpus to be copied");

    let mut checked = 0;
    for formatted_path in sources {
        let relative = formatted_path.strip_prefix(&copy).unwrap().to_path_buf();
        let original = repo_root().join("examples").join(&relative);
        let name = relative.display().to_string();

        let ir_before = emit_ir(&original);
        let output_before = run(&original);

        let first = fmt(&formatted_path, true);
        assert!(
            first.status.success(),
            "fmt failed for `{}`: {}",
            name,
            String::from_utf8_lossy(&first.stderr)
        );
        let formatted = fs::read_to_string(&formatted_path).unwrap();

        // Idempotence: formatting the formatted output is a fixed point.
        let second = fmt(&formatted_path, true);
        assert!(
            second.status.success(),
            "second fmt failed for `{}`: {}",
            name,
            String::from_utf8_lossy(&second.stderr)
        );
        let reformatted = fs::read_to_string(&formatted_path).unwrap();
        assert_eq!(
            formatted, reformatted,
            "formatter is not idempotent for `{}`",
            name
        );

        // Semantic round trip: identical canonical IR and identical output.
        assert_eq!(
            ir_before,
            emit_ir(&formatted_path),
            "formatting changed the IR of `{}`",
            name
        );
        assert_eq!(
            output_before,
            run(&formatted_path),
            "formatting changed the behavior of `{}`",
            name
        );
        checked += 1;
    }
    assert!(checked >= 20, "expected to check the whole example corpus");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn formatter_refuses_to_silently_drop_comments() {
    let dir = work_dir("fmt_comments");
    let path = dir.join("commented.syl");
    fs::write(
        &path,
        "Edition 2026.\n// important rationale\nYield 1.\n",
    )
    .expect("write commented source");

    let refused = fmt(&path, false);
    assert!(
        !refused.status.success(),
        "commented sources must not be silently rewritten"
    );
    let rendered = String::from_utf8_lossy(&refused.stderr).to_string();
    assert!(
        rendered.contains("cannot yet preserve comments"),
        "expected an explicit explanation, got: {}",
        rendered
    );
    assert_eq!(
        fs::read_to_string(&path).unwrap(),
        "Edition 2026.\n// important rationale\nYield 1.\n",
        "a refused format must leave the file untouched"
    );

    let stripped = fmt(&path, true);
    assert!(stripped.status.success());
    let text = String::from_utf8_lossy(&stripped.stdout);
    assert!(!text.contains("important rationale"));
    assert!(text.contains("Yield 1."));

    let _ = fs::remove_dir_all(&dir);
}
