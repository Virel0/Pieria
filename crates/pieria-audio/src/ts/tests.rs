#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "a test stops at the first surprise"
)]

use super::*;

fn file(name: &str) -> Vec<u8> {
    std::fs::read(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/files")
            .join(name),
    )
    .unwrap()
}

/// The first `n` access units of the raw TrueHD test file, and an AC-3 frame.
fn parts(n: usize) -> (Vec<Vec<u8>>, Vec<u8>) {
    let data = file("truehd.thd");
    let mut units = Vec::new();
    let mut rest = data.as_slice();
    for _ in 0..n {
        let len = ((usize::from(rest[0] & 0x0F) << 8) | usize::from(rest[1])) * 2;
        units.push(rest[..len].to_vec());
        rest = &rest[len..];
    }
    let ac3 = file("ac3-stereo.ac3");
    let size = pieria_headers::ac3::parse_syncframe(&ac3).unwrap().size();
    (units, ac3[..size].to_vec())
}

#[test]
fn drops_ac3_frames_before_and_between_truehd_units() {
    let (units, ac3) = parts(3);
    let mut frames = Frames::truehd();
    // The decoder knows the stream's substreams once it has seen a major sync.
    let mut each = |_: &pieria_pcm::Audio<'_>, _: &[u32]| Ok(ControlFlow::Continue(()));
    let mut sink = Sink::new(&mut each, Trim::default());
    let (flow, _) = frames.decode(&units[0], &mut sink).unwrap().unwrap();
    assert!(flow.is_continue());
    let payload = [
        ac3.clone(),
        units[1].clone(),
        ac3.clone(),
        units[2].clone(),
        ac3.clone(),
    ]
    .concat();
    let kept = without_ac3(&frames, &payload);
    assert_eq!(*kept, [units[1].clone(), units[2].clone()].concat());
    // A payload of TrueHD alone is kept as it is.
    let alone = [units[1].clone(), units[2].clone()].concat();
    assert!(matches!(
        without_ac3(&frames, &alone),
        std::borrow::Cow::Borrowed(_)
    ));
    // An AC-3 frame cut short at the payload's end is kept for the stream, which steps over it.
    let cut = [units[1].clone(), ac3[..ac3.len() / 2].to_vec()].concat();
    assert_eq!(*without_ac3(&frames, &cut), *cut);
}

#[test]
fn keeps_a_unit_whose_checks_pass_and_drops_the_ac3_after_it() {
    let (units, ac3) = parts(1);
    let frames = Frames::truehd();
    // A unit is looked for before an AC-3 frame, so one whose checks pass always stays.
    let payload = [units[0].clone(), ac3.clone()].concat();
    assert_eq!(*without_ac3(&frames, &payload), *units[0]);
}
