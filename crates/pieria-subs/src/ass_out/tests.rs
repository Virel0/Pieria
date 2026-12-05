use super::*;
use crate::Script;

fn event(order: u64, start_ms: i64, duration_ms: i64, text: &str) -> Event {
    Event {
        read_order: order,
        ..Event::plain(
            start_ms * 1_000_000,
            duration_ms * 1_000_000,
            text.to_owned(),
        )
    }
}

#[test]
fn writes_a_default_header_for_subtitles_without_a_script() {
    let out = to_ass(&Subtitles {
        script: None,
        events: vec![event(0, 1000, 1500, "a\\Nb")],
    });
    let expected = [
        DEFAULT_HEADER.join("\n").as_str(),
        "\n",
        EVENT_FORMAT,
        "\nDialogue: 0,0:00:01.00,0:00:02.50,Default,,0,0,0,,a\\Nb\n",
    ]
    .concat();
    assert_eq!(out, expected);
}

#[test]
fn rounds_the_start_and_the_duration() {
    // As ffmpeg does: 3.005 s starts at 3.01, and 1.989 s later ends at 5.00.
    let out = to_ass(&Subtitles {
        script: None,
        events: vec![event(0, 3005, 1989, "x"), event(1, 4, 1, "y")],
    });
    assert!(out.contains("Dialogue: 0,0:00:03.01,0:00:05.00,"), "{out}");
    assert!(out.contains("Dialogue: 0,0:00:00.00,0:00:00.00,"), "{out}");
}

#[test]
fn keeps_a_scripts_header_order_and_trailer() {
    let script = Script {
        header: [
            "[Script Info]",
            "[V4+ Styles]",
            "[Events]",
            "Format: Layer, Text",
        ]
        .map(String::from)
        .to_vec(),
        trailer: vec!["Comment: 0,0:00:00.00,0:00:01.00,Default,,0,0,0,,c".into()],
    };
    let mut late = event(0, 5000, 1000, "first in the script");
    late.layer = 2;
    late.text.push('\n');
    let out = to_ass(&Subtitles {
        script: Some(script),
        events: vec![event(1, 0, 1000, "second"), late],
    });
    assert_eq!(
        out,
        "[Script Info]\n[V4+ Styles]\n[Events]\nFormat: Layer, Text\n\
         Dialogue: 2,0:00:05.00,0:00:06.00,Default,,0,0,0,,first in the script\n\
         Dialogue: 0,0:00:00.00,0:00:01.00,Default,,0,0,0,,second\n\
         Comment: 0,0:00:00.00,0:00:01.00,Default,,0,0,0,,c\n"
    );
}

#[test]
fn writes_ssa_dialogue_with_marked() {
    let script = Script {
        header: vec!["[V4 Styles]".into()],
        trailer: Vec::new(),
    };
    let out = to_ass(&Subtitles {
        script: Some(script),
        events: vec![event(0, 0, 1000, "x")],
    });
    assert!(out.ends_with("Dialogue: Marked=0,0:00:00.00,0:00:01.00,Default,,0,0,0,,x\n"));
}
