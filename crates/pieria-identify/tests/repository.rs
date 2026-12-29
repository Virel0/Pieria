//! Every media file, subtitle, picture and font committed for the other crates' tests: ordinary
//! files, with the oddities their crates' tests need, must raise nothing but what a few of them
//! were made to have.

use std::path::Path;

use pieria_core::Limits;
use pieria_identify::{Depth, Group, Report, identify};

/// Files made for tests of what is raised here, and what their reports truly say.
const MEANT: &[(&str, &str)] = &[
    ("truncated.avi", "is cut short"),
    ("truncated.wmv", "is cut short"),
    // Pictures for twelve seconds, sound for one.
    ("mpeg2-keys-96x64.mkv", "stream 1 stops early"),
    ("mpeg2-keys-96x64.ts", "stream 1 stops early"),
    // Its last sound frame is said to last a day.
    ("h264-empty-samples.mp4", "stream 0 stops early"),
    // Its Vorbis stream starts hours in.
    ("grouped.ogg", "stream 0 stops early"),
    // A caption an hour in, after eight seconds of pictures.
    ("text-tracks.mkv", "stream 0 stops early"),
    // Half a second that says it lasts two days.
    ("stereo-q-1.mka", "lasts another time than it says"),
    ("stereo-q-1.mka", "stream 0 stops early"),
    // A few words in place of each font.
    ("cover.mka", "stream 2, font/ttf, is Text"),
    (
        "text-tracks.mkv",
        "stream 5, application/x-truetype-font, is Text",
    ),
    ("text-tracks.mkv", "stream 6, font/otf, is Text"),
];

/// What a report says that a host might look twice at.
fn raised(r: &Report) -> Vec<String> {
    let mut out = Vec::new();
    if r.extension_fits == Some(false) {
        out.push(format!("{:?} doesn't fit its name", r.kind));
    }
    out.extend(r.problem.clone());
    if let Some(w) = &r.whole {
        if w.cut_short == Some(true) {
            out.push("is cut short".to_owned());
        }
        if w.duration_fits == Some(false) {
            out.push("lasts another time than it says".to_owned());
        }
        for s in w.streams.iter().filter(|s| s.reaches_end == Some(false)) {
            out.push(format!("stream {} stops early", s.index));
        }
    }
    for b in r.unaccounted.iter().flatten() {
        out.push(format!("has {b:?}"));
    }
    for a in r.attachments.iter().flatten() {
        if a.type_fits == Some(false) || a.extension_fits == Some(false) {
            out.push(format!(
                "stream {}, {}, is {:?}",
                a.index, a.claimed_type, a.kind
            ));
        }
    }
    if let Some(t) = &r.text {
        if t.untimed > 0 {
            out.push(format!("has {} lines outside any cue", t.untimed));
        }
        for l in &t.long {
            out.push(format!("has a long line, {}", l.line));
        }
        for e in &t.encoded {
            out.push(format!("has data on line {}", e.line));
        }
        for c in &t.commands {
            out.push(format!("has {} on line {}", c.command, c.line));
        }
    }
    for e in r.empty.iter().flatten() {
        out.push(format!("has {e:?}"));
    }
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
            let raised = raised(&r);
            for meant in MEANT.iter().filter(|m| m.0 == name) {
                assert!(raised.iter().any(|r| r == meant.1), "{name}: {raised:?}");
            }
            for what in raised {
                if MEANT.contains(&(name, what.as_str())) {
                    continue;
                }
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
