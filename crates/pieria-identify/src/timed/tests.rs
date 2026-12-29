use super::commands::{COMMANDS, EVENT};
use super::*;
use crate::testing::quick;

const SRT: &str = "1\n00:00:01,000 --> 00:00:02,000\nHello\n- there\n\n\
                   2\n00:00:03,000 --> 00:00:04,000 X1:0\n1984\n\n";
const VTT: &str = "WEBVTT - a title\nKind: captions\n\nNOTE\nBy hand\n\nSTYLE\n::cue { color: red }\n\n\
                   intro\n00:01.000 --> 00:02.000 align:start\nHello\nthere\n\n\
                   00:03.000 --> 00:04.000\nBye\n";
const ASS: &str = "[Script Info]\n; A comment\nTitle: One\n\n[V4+ Styles]\nFormat: Name, Fontname\n\
                   Style: Default,Sans\n\n[Fonts]\nfontname: sans_0.ttf\nM5A:3!\"#$%&\n\n[Events]\n\
                   Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
                   Comment: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,note\n\
                   Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,Hello, you\n";

/// A subtitle file's report, which has to be of a subtitle.
fn of(text: &str) -> Text {
    let report = quick(text.as_bytes());
    assert_eq!(report.group, Group::Subtitle);
    report.text.unwrap()
}

fn line(line: u64, length: u64) -> Stretch {
    Stretch { line, length }
}

/// Base64 of made-up bytes, `len` characters of it.
fn base64(len: usize) -> String {
    let letters = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let at = |i: usize| char::from(letters[(i * 37 + i / 7) % 64]);
    (0..len).map(at).collect()
}

#[test]
fn an_ordinary_subtitle_is_all_timed_text() {
    for (text, lines, attached) in [(SRT, 9, 0), (VTT, 16, 0), (ASS, 16, 1)] {
        let found = of(text);
        let want = Text {
            read: text.len() as u64,
            lines,
            untimed: 0,
            first_untimed: None,
            attached,
            long: Vec::new(),
            encoded: Vec::new(),
            commands: Vec::new(),
        };
        assert_eq!(found, want, "{text}");
        let crlf = of(&text.replace('\n', "\r\n"));
        assert_eq!((crlf.lines, crlf.untimed), (lines, 0));
        let wide = [0xFEFF].into_iter().chain(text.encode_utf16());
        let wide: Vec<u8> = wide.flat_map(u16::to_le_bytes).collect();
        assert_eq!(quick(&wide).text.unwrap().lines, lines);
    }
    assert_eq!(quick(b"just a note\n").text, None);
}

#[test]
fn lines_outside_any_cue_are_counted() {
    let untimed = |text: &str| {
        let found = of(text);
        (found.untimed, found.first_untimed)
    };
    // The last cue, of one line, keeps nine more after its blank line.
    let more = |lines: usize| format!("{SRT}{}", "more\n".repeat(lines));
    assert_eq!(untimed(&more(9)), (0, None));
    assert_eq!(untimed(&more(12)), (3, Some(19)));
    assert_eq!(
        untimed(&SRT.replace("- there", &format!("\n{}", "more\n".repeat(20)))),
        (11, Some(14))
    );
    assert_eq!(
        untimed(&SRT.replace("- there\n", &"more\n".repeat(20))),
        (0, None)
    );
    assert_eq!(untimed(&format!("one\n7\ntwo\n\n{SRT}")), (3, Some(1)));
    assert_eq!(
        untimed(&format!(
            "7

{SRT}"
        )),
        (1, Some(1)),
        "a number alone"
    );
    assert_eq!(untimed(&format!("{VTT}\none\ntwo\nthree\n")), (3, Some(18)));
    assert_eq!(untimed(&format!("{ASS}one\nRun: this\n")), (2, Some(17)));
    let fonts = ASS.replace("M5A:3", "no data at all");
    assert_eq!(untimed(&fonts), (1, Some(11)));
}

