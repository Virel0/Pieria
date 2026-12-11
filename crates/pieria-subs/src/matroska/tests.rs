use super::*;

fn block(start_ms: i64, data: &[u8]) -> Block<'_> {
    Block {
        start_ns: start_ms * 1_000_000,
        duration_ns: 1_000_000_000,
        data,
    }
}

fn texts(subtitles: &Subtitles) -> Vec<(u64, &str)> {
    subtitles
        .events
        .iter()
        .map(|e| (e.read_order, e.text.as_str()))
        .collect()
}

#[test]
fn reads_subrip_and_webvtt_blocks_by_start_time() {
    let limits = Limits::default();
    let blocks = [
        block(2000, b"<i>b</i>"),
        block(1000, b"a\r\nline"),
        block(3000, b"\xFF"),
    ];
    let srt = from_matroska("S_TEXT/UTF8", &[], blocks, &limits).unwrap();
    assert!(srt.script.is_none());
    assert_eq!(texts(&srt), vec![(0, "a\\Nline"), (1, "{\\i1}b{\\i0}")]);
    let vtt = from_matroska("S_TEXT/WEBVTT", &[], [block(0, b"&amp;<b>x</b>")], &limits).unwrap();
    assert_eq!(texts(&vtt), vec![(0, "&{\\b1}x{\\b0}")]);
    // WebM's form puts the cue's identifier and settings first.
    let webm = [block(0, b"id\nline:0\n<i>x</i>\ny")];
    let webm = from_matroska("D_WEBVTT/SUBTITLES", &[], webm, &limits).unwrap();
    assert_eq!(texts(&webm), vec![(0, "{\\i1}x{\\i0}\\Ny")]);
}

#[test]
fn reads_ass_blocks_with_the_codec_privates_script() {
    let private = b"[Script Info]\r\n[V4+ Styles]\r\n[Events]\r\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\r\n";
    let blocks = [
        block(0, b"1,0,Default,,0,0,0,,second"),
        block(500, b"0,1,Sign,,0,0,0,,first"),
        block(900, b"no fields"),
    ];
    let ass = from_matroska("S_TEXT/ASS", private, blocks, &Limits::default()).unwrap();
    assert_eq!(texts(&ass), vec![(1, "second"), (0, "first")]);
    assert_eq!(ass.script.unwrap().header.len(), 4);
}

#[test]
fn refuses_other_codecs_and_too_many_blocks() {
    let limits = Limits::default();
    assert!(matches!(
        from_matroska("S_HDMV/PGS", &[], [], &limits),
        Err(Error::Unsupported { .. })
    ));
    let tight = Limits {
        max_elements: 1,
        ..limits
    };
    let blocks = [block(0, b"a"), block(1, b"b")];
    assert!(matches!(
        from_matroska("S_TEXT/UTF8", &[], blocks, &tight),
        Err(Error::TooLarge { .. })
    ));
}

#[test]
fn lasts_its_block_duration_else_the_default_else_until_the_next_block() {
    let s = 1_000_000_000_i64;
    let blocks = [
        (0, Some(2 * s)),
        (s, None),
        (s, None),
        (5 * s, Some(-1)),
        (3 * s, None),
    ];
    // Blocks starting together run to the next that starts later (3 s), stored order or not;
    // the last to start runs to the end.
    assert_eq!(
        durations(&blocks, None, None),
        vec![2 * s, 2 * s, 2 * s, 0, 2 * s]
    );
    let last = [(4 * s, None)];
    assert_eq!(durations(&last, None, None), vec![i64::MAX - 4 * s]);
    // Where the segment says when it ends, the last runs to there.
    assert_eq!(durations(&last, None, Some(9 * s)), vec![5 * s]);
    // An end no later than the block's start, as a Duration counted from a first timestamp
    // past zero can give, is taken as unknown, so the block still shows.
    assert_eq!(durations(&last, None, Some(s)), vec![i64::MAX - 4 * s]);
    assert_eq!(durations(&last, None, Some(4 * s)), vec![i64::MAX - 4 * s]);
    assert_eq!(durations(&[(i64::MIN, None)], None, None), vec![i64::MAX]);
    // The track's default fills every gap.
    assert_eq!(
        durations(&blocks, Some(s / 2), None),
        vec![2 * s, s / 2, s / 2, 0, s / 2]
    );
    assert!(durations(&[], None, None).is_empty());
}
