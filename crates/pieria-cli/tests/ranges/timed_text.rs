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
