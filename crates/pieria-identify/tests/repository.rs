//! Every media file, subtitle, picture and font committed for the other crates' tests: ordinary
//! files, with the oddities their crates' tests need, must raise nothing.

use std::path::Path;

use pieria_core::Limits;
use pieria_identify::{Depth, Group, Report, identify};

/// What a report says that a host might look twice at.
fn raised(r: &Report) -> Vec<String> {
    let mut out = Vec::new();
    if r.extension_fits == Some(false) {
        out.push(format!("{:?} doesn't fit its name", r.kind));
    }
    out.extend(r.problem.clone());
    out
}

#[test]
fn no_file_here_raises_anything() {
    let mut all = Vec::new();
    let mut folders = Vec::new();
    for one in std::fs::read_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("..")).unwrap() {
        folders.push(one.unwrap().path().join("tests/files"));
    }
    while let Some(folder) = folders.pop() {
        for entry in folder.read_dir().into_iter().flatten() {
            let path = entry.unwrap().path();
            let list = if path.is_dir() {
                &mut folders
            } else {
                &mut all
            };
            list.push(path);
        }
    }
    all.sort();
    let (mut looked, mut wrong) = (0, Vec::new());
    for path in &all {
        let extension = path.extension().and_then(|e| e.to_str());
        let name = path.file_name().unwrap().to_str().unwrap();
        let file = std::fs::File::open(path).unwrap();
        for depth in [Depth::StartAndEnd, Depth::Everything] {
            let r = identify(&file, extension, depth, &Limits::default()).unwrap();
            let known = matches!(
                r.extension_group,
                Some(Group::Media | Group::Subtitle | Group::Picture | Group::Font)
            );
            if !known {
                continue;
            }
            looked += 1;
            for what in raised(&r) {
                wrong.push(format!("{name}, {depth:?}: {what}"));
            }
        }
    }
    assert!(looked > 1500, "only {looked} looked at");
    assert!(
        wrong.is_empty(),
        "{} raised:\n{}",
        wrong.len(),
        wrong.join("\n")
    );
}
