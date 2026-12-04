//! A limit on how long hand-written source files get: each Rust file under a crate's `src/`,
//! counted up to its test module (`#[cfg(test)]` then `mod … {`, or `mod …;` for tests in a
//! file of their own), stays at or under [`LIMIT`] lines. Tests moved into `tests.rs` files are
//! left out. A file that would grow past the limit is split, not given an exception.

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "a test stops at the first surprise"
)]

use std::path::{Path, PathBuf};

const LIMIT: usize = 500;

/// The repository's root, two folders above this crate.
fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// Lines of code in a Rust file, up to its test module.
fn code_lines(text: &str) -> usize {
    let lines: Vec<&str> = text.trim_end_matches('\n').split('\n').collect();
    for (i, line) in lines.iter().enumerate() {
        if line.trim() != "#[cfg(test)]" {
            continue;
        }
        let next = lines[i + 1..]
            .iter()
            .map(|l| l.trim())
            .find(|l| !l.is_empty() && !l.starts_with("#["));
        let is_module = next.is_some_and(|l| {
            // Any visibility: `pub`, `pub(crate)`, `pub(super)` and the like.
            let l = match l.strip_prefix("pub(") {
                Some(rest) => rest.split_once(") ").map_or(l, |(_, after)| after),
                None => l.strip_prefix("pub ").unwrap_or(l),
            };
            // `mod tests {`, or `mod tests;` with the tests in a file of their own.
            l.starts_with("mod ") && (l.ends_with('{') || l.ends_with(';'))
        });
        if is_module {
            return i;
        }
    }
    lines.len()
}

/// Hand-written Rust sources under `dir`, leaving out `tests.rs` files.
fn sources(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            sources(&path, out);
        } else if path.file_name().is_some_and(|n| n != "tests.rs")
            && path.extension().is_some_and(|e| e == "rs")
        {
            out.push(path);
        }
    }
}

#[test]
fn source_files_stay_short() {
    let mut files = Vec::new();
    for krate in std::fs::read_dir(root().join("crates")).unwrap() {
        let src = krate.unwrap().path().join("src");
        if src.is_dir() {
            sources(&src, &mut files);
        }
    }
    assert!(!files.is_empty(), "found no sources: the walk is wrong");
    let mut wrong = Vec::new();
    for path in &files {
        let lines = code_lines(&std::fs::read_to_string(path).unwrap());
        if lines > LIMIT {
            let name = path.strip_prefix(root()).unwrap_or(path).display();
            wrong.push(format!(
                "{name} has {lines} lines of code, over the {LIMIT}-line limit: split it"
            ));
        }
    }
    assert!(wrong.is_empty(), "\n{}", wrong.join("\n"));
}

#[test]
fn counts_code_up_to_the_test_module() {
    let rust = "fn a() {}\n\n#[cfg(test)]\nfn helper() {}\n\n#[cfg(test)]\nmod tests {\n    fn t() {}\n}\n";
    assert_eq!(code_lines(rust), 5, "a test-only item isn't the module");
    let named = "fn a() {}\n#[cfg(test)]\n#[allow(dead_code)]\npub(crate) mod testing {\n}\n";
    assert_eq!(code_lines(named), 1);
    let parent = "fn a() {}\nfn b() {}\n#[cfg(test)]\npub(super) mod tests {\n}\n";
    assert_eq!(code_lines(parent), 2);
    assert_eq!(code_lines("fn a() {}\n#[cfg(test)]\nmod tests;\n"), 1);
    assert_eq!(code_lines("fn a() {}\nfn b() {}\n"), 2);
}
