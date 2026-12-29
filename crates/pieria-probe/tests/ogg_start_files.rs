//! An Ogg file's start, checked against ffprobe's `start_time` for the same committed files
//! (`start-ffprobe.txt`): Opus's and Vorbis's from their first pages, FLAC's 0.

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "a test stops at the first surprise"
)]

#[allow(
    dead_code,
    reason = "start times need neither common::video nor common::audio"
)]
mod common;

use common::report;

#[test]
fn starts_where_ffprobe_starts() {
    let text = std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/files/start-ffprobe.txt"),
    )
    .unwrap();
    for line in text.lines() {
        let (name, seconds) = line.split_once(',').unwrap();
        let (whole, fraction) = seconds.split_once('.').unwrap();
        let micros: i64 =
            whole.parse::<i64>().unwrap() * 1_000_000 + fraction.parse::<i64>().unwrap();
        let start = report("pieria-probe", name).start_ns;
        // ffprobe rounds to microseconds.
        assert_eq!(start.map(|ns| (ns + 500) / 1000), Some(micros), "{name}");
    }
    // Every Ogg Opus and FLAC test file of the Ogg reader starts at 0, as ffprobe says.
    for name in ["opus.opus", "two-streams.opus", "flac.oga", "opus-51.opus"] {
        assert_eq!(report("pieria-ogg", name).start_ns, Some(0), "{name}");
    }
    // And every Vorbis one: those whose audio ends on one page, and those whose first packet
    // lies before 0.
    for (package, name) in [
        ("pieria-ogg", "vorbis.ogg"),
        ("pieria-ogg", "chained.ogg"),
        ("pieria-audio", "vorbis.ogg"),
        ("pieria-probe", "book.ogg"),
        ("pieria-probe", "chapters.ogg"),
        ("pieria-vorbis", "chained.ogg"),
        ("pieria-vorbis", "stereo-clicks.ogg"),
        ("pieria-vorbis", "surround-q3.ogg"),
    ] {
        assert_eq!(
            report(package, name).start_ns,
            Some(0),
            "{package}'s {name}"
        );
    }
}

#[test]
fn starts_with_the_earliest_of_opus_and_vorbis() {
    // Opus and Vorbis side by side. ffprobe gives 0 here too.
    let r = report("pieria-vorbis", "grouped.ogg");
    assert_eq!(r.streams.len(), 2);
    assert_eq!(r.start_ns, Some(0));
}

/// An Opus stream of two 20 ms packets, its pages' granule positions those of its first audio
/// page, `first`, and a packet's samples on.
fn opus_file(first: u64) -> Vec<u8> {
    use pieria_ogg::write_page;
    let head = [
        &b"OpusHead"[..],
        &[1, 1],
        &312u16.to_le_bytes(),
        &48_000u32.to_le_bytes(),
        &[0, 0, 0],
    ]
    .concat();
    let tags = [
        &b"OpusTags"[..],
        &4u32.to_le_bytes(),
        b"test",
        &0u32.to_le_bytes(),
    ]
    .concat();
    // CELT, fullband, 20 ms, one frame: 960 samples.
    let audio = [0xF8, 0xFF, 0xFE];
    [
        write_page(2, Some(0), 1, 0, &[19], &head),
        write_page(0, Some(0), 1, 1, &[20], &tags),
        write_page(0, Some(first), 1, 2, &[3], &audio),
        write_page(4, first.checked_add(960), 1, 3, &[3], &audio),
    ]
    .concat()
}

#[test]
fn leaves_the_start_unknown_where_a_granule_position_overflows() {
    use pieria_core::Limits;
    // 96,960 samples at the first audio page's end, 960 of them its own: 2 s.
    let fine = pieria_probe::probe(opus_file(96_960).as_slice(), &Limits::default()).unwrap();
    assert_eq!(fine.start_ns, Some(2_000_000_000));
    // Past what a signed count holds: no start rather than a wrong one.
    let huge = pieria_probe::probe(opus_file(1 << 63).as_slice(), &Limits::default()).unwrap();
    assert_eq!(huge.start_ns, None);
    // Within it, but past what nanoseconds hold.
    let far = pieria_probe::probe(opus_file(1 << 60).as_slice(), &Limits::default()).unwrap();
    assert_eq!(far.start_ns, None);
}
