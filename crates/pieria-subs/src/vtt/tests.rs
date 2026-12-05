use pieria_core::Limits;

use super::*;
use crate::lines::split;

fn read(text: &str) -> Vec<(i64, i64, String)> {
    parse(&split(text.as_bytes(), &Limits::default()).unwrap())
        .events
        .into_iter()
        .map(|e| (e.start_ns / 1_000_000, e.duration_ns / 1_000_000, e.text))
        .collect()
}

#[test]
fn skips_header_notes_styles_identifiers_and_settings() {
    let text = "WEBVTT - title\nX-TIMESTAMP-MAP=LOCAL:00:00:00.000,MPEGTS:0\n\nNOTE a note\nmore\n\n\
                STYLE\n::cue { color: red }\n\nid1\n00:01.000 --> 00:02.000 align:start line:0\n\
                <i>one</i>\ntwo\n\n00:00:00.500 --> 00:00:00.900\nearlier\n";
    assert_eq!(
        read(text),
        vec![
            (500, 400, "earlier".into()),
            (1000, 1000, "{\\i1}one{\\i0}\\Ntwo".into()),
        ]
    );
}

#[test]
fn a_line_with_an_arrow_ends_a_cue_and_bad_timings_are_skipped() {
    let text = "WEBVTT\n00:01.000 --> 00:02.000\nright after the header\n\
                00:03.000 --> 00:04.000\nno blank line before\n\n0:05.000 --> 00:06.000\nbad\n\n\
                00:07.000 --> 00:08.000\n";
    assert_eq!(
        read(text),
        vec![
            (1000, 1000, "right after the header".into()),
            (3000, 1000, "no blank line before".into()),
        ]
    );
    assert!(read("not a vtt\n\n00:01.000 --> 00:02.000\nx\n").is_empty());
}

#[test]
fn knows_its_first_line() {
    assert!(is_signature("WEBVTT"));
    assert!(is_signature("WEBVTT\tx"));
    assert!(!is_signature("WEBVTTX"));
    assert!(!is_signature("webvtt"));
}

#[test]
fn reads_matroska_blocks_as_cue_text() {
    assert_eq!(block_text("<b>x</b>\r\ny\n"), "{\\b1}x{\\b0}\\Ny");
}
