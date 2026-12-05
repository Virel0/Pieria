use super::*;

fn args(list: &[&str]) -> Vec<OsString> {
    list.iter().map(OsString::from).collect()
}

#[test]
fn refuses_arguments_it_doesnt_know() {
    for list in [
        &[][..],
        &["probe"],
        &["probe", "a", "b"],
        &["describe", "a"],
    ] {
        assert_eq!(run(&args(list)).map_err(|f| f.code), Err(2), "{list:?}");
    }
}

#[test]
fn tells_why_it_stopped_by_its_status() {
    let code = |e| failure(e).code;
    assert_eq!(
        code(Error::Read {
            at: 0,
            kind: io::ErrorKind::PermissionDenied
        }),
        3
    );
    assert_eq!(code(Error::Unsupported { at: 0, what: "x" }), 4);
    assert_eq!(code(Error::Invalid { at: 9, what: "x" }), 5);
    assert_eq!(code(Error::Truncated { at: 9 }), 5);
}

#[test]
fn reads_remux_options_and_refuses_ones_it_cant_use() {
    let o = remux::options(&args(&[
        "in.mkv",
        "out",
        "--video",
        "0",
        "--audio",
        "1",
        "--starts",
        "0,2000000000",
        "--from",
        "1",
        "--format",
        "fmp4",
        "--offset-ms",
        "10000",
        "--dolby-vision",
    ]))
    .unwrap();
    assert_eq!(
        (o.video, o.audio, o.starts.as_slice(), o.from, o.fmp4),
        (0, Some(1), &[0, 2_000_000_000][..], 1, Some(true))
    );
    assert_eq!((o.offset_ms, o.dolby_vision), (10_000, true));
    for bad in [
        // No video stream, starts that don't rise, a first segment past them, an unknown
        // format, a flag without its value.
        &["in", "out", "--starts", "0"][..],
        &["in", "out", "--video", "0", "--starts", "5,5"],
        &["in", "out", "--video", "0", "--starts", "0", "--from", "1"],
        &[
            "in", "out", "--video", "0", "--starts", "0", "--format", "mkv",
        ],
        &["in", "out", "--video", "0", "--starts"],
        &["in"],
    ] {
        assert_eq!(remux::options(&args(bad)), None, "{bad:?}");
    }
}
