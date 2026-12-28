use pieria_core::Limits;

use super::*;

fn syncsafe_bytes(n: usize) -> [u8; 4] {
    [
        (n >> 21) as u8 & 0x7F,
        (n >> 14) as u8 & 0x7F,
        (n >> 7) as u8 & 0x7F,
        n as u8 & 0x7F,
    ]
}

/// An ID3v2 tag of `major` version with `flags` around `frames`.
fn tag(major: u8, flags: u8, frames: &[u8]) -> Vec<u8> {
    let mut out = vec![b'I', b'D', b'3', major, 0, flags];
    out.extend(syncsafe_bytes(frames.len()));
    out.extend(frames);
    out
}

fn frame(id: &[u8; 4], size: [u8; 4], flags: [u8; 2], body: &[u8]) -> Vec<u8> {
    [&id[..], &size, &flags, body].concat()
}

#[test]
fn undoes_a_whole_tags_unsynchronisation() {
    // ID3v2.3 with the tag's unsynchronisation flag: 0xFF 0x00 in the text stands for 0xFF,
    // and the frame's size counts the bytes as they were before.
    let body = b"\x00A\xFF\x00B";
    let frames = frame(b"TIT2", 4u32.to_be_bytes(), [0, 0], body);
    let tags = id3::frames(&tag(3, 0x80, &frames));
    assert_eq!(tags, [("title".to_owned(), "A\u{FF}B".to_owned())]);
}

#[test]
fn reads_id3v2_4_frames_with_their_own_flags() {
    // A data length indicator, then UTF-8 text unsynchronised on its own; two strings, the
    // first counts.
    let body = [&[0, 0, 0, 5][..], b"\x03X\xFF\x00\x00Y"].concat();
    let frames = frame(b"TPE1", syncsafe_bytes(body.len()), [0, 0x03], &body);
    let tags = id3::frames(&tag(4, 0, &frames));
    assert_eq!(tags[0].0, "artist");
    assert!(tags[0].1.starts_with('X'));
    // A compressed frame is passed over.
    let skipped = frame(b"TALB", syncsafe_bytes(2), [0, 0x08], b"\x03Z");
    assert!(id3::frames(&tag(4, 0, &skipped)).is_empty());
}

#[test]
fn reads_id3v2_2s_short_frames() {
    let frames = [&b"TT2\x00\x00\x03\x00Hi"[..], b"TYE\x00\x00\x05\x002024"].concat();
    let tags = id3::frames(&tag(2, 0, &frames));
    assert_eq!(
        tags,
        [
            ("title".to_owned(), "Hi".to_owned()),
            ("date".to_owned(), "2024".to_owned())
        ]
    );
}

#[test]
fn names_comments_and_genres_as_ffmpeg_does() {
    let frames = [
        frame(b"COMM", syncsafe_bytes(14), [0, 0], b"\x03engnote\x00noted"),
        frame(b"USLT", syncsafe_bytes(10), [0, 0], b"\x03eng\x00la la"),
        frame(b"TCON", syncsafe_bytes(9), [0, 0], b"\x03(26)(13)"),
        frame(b"TBPM", syncsafe_bytes(4), [0, 0], b"\x03120"),
        frame(b"TSSE", syncsafe_bytes(5), [0, 0], b"\x03LAME"),
    ]
    .concat();
    let tags = id3::frames(&tag(4, 0, &frames));
    let want = [
        ("note", "noted"),
        ("lyrics-eng", "la la"),
        ("genre", "Ambient"),
        ("TBPM", "120"),
    ];
    let want: Vec<(String, String)> = want
        .iter()
        .map(|(n, v)| ((*n).to_owned(), (*v).to_owned()))
        .collect();
    assert_eq!(tags, want);
}

#[test]
fn damaged_tags_give_what_came_before() {
    let good = frame(b"TIT2", syncsafe_bytes(3), [0, 0], b"\x03Hi");
    let cut = frame(b"TPE1", syncsafe_bytes(90), [0, 0], b"\x03A");
    let tags = id3::frames(&tag(4, 0, &[good, cut].concat()));
    assert_eq!(tags, [("title".to_owned(), "Hi".to_owned())]);
    // Vorbis comments with a count past what follows.
    let mut v = vec![1, 0, 0, 0, b'x', 9, 0, 0, 0];
    v.extend([6, 0, 0, 0]);
    v.extend(b"A=bcde");
    assert_eq!(vorbis::comments(&v), [("A".to_owned(), "bcde".to_owned())]);
    assert!(vorbis::comments(&[200, 0, 0, 0]).is_empty());
}

