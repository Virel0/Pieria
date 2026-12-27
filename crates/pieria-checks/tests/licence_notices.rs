//! Code translated from another project keeps that project's notice
//! (`docs/decisions/dependency-licences.md`): every file the decision's table of translated code
//! names starts with a copyright line and a permission notice, and every source file that says in
//! its opening comments it was translated from the Khronos registry is in that table. The notices
//! `pieria licences` prints are those of the libraries `Cargo.lock` gives.

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "a test stops at the first surprise"
)]

use std::fs;
use std::path::{Path, PathBuf};

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// The `.rs` files the table of translated code names, one a row.
fn listed() -> Vec<String> {
    let text = fs::read_to_string(root().join("docs/decisions/dependency-licences.md")).unwrap();
    text.lines()
        .skip_while(|l| !l.starts_with("| Translated into"))
        .skip(2)
        .take_while(|l| l.starts_with('|'))
        .filter_map(|l| l.split('`').nth(1).map(str::to_owned))
        .collect()
}

/// The comment lines a file opens with, before its first line of anything else.
fn opening(text: &str) -> String {
    text.lines()
        .take_while(|l| l.starts_with("//"))
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn every_translated_file_keeps_its_notice() {
    let files = listed();
    assert!(files.len() >= 2, "the table of translated code: {files:?}");
    for file in files {
        let text = fs::read_to_string(root().join(&file)).unwrap();
        let notice = opening(&text);
        assert!(
            notice.contains("Copyright") && notice.contains("Permission is hereby granted"),
            "{file} doesn't open with its notice"
        );
    }
}

fn sources(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        // The checks' own words would match themselves.
        let skipped = path
            .file_name()
            .is_some_and(|n| n == "target" || n == "pieria-checks");
        if path.is_dir() && !skipped {
            sources(&path, out);
        } else if path.extension().is_some_and(|e| e == "rs") {
            out.push(path);
        }
    }
}

#[test]
fn code_from_the_khronos_registry_is_listed() {
    let files = listed();
    let mut all = Vec::new();
    sources(&root().join("crates"), &mut all);
    for path in all {
        let text = fs::read_to_string(&path).unwrap();
        let comments: String = text
            .lines()
            .take_while(|l| l.starts_with("//"))
            .collect::<Vec<_>>()
            .join(" ");
        if comments
            .replace("// ", "")
            .replace("//! ", "")
            .contains("from the Khronos registry")
        {
            let relative = path
                .strip_prefix(root())
                .unwrap()
                .to_string_lossy()
                .into_owned();
            let relative = relative.trim_start_matches("./").to_owned();
            assert!(
                files.iter().any(|f| relative.ends_with(f.as_str())),
                "{relative} is translated from the Khronos registry but not in the table"
            );
        }
    }
}

/// The packages `Cargo.lock` takes from the registry, as "name version".
fn locked() -> Vec<String> {
    let text = fs::read_to_string(root().join("Cargo.lock")).unwrap();
    text.split("[[package]]")
        .filter(|p| p.contains("source = \"registry+"))
        .map(|p| {
            let value = |key: &str| {
                let line = p.lines().find(|l| l.starts_with(key)).unwrap();
                line.split('"').nth(1).unwrap()
            };
            format!("{} {}", value("name = "), value("version = "))
        })
        .collect()
}

#[test]
fn every_library_has_its_notice_or_is_not_linked() {
    let folder = root().join("crates/pieria-cli/src/licences");
    let read = |name| fs::read_to_string(folder.join(name)).unwrap();
    let mut noted: Vec<String> = read("linked.txt")
        .lines()
        .filter_map(|l| l.strip_prefix("- ")?.split_once(": "))
        .map(|(name, _)| name.to_owned())
        // The standard library, its crates and the headers come without a version.
        .filter(|name| name.split_once(' ').is_some_and(|(_, v)| is_version(v)))
        .collect();
    assert!(noted.len() > 30, "{noted:?}");
    noted.extend(read("not-linked.txt").lines().map(str::to_owned));
    noted.sort_unstable();
    let mut locked = locked();
    locked.sort_unstable();
    assert_eq!(
        noted, locked,
        "the notices aren't of what Cargo.lock has; run: python3 release/notices.py"
    );
}

fn is_version(text: &str) -> bool {
    text.starts_with(|c: char| c.is_ascii_digit()) && !text.contains(' ')
}
