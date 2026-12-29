//! How each video stream is to be turned, checked against ffprobe's rotation and display matrix
//! for the same committed files (`turned-ffprobe.txt`).

#![allow(clippy::unwrap_used, reason = "a test stops at the first surprise")]

#[allow(dead_code, reason = "these files have no audio")]
mod common;

use common::{report, video};

#[test]
fn gives_the_rotation_ffprobe_gives() {
    let answers =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/files/turned-ffprobe.txt");
    let text = std::fs::read_to_string(answers).unwrap();
    for line in text.lines() {
        let mut fields = line.split(' ');
        let (name, rotation) = (fields.next().unwrap(), fields.next().unwrap());
        let mirrored = fields.next() == Some("mirrored");
        let r = report("pieria-probe", name);
        let v = video(&r, 0);
        // None where ffprobe lists no display matrix.
        assert_eq!(
            (v.rotation, v.mirrored),
            (rotation.parse().ok(), mirrored),
            "{name}"
        );
        // The size stays the coded pictures', as ffprobe's.
        assert_eq!((v.width, v.height), (64, 48), "{name}");
    }
    assert_eq!(text.lines().count(), 22);
}
