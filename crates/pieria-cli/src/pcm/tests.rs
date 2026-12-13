use super::*;

fn args(list: &[&str]) -> Vec<OsString> {
    list.iter().map(OsString::from).collect()
}

#[test]
fn reads_melete_s_two_commands() {
    // Fingerprints: -ss 12.500 -t 90.000 ... -ac 1 -ar 8000 -f s16le.
    let o = options(&args(&[
        "file.mkv",
        "--from",
        "12.500",
        "--duration",
        "90.000",
        "--channels",
        "1",
        "--rate",
        "8000",
        "--format",
        "s16le",
    ]))
    .unwrap();
    assert_eq!(o.from_ns, 12_500_000_000);
    assert_eq!(o.duration_ns, Some(90_000_000_000));
    assert_eq!(
        (o.channels, o.rate, o.float, o.loudness),
        (Some(Layout::Mono), Some(8000), false, false)
    );
    // Analysis: the file's own layout as f32le, measured.
    let o = options(&args(&[
        "song.flac",
        "2",
        "--format",
        "f32le",
        "--loudness",
    ]))
    .unwrap();
    assert_eq!((o.stream, o.from_ns, o.duration_ns), (Some(2), 0, None));
    assert!(o.float && o.loudness && o.channels.is_none() && o.rate.is_none());
}

#[test]
fn refuses_what_it_doesnt_take() {
    for bad in [
        &["file.mkv"][..],
        &["file.mkv", "--format", "s16be"],
        &["file.mkv", "--format", "s16le", "--rate", "768001"],
        &["file.mkv", "--format", "s16le", "--channels", "6"],
        &["file.mkv", "x", "--format", "s16le"],
        &["file.mkv", "1", "2", "--format", "s16le"],
        &["file.mkv", "--format", "s16le", "--duration"],
    ] {
        assert_eq!(options(&args(bad)), None, "{bad:?}");
    }
}
