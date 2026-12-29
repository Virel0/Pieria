use super::*;

#[test]
fn scripts_and_shortcuts_by_their_first_line() {
    for script in [
        "#!/bin/sh\necho hello\n",
        "@ECHO OFF\r\necho hello\r\n",
        "\u{FEFF}<?php echo 1;",
        "<script>1</script>",
        "Windows Registry Editor Version 5.00\r\n",
    ] {
        assert_eq!(kind(script.as_bytes()), Some(Kind::Script), "{script}");
    }
    let shortcut = b"[InternetShortcut]\r\nURL=https://example.com/\r\n";
    assert_eq!(kind(shortcut), Some(Kind::InternetShortcut));
    let launcher = b"[Desktop Entry]\nExec=true\n";
    assert_eq!(kind(launcher), Some(Kind::DesktopEntry));
}

#[test]
fn markup_by_its_first_element() {
    let web = "<?xml version=\"1.0\"?>\n<!DOCTYPE plist PUBLIC \"x\" \"y\">\n<plist version=\"1.0\">\
               <dict><key>URL</key><string>https://example.com/</string></dict></plist>";
    assert_eq!(kind(web.as_bytes()), Some(Kind::WebLocation));
    assert_eq!(kind(b"<!doctype HTML>\n<p>"), Some(Kind::Html));
    let svg = b"<?xml version='1.0'?><!-- a > b --><svg xmlns='x'/>";
    assert_eq!(kind(svg), Some(Kind::Svg));
    assert_eq!(kind(b"<FictionBook xmlns='x'>"), Some(Kind::FictionBook));
    assert_eq!(kind(b"<movie><title>One</title></movie>"), Some(Kind::Text));
    assert_eq!(kind(b"<!-- never closed"), Some(Kind::Text));
}

#[test]
fn subtitles_and_plain_text_in_any_encoding() {
    let srt = b"1\n00:00:01,000 --> 00:00:02,000\nCaf\xE9\n";
    assert_eq!(kind(srt), Some(Kind::SubRip));
    assert_eq!(kind(b"WEBVTT\n\n"), Some(Kind::WebVtt));
    assert_eq!(kind(b"[Script Info]\nTitle: x\n"), Some(Kind::Ass));
    let wide: Vec<u8> = "\u{FEFF}Notes\n"
        .encode_utf16()
        .flat_map(u16::to_le_bytes)
        .collect();
    assert_eq!(kind(&wide), Some(Kind::Text));
    assert_eq!(kind(b"one\0two"), None);
    assert_eq!(kind(b"\x9A\xF3\xE1\x88"), None);
}