#[test]
fn sizes_an_id3v2_tag() {
    assert_eq!(
        id3::tag_size(b"ID3\x04\x00\x00\x00\x00\x02\x01"),
        Some(10 + 257)
    );
    // A footer adds ten bytes; a size byte with its top bit set isn't a tag's.
    assert_eq!(id3::tag_size(b"ID3\x04\x00\x10\x00\x00\x00\x01"), Some(21));
    assert_eq!(id3::tag_size(b"ID3\x04\x00\x00\x80\x00\x00\x00"), None);
    assert_eq!(id3::tag_size(b"ID3\x05\x00\x00\x00\x00\x00\x00"), None);
}

/// The shortest of five runs of `f`.
fn shortest(mut f: impl FnMut()) -> std::time::Duration {
    (0..5)
        .map(|_| {
            let started = std::time::Instant::now();
            f();
            started.elapsed()
        })
        .min()
        .unwrap_or_default()
}

/// Vorbis comments of `n` fields of `n / 2` names.
fn comments_of(n: usize) -> Vec<u8> {
    let mut data = vec![0, 0, 0, 0];
    data.extend((n as u32).to_le_bytes());
    for i in 0..n {
        let field = format!("N{}={i}", i % (n / 2));
        data.extend((field.len() as u32).to_le_bytes());
        data.extend(field.as_bytes());
    }
    data
}

#[test]
fn many_comments_take_time_in_proportion() {
    // Each name once, its two values joined; eight times the fields take about eight times as
    // long, where merging by searching the list would take 64 times (it took 25 s for 100,000
    // fields). The bound sits between, so a busy machine slowing one side still can't pass it.
    let tags = vorbis::comments(&comments_of(100_000));
    assert_eq!(tags.len(), 50_000);
    assert_eq!(tags[7].1, "7;50007");
    let (small, large) = (comments_of(10_000), comments_of(80_000));
    let ratio = shortest(|| drop(vorbis::comments(&large))).as_secs_f64()
        / shortest(|| drop(vorbis::comments(&small))).as_secs_f64();
    assert!(ratio < 32.0, "{ratio}");
}

#[test]
fn steps_over_grouping_identity_bytes() {
    // ID3v2.3's flag 0x0020 and ID3v2.4's 0x0040: one byte of group before the frame's data.
    let v23 = frame(b"TIT2", 4u32.to_be_bytes(), [0, 0x20], b"\x07\x00Hi");
    assert_eq!(
        id3::frames(&tag(3, 0, &v23)),
        [("title".to_owned(), "Hi".to_owned())]
    );
    let v24 = frame(b"TIT2", syncsafe_bytes(4), [0, 0x40], b"\x07\x03Hi");
    assert_eq!(
        id3::frames(&tag(4, 0, &v24)),
        [("title".to_owned(), "Hi".to_owned())]
    );
}

#[test]
fn leaves_a_compressed_id3v2_2_tag_unread() {
    let frames = b"TT2\x00\x00\x03\x00Hi";
    assert!(!id3::frames(&tag(2, 0, frames)).is_empty());
    assert!(id3::frames(&tag(2, 0x40, frames)).is_empty());
}

#[test]
fn a_tag_past_the_limits_is_left_unread() {
    // An ID3v2 tag saying it holds 4 KiB, read with 1 KiB allowed: no tags, and no error.
    let mut file = tag(4, 0, &vec![0u8; 4096]);
    file.extend_from_slice(&[0xFF, 0xFB, 0x90, 0x00]);
    let limits = Limits {
        max_allocation: 1024,
        ..Limits::default()
    };
    assert_eq!(read(file.as_slice(), &limits).unwrap(), []);
}

#[test]
fn reads_chapter_comments_in_their_numbers_order() {
    let tags: Vec<(String, String)> = [
        ("CHAPTER010", "00:01:00.5"),
        ("chapter002", "00:00:30.000"),
        ("Chapter002Name", "Two"),
        ("CHAPTER001", "00:00:00.000"),
        ("CHAPTER001NAME", "One"),
        ("CHAPTER003NAME", "No start"),
        ("CHAPTER004", "00:61:00.000"),
        ("CHAPTERS", "not one"),
        ("CHAPTER005URL", "http://example.com"),
    ]
    .iter()
    .map(|(n, v)| ((*n).to_owned(), (*v).to_owned()))
    .collect();
    let chapters = chapter_tags::from_comments(&tags, Some(90_000_000_000));
    let got: Vec<(u64, Option<u64>, Option<&str>)> = chapters
        .iter()
        .map(|c| (c.start_ns, c.end_ns, c.title.as_deref()))
        .collect();
    assert_eq!(
        got,
        [
            (0, Some(30_000_000_000), Some("One")),
            (30_000_000_000, Some(60_500_000_000), Some("Two")),
            (60_500_000_000, Some(90_000_000_000), None),
        ]
    );
}

