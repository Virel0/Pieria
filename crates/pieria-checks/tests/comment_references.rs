//! Comments say what the code does and why, in their own words. They don't send the reader to
//! the issue tracker or a plan for it: an issue number (`#123`), a step of a plan ("step 10a")
//! or a numbered decision ("decision 37") is history, and git keeps that. Checked in every
//! Rust file of every crate.

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "a test stops at the first surprise"
)]

use std::path::{Path, PathBuf};

/// The first citation of an issue, a step of a plan or a decision in `text`, if any. Issue
/// numbers never start with 0, so a colour such as `#000` isn't one.
fn cites(text: &str) -> Option<String> {
    let words: Vec<&str> = text.split_whitespace().collect();
    for (i, word) in words.iter().enumerate() {
        let bare = word.trim_matches(|c: char| !c.is_alphanumeric() && c != '#');
        if let Some(number) = bare.strip_prefix('#')
            && !number.is_empty()
            && number.len() <= 4
            && !number.starts_with('0')
            && number.chars().all(|c| c.is_ascii_digit())
        {
            return Some(bare.to_owned());
        }
        let lower = bare.to_lowercase();
        if matches!(lower.as_str(), "step" | "steps" | "decision" | "decisions")
            && let Some(next) = words.get(i + 1)
        {
            let next = next.trim_matches(|c: char| !c.is_alphanumeric());
            let digits = next.trim_end_matches(|c: char| c.is_ascii_lowercase());
            if !digits.is_empty() && digits.chars().all(|c| c.is_ascii_digit()) {
                return Some(format!("{bare} {next}"));
            }
        }
    }
    None
}

/// The comment text on each line of a Rust file, with its line number: `//` comments (after
/// whitespace or at the start, so a URL's `//` inside a string isn't one) and `/* … */` blocks,
/// whatever they share a line with.
fn comments(text: &str) -> Vec<(usize, String)> {
    let mut found = Vec::new();
    let mut in_block = false;
    for (n, line) in text.lines().enumerate() {
        let mut rest = line;
        loop {
            if in_block {
                match rest.find("*/") {
                    Some(at) => {
                        found.push((n + 1, rest[..at].to_owned()));
                        rest = &rest[at + 2..];
                        in_block = false;
                    }
                    None => {
                        found.push((n + 1, rest.to_owned()));
                        break;
                    }
                }
            }
            let line_comment = rest
                .match_indices("//")
                .find(|(at, _)| *at == 0 || rest[..*at].ends_with(char::is_whitespace))
                .map(|(at, _)| at);
            match (line_comment, rest.find("/*")) {
                (Some(c), Some(o)) if c < o => {
                    found.push((n + 1, rest[c..].to_owned()));
                    break;
                }
                (_, Some(o)) => {
                    rest = &rest[o + 2..];
                    in_block = true;
                }
                (Some(c), None) => {
                    found.push((n + 1, rest[c..].to_owned()));
                    break;
                }
                (None, None) => break,
            }
        }
    }
    found
}

/// Every Rust file under `dir`.
fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            rust_files(&path, out);
        } else if path.extension().is_some_and(|e| e == "rs") {
            out.push(path);
        }
    }
}

#[test]
fn comments_cite_no_issue_step_or_decision() {
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let mut files = Vec::new();
    rust_files(&crates, &mut files);
    // This file quotes citations on purpose, to test the check.
    let this = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/comment_references.rs");
    files.retain(|p| p.canonicalize().ok() != this.canonicalize().ok());
    assert!(!files.is_empty(), "found no sources: the walk is wrong");
    let mut wrong = Vec::new();
    for path in &files {
        let text = std::fs::read_to_string(path).unwrap();
        for (line, comment) in comments(&text) {
            if let Some(citation) = cites(&comment) {
                wrong.push(format!("{}:{line}: {citation}", path.display()));
            }
        }
    }
    assert!(
        wrong.is_empty(),
        "\ncomments that cite an issue, step or decision instead of saying why:\n{}",
        wrong.join("\n")
    );
}

#[test]
fn finds_citations_only_in_comments() {
    assert_eq!(cites("as #98 asked").as_deref(), Some("#98"));
    assert_eq!(cites("(step 10a)").as_deref(), Some("step 10a"));
    assert_eq!(cites("see decision 37.").as_deref(), Some("decision 37"));
    assert_eq!(cites("in steps of five; colour #fff"), None);
    assert_eq!(
        cites("pure black (#000)"),
        None,
        "issue numbers never start with 0"
    );
    let rust = "let url = \"https://x/#1\"; // fetched once\n/* kept (#12) */ let a = 1;\n";
    let found: Vec<String> = comments(rust).into_iter().map(|(_, c)| c).collect();
    assert_eq!(
        found,
        vec!["// fetched once".to_owned(), " kept (#12) ".to_owned()]
    );
}
