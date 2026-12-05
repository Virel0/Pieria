use pieria_core::Limits;

use super::*;
use crate::lines::split;

const SCRIPT: &str = "[Script Info]\r\nScriptType: v4.00+\r\n\r\n[Events]\r\n\
    Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\r\n\r\n\
    Dialogue: 1,0:00:02.00,0:00:03.50,Sign,Ann,10,0000,0,fx,Hi, there {\\i1}you\r\n\
    ; a comment\r\nComment: 0,0:00:00.00,0:00:01.00,Default,,0,0,0,,note\r\n\
    Dialogue: Marked=0,0:00:00.00,0:00:01.00,Default,,0,0,0,,first\r\n\
    Dialogue: 0,0:00:00.00,0:00:01.00,Default,too,few\r\n\
    Dialogue: 0,bad,0:00:01.00,Default,,0,0,0,,bad time\r\n\r\n[Fonts]\r\n";

#[test]
fn splits_header_events_and_trailer() {
    let parsed = parse(&split(SCRIPT.as_bytes(), &Limits::default()).unwrap());
    let script = parsed.script.unwrap();
    assert_eq!(script.header.len(), 5);
    assert_eq!(script.header[4], EVENT_FORMAT_LINE);
    assert_eq!(
        script.trailer,
        vec![
            "",
            "; a comment",
            "Comment: 0,0:00:00.00,0:00:01.00,Default,,0,0,0,,note",
            "",
            "[Fonts]"
        ]
    );
    let events = parsed.events;
    assert_eq!(events.len(), 2);
    let e = &events[0];
    assert_eq!(
        (e.start_ns, e.duration_ns, e.layer, e.read_order),
        (2_000_000_000, 1_500_000_000, 1, 0)
    );
    assert_eq!(
        [
            &e.style,
            &e.name,
            &e.margin_l,
            &e.margin_r,
            &e.margin_v,
            &e.effect,
            &e.text
        ],
        [
            "Sign",
            "Ann",
            "10",
            "0000",
            "0",
            "fx",
            "Hi, there {\\i1}you"
        ]
    );
    assert_eq!(
        (
            events[1].layer,
            events[1].read_order,
            events[1].text.as_str()
        ),
        (0, 1, "first")
    );
}

const EVENT_FORMAT_LINE: &str =
    "Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text";

#[test]
fn a_script_without_an_events_section_ends_its_header_at_the_first_dialogue() {
    let text = "[Script Info]\nDialogue: 0,0:00:00.00,0:00:01.00,Default,,0,0,0,,x\n";
    let parsed = parse(&split(text.as_bytes(), &Limits::default()).unwrap());
    assert_eq!(parsed.script.unwrap().header, vec!["[Script Info]"]);
    assert_eq!(parsed.events.len(), 1);
}

#[test]
fn reads_matroska_blocks_and_their_read_order() {
    let e = block("7,2,Sign,Ann,0,0,0,,Text, with commas\r\n", 5, 10).unwrap();
    assert_eq!(
        (e.read_order, e.layer, e.start_ns, e.duration_ns),
        (7, 2, 5, 10)
    );
    assert_eq!(
        (e.style.as_str(), e.text.as_str()),
        ("Sign", "Text, with commas")
    );
    assert!(block("x,0,Default,,0,0,0,,t", 0, 0).is_none());
    assert!(block("1,0,Default", 0, 0).is_none());
}

#[test]
fn keeps_codec_private_after_the_format_line_as_trailer() {
    let private = b"[Script Info]\n[Events]\nFormat: Layer, Text\nComment: 0,x\n";
    let script = script(private, &Limits::default()).unwrap();
    assert_eq!(
        script.header,
        vec!["[Script Info]", "[Events]", "Format: Layer, Text"]
    );
    assert_eq!(script.trailer, vec!["Comment: 0,x"]);
}
