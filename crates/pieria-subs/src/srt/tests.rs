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
fn reads_cues_by_start_time() {
    let text = "1\n00:00:05,000 --> 00:00:06,000\nlater\n\n2\n00:00:01,000 --> 00:00:02,500\n\
                earlier\nsecond line\n";
    assert_eq!(
        read(text),
        vec![
            (1000, 1500, "earlier\\Nsecond line".into()),
            (5000, 1000, "later".into()),
        ]
    );
}

#[test]
fn a_blank_line_ends_a_cue_only_before_the_next_timing_line() {
    let text = "1\n00:00:01,000 --> 00:00:02,000\nfirst\n\n12\n\nstill first\n\n\n2\n\
                00:00:03,000 --> 00:00:04,000 X1:1 X2:2 Y1:1 Y2:2\nsecond\n\
                00:00:05,000 --> 00:00:06,000\nno index or blank line before\n";
    assert_eq!(
        read(text),
        vec![
            (1000, 1000, "first\\N12\\Nstill first".into()),
            (3000, 1000, "second".into()),
            (5000, 1000, "no index or blank line before".into()),
        ]
    );
}

#[test]
fn trims_spaces_and_drops_empty_cues() {
    let text = "1\n00:00:01,000 --> 00:00:02,000\n  lead  \n  tab\t \n\n\
                2\n00:00:03,000 --> 00:00:04,000\n\n3\n00:00:05,000 --> 00:00:06,000\nk {\\b1}\n\n4\n00:00:07,000 --> 00:00:08,000\nr <br> x\n";
    assert_eq!(
        read(text),
        vec![
            (1000, 1000, "lead\\Ntab\t".into()),
            (5000, 1000, "k".into()),
            (7000, 1000, "r \\N x".into()),
        ]
    );
}

#[test]
fn leaves_out_cues_that_arent_utf8() {
    let data =
        b"1\n00:00:01,000 --> 00:00:02,000\nCaf\xE9\n\n2\n00:00:03,000 --> 00:00:04,000\nok\n";
    let events = parse(&split(data, &Limits::default()).unwrap()).events;
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].text, "ok");
    assert_eq!(events[0].read_order, 0);
}

#[test]
fn reads_matroska_blocks_as_cue_text() {
    assert_eq!(block_text("<i>a</i>\r\nb\r\n"), "{\\i1}a{\\i0}\\Nb");
}
