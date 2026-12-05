use super::*;
use crate::{Event, Script};

fn vtt(script: Option<Script>, events: &[(i64, &str, &str)]) -> String {
    let events = (0..)
        .zip(events)
        .map(|(order, &(ms, style, text))| Event {
            read_order: order,
            style: style.to_owned(),
            ..Event::plain(ms * 1_000_000, 1_000_000_000, text.to_owned())
        })
        .collect();
    to_webvtt(&Subtitles { script, events })
}

fn cue(text: &str) -> String {
    let out = vtt(None, &[(0, "Default", text)]);
    out.strip_prefix("WEBVTT\n\n00:00.000 --> 00:01.000\n")
        .unwrap()
        .strip_suffix('\n')
        .unwrap()
        .to_owned()
}

#[test]
fn writes_cues_by_start_time_with_short_and_long_timestamps() {
    let out = vtt(
        None,
        &[(3_723_004, "Default", "late"), (1_500, "Default", "a\\Nb")],
    );
    assert_eq!(
        out,
        "WEBVTT\n\n00:01.500 --> 00:02.500\na\nb\n\n01:02:03.004 --> 01:02:04.004\nlate\n"
    );
}

#[test]
fn keeps_bold_italic_and_underline() {
    assert_eq!(
        cue("{\\i1}a{\\i0} {\\b1}b{\\b0} {\\u1}c{\\u0} {\\s1}s"),
        "<i>a</i> <b>b</b> <u>c</u> s"
    );
    // Closing an outer tag reopens the inner one where text follows.
    assert_eq!(cue("{\\b1}x{\\i1}y{\\b0}z"), "<b>x<i>y</i></b><i>z</i>");
    assert_eq!(cue("{\\i1}{\\i1}d{\\i0}e"), "<i>d</i>e");
    assert_eq!(cue("{\\u1}c{\\r}d {\\b700}heavy"), "<u>c</u>d heavy");
    assert_eq!(cue("{\\i1}open"), "<i>open</i>");
}

#[test]
fn leaves_out_what_webvtt_cant_show() {
    assert_eq!(
        cue("{\\pos(1,2)\\c&H00FF00&}Sign {\\p1}m 0 0 l 1 1{\\p0}after"),
        "Sign after"
    );
    assert_eq!(cue("{a comment}x"), "x");
    assert_eq!(cue("a\\N\\N{\\i1}\\Nb\\N"), "a\n<i>b</i>");
    assert_eq!(cue(""), "");
    assert_eq!(cue("  {\\i1} lead  \\N  b "), "<i>lead  \n  b </i>");
}

#[test]
fn escapes_text_and_reads_ass_escapes() {
    assert_eq!(cue("Tom & Jerry <3 -->"), "Tom &amp; Jerry &lt;3 --&gt;");
    assert_eq!(
        cue("hard\\hspace \\{x\\} \\\u{2060}N \\q {"),
        "hard\u{A0}space {x} \\N \\q {"
    );
}

#[test]
fn wraps_cues_in_their_styles_flags() {
    let script = Script {
        header: [
            "[V4+ Styles]",
            "Format: Name, Bold, Italic, Underline",
            "Style: Default,0,0,0",
            "Style: All,-1,1,1",
        ]
        .map(String::from)
        .to_vec(),
        trailer: Vec::new(),
    };
    let out = vtt(Some(script), &[(0, "All", "x {\\i1}y{\\i0}")]);
    assert!(
        out.ends_with("\n<b><i><u>x <i>y</i></u></i></b>\n"),
        "{out}"
    );
}

#[test]
fn rounds_times_to_milliseconds() {
    let event = Event {
        duration_ns: 1_499_600,
        ..Event::plain(2_500_400, 0, "x".into())
    };
    let out = to_webvtt(&Subtitles {
        script: None,
        events: vec![event],
    });
    assert!(out.contains("00:00.003 --> 00:00.004"), "{out}");
}
