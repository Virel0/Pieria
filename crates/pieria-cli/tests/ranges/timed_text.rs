use super::{Path, exchange, serve};

const ARGS: &[&str] = &["subtitles-source", "2", "--to", "webvtt", "--mp4-timeline"];

fn fixture() -> Vec<u8> {
    std::fs::read(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../pieria-mp4/tests/files/h264-aac-text.mp4"),
    )
    .unwrap()
}

// The subtitle track is the last track. The movie atom follows the samples,
// so adding an edit leaves their offsets alone.
fn delayed() -> Vec<u8> {
    let mut bytes = fixture();
    let last = |tag: &[u8]| bytes.windows(4).rposition(|w| w == tag).unwrap();
    let at = last(b"elst");
    let duration = last(b"tkhd") + 24;
    let movie = last(b"mvhd") + 20;
    for atom in [last(b"moov"), last(b"trak"), last(b"edts"), at] {
        let size = u32::from_be_bytes(bytes[atom - 4..atom].try_into().unwrap());
        bytes[atom - 4..atom].copy_from_slice(&(size + 12).to_be_bytes());
    }
    // A quarter second at 6 MHz. The track itself counts in microseconds.
    bytes[duration..duration + 4].copy_from_slice(&7_500_000_u32.to_be_bytes());
    bytes[movie..movie + 4].copy_from_slice(&7_500_000_u32.to_be_bytes());
    bytes[at + 8..at + 12].copy_from_slice(&2_u32.to_be_bytes());
    let gap = [1_500_000_u32, u32::MAX, 0x10000];
    bytes.splice(at + 12..at + 12, gap.into_iter().flat_map(u32::to_be_bytes));
    bytes
}

#[test]
fn applies_a_leading_empty_edit_in_movie_ticks() {
    let plain = fixture();
    let old = serve(&ARGS[..4], &plain);
    assert_eq!(serve(ARGS, &plain), old);
    let bytes = delayed();
    assert_eq!(serve(&ARGS[..4], &bytes), old);
    let vtt = String::from_utf8(serve(ARGS, &bytes)).unwrap();
    assert!(vtt.contains("00:00.250 --> 00:00.750\nFirst line"));
    assert!(vtt.contains("00:00.750 --> 00:01.250\nSecond line"));
}

#[test]
fn refuses_a_replay_a_trim_or_a_rate_change_without_a_partial_track() {
    for (offset, word) in [(16, 0_u32), (24, 3_000_000), (28, 10), (32, 0x8000)] {
        let mut bytes = delayed();
        let at = bytes.windows(4).rposition(|w| w == b"elst").unwrap() + offset;
        bytes[at..at + 4].copy_from_slice(&word.to_be_bytes());
        assert_eq!(exchange(ARGS, &bytes), Err(4));
    }
    let mkv = std::fs::read(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../pieria-mkv/tests/files/h264-aac-srt.mkv"),
    )
    .unwrap();
    assert_eq!(exchange(ARGS, &mkv), Err(4));
}

// Give the second cue a style in its own media atom, leaving every other
// sample in place. Failure on this cue must not return even the first one.
fn styled() -> Vec<u8> {
    let mut bytes = delayed();
    let last = |tag: &[u8]| bytes.windows(4).rposition(|w| w == tag).unwrap();
    let size = last(b"stsz") + 20;
    let offset = last(b"stco") + 16;
    let mut cue = b"\0\x0bDeuxi\xc3\xa8me !".to_vec();
    cue.extend_from_slice(b"\0\0\0\x22styl\0\x02");
    for (start, end, face) in [(0, 8, 2), (9, 10, 5)] {
        cue.extend_from_slice(&[0, start, 0, end, 0, 1, face, 16, 255, 255, 255, 255]);
    }
    let position = u32::try_from(bytes.len() + 8).unwrap();
    let count = u32::try_from(cue.len()).unwrap();
    bytes[size..size + 4].copy_from_slice(&count.to_be_bytes());
    bytes[offset..offset + 4].copy_from_slice(&position.to_be_bytes());
    bytes.extend_from_slice(&(count + 8).to_be_bytes());
    bytes.extend_from_slice(b"mdat");
    bytes.extend(cue);
    bytes
}

#[test]
fn movie_timing_preserves_emphasis_at_character_offsets() {
    let bytes = styled();
    let vtt = String::from_utf8(serve(ARGS, &bytes)).unwrap();
    assert!(vtt.contains("00:00.250 --> 00:00.750\nFirst line"));
    assert!(vtt.contains("00:00.750 --> 00:01.250\n<i>Deuxième</i> <b><u>!</u></b>"));
}

#[test]
fn declines_bad_modifiers_before_returning_any_cues() {
    let original = styled();
    let at = original.windows(4).rposition(|w| w == b"styl").unwrap();
    for (index, value) in [
        (0, b'x'), // unknown box
        (5, 1),    // count differs
        (9, 0),    // empty run
        (11, 2),   // another font
        (12, 8),   // unknown flag
        (13, 9),   // size
        (14, 0),   // colour
        (19, 7),   // overlap
        (21, 11),  // beyond the tenth character, still within the bytes
    ] {
        let mut bytes = original.clone();
        bytes[at + index] = value;
        assert_eq!(exchange(ARGS, &bytes), Err(4), "index {index}");
    }
    let mut bytes = original;
    bytes[at - 1] = 22;
    assert_eq!(exchange(ARGS, &bytes), Err(4));
}