#[test]
fn reads_id3_chapter_frames_and_steps_over_damaged_ones() {
    let chap = |id: &[u8], start: u32, end: u32, sub: &[u8]| {
        let body = [
            id,
            &[0],
            &start.to_be_bytes(),
            &end.to_be_bytes(),
            &[0xFF; 8],
            sub,
        ]
        .concat();
        frame(b"CHAP", syncsafe_bytes(body.len()), [0, 0], &body)
    };
    let title = frame(b"TIT2", syncsafe_bytes(4), [0, 0], b"\x03One");
    let frames = [
        chap(b"a", 0, 1000, &title),
        // Cut short: no room for its times.
        frame(b"CHAP", syncsafe_bytes(3), [0, 0], b"b\x00\x01"),
        // Ends before it starts: no end.
        chap(b"c", 2000, 1000, &[]),
    ]
    .concat();
    let got = id3::chapters(&tag(4, 0, &frames));
    assert_eq!(got.len(), 2);
    assert_eq!(
        (got[0].start_ns, got[0].end_ns, got[0].title.as_deref()),
        (0, Some(1_000_000_000), Some("One"))
    );
    assert_eq!((got[1].start_ns, got[1].end_ns), (2_000_000_000, None));
}

#[test]
fn reads_a_chapter_comments_number_given_twice_as_one_chapter() {
    let tags: Vec<(String, String)> = [
        ("CHAPTER002", "00:00:05.000"),
        ("CHAPTER001", "00:00:01.000"),
        ("CHAPTER001NAME", "First"),
        ("chapter001", "00:00:08.000"),
        ("Chapter001Name", "Later"),
    ]
    .iter()
    .map(|(n, v)| ((*n).to_owned(), (*v).to_owned()))
    .collect();
    let chapters = chapter_tags::from_comments(&tags, Some(10_000_000_000));
    let got: Vec<(u64, Option<u64>, Option<&str>)> = chapters
        .iter()
        .map(|c| (c.start_ns, c.end_ns, c.title.as_deref()))
        .collect();
    assert_eq!(
        got,
        [
            (5_000_000_000, Some(8_000_000_000), None),
            (8_000_000_000, Some(10_000_000_000), Some("Later")),
        ]
    );
}

#[test]
fn leaves_out_a_chapter_frame_whose_own_frames_run_past_it() {
    let chap = |id: &[u8], start: u32, sub: &[u8]| {
        let body = [
            id,
            &[0],
            &start.to_be_bytes(),
            &(start + 500).to_be_bytes(),
            &[0xFF; 8],
            sub,
        ]
        .concat();
        frame(b"CHAP", syncsafe_bytes(body.len()), [0, 0], &body)
    };
    let title = frame(b"TIT2", syncsafe_bytes(4), [0, 0], b"\x03One");
    let overrunning = frame(b"TIT2", syncsafe_bytes(50), [0, 0], b"\x03Two");
    let frames = [
        chap(b"a", 0, &title),
        chap(b"b", 500, &overrunning),
        // Padding after its title, and a few bytes too short for a frame: both kept.
        chap(b"c", 1000, &[&title[..], &[0; 12]].concat()),
        chap(b"d", 1500, &[1, 2, 3, 4, 5, 6, 7]),
    ]
    .concat();
    let starts: Vec<u64> = id3::chapters(&tag(4, 0, &frames))
        .iter()
        .map(|c| c.start_ns / 1_000_000)
        .collect();
    assert_eq!(starts, [0, 1000, 1500]);
}

#[test]
fn more_chapters_than_the_limits_allow_fail() {
    let mut comments = [&4u32.to_le_bytes()[..], b"test", &3u32.to_le_bytes()].concat();
    for field in [
        "CHAPTER001=00:00:00.000",
        "CHAPTER002=00:00:01.000",
        "CHAPTER003=00:00:02.000",
    ] {
        comments.extend((field.len() as u32).to_le_bytes());
        comments.extend(field.as_bytes());
    }
    let mut file = b"fLaC".to_vec();
    file.push(0x80 | vorbis::FLAC_BLOCK);
    file.extend(&(comments.len() as u32).to_be_bytes()[1..]);
    file.extend(&comments);
    let roomy = chapters(file.as_slice(), &Limits::default(), None).unwrap();
    assert_eq!(roomy.len(), 3);
    let limits = Limits {
        max_elements: 2,
        ..Limits::default()
    };
    assert!(chapters(file.as_slice(), &limits, None).is_err());
}