#[test]
fn only_lines_that_show_too_much_are_long() {
    let long = "word ".repeat(300);
    assert_eq!(of(&format!("{SRT}{long}\n")).long, [line(10, 1500)]);
    assert_eq!(of(&format!("{SRT}{}\n", "a ".repeat(500))).long, []);
    let event = |text: &str| of(&format!("{}{text}\n", ASS.trim_end())).long;
    assert_eq!(event(&long), [line(16, 1509)]);
    assert_eq!(event(&format!("{{{long}}}")), [], "not shown");
    let drawing = "{\\pos(1,2)\\p1}m 0 0 ".to_owned() + &"l 10 20 ".repeat(300);
    assert_eq!(event(&drawing), []);
    assert_eq!(event(&format!("{drawing}{{\\p0}}{long}")), [line(16, 1509)]);
}

#[test]
fn data_written_as_letters_is_told_from_words() {
    let encoded = |text: &str| of(&format!("{SRT}{text}\n")).encoded;
    assert_eq!(
        encoded(&format!("x = \"{}\";", base64(300))),
        [line(10, 300)]
    );
    assert_eq!(encoded(&base64(200)), []);
    // Lines of 60, over cues too.
    let data = base64(330);
    let lines: Vec<&str> = (0..6)
        .map(|i| &data[i * 60..data.len().min(i * 60 + 60)])
        .collect();
    assert_eq!(encoded(&lines.join("\n")), [line(10, 330)]);
    let cues: String = lines
        .iter()
        .map(|l| format!("5\n00:01:00,000 --> 00:01:01,000\n{l}\n\n"))
        .collect();
    assert_eq!(encoded(&cues), [line(12, 330)]);
    assert_eq!(encoded(&"4d5a90000300ff".repeat(20)), [line(10, 280)]);
    assert_eq!(encoded(&"A".repeat(400)), [], "a scream");
    assert_eq!(encoded(&"-".repeat(400)), []);
    assert_eq!(encoded(&"2024".repeat(100)), []);
}

#[test]
fn every_listed_command_is_found_and_talk_is_not() {
    for command in COMMANDS {
        let text = format!(
            "{SRT}Now {}rest\n",
            command.to_uppercase().replace(' ', "  ")
        );
        let found = of(&text).commands;
        assert!(
            found.iter().any(|c| c.line == 10 && c.command == *command),
            "{command}"
        );
    }
    let event = ASS.replace("Comment:", "Command:");
    let found = of(&event).commands;
    assert_eq!(
        (found.len(), found[0].line, found[0].command.as_str()),
        (1, 15, EVENT)
    );
    let talk = "Open PowerShell and type.\nWe curl our hair - daily.\nThe script <i>burned</i>.\n\
                He was in command: nobody spoke.\nThe bin/shed is full.\nInvoke the web, request it.\n\
                See www.example.com/bin for more.\nJavaScript is hard.\nGo to cmd, then see.\n";
    assert_eq!(of(&format!("{SRT}{talk}")).commands, []);
}

#[test]
fn a_text_named_as_a_subtitle_is_looked_at_too() {
    let script = b"#!/bin/sh\ncurl http://host.invalid/x\n";
    let limits = pieria_core::Limits::default();
    let named = |name| crate::identify(&script[..], Some(name), Depth::StartAndEnd, &limits);
    let found = named("srt").unwrap();
    assert_eq!(
        (found.kind, found.extension_fits),
        (Kind::Script, Some(false))
    );
    let text = found.text.unwrap();
    assert_eq!((text.untimed, text.commands.len()), (2, 3));
    assert_eq!(named("sh").unwrap().text, None);
}

#[test]
fn lists_and_reading_stop_at_their_limits() {
    let many = format!("{SRT}{}", "cmd.exe\n".repeat(700_000));
    let found = of(&many);
    assert_eq!((found.commands.len(), found.read), (MOST, 4 << 20));
    assert_eq!(
        crate::testing::full(many.as_bytes()).text.unwrap().read,
        many.len() as u64
    );
}
