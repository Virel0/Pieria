use super::*;

/// Lines of `text` where every byte is 10 pixels wide, as text.
fn lines(text: &str, width: f32, style: u8) -> Vec<&str> {
    let advances = vec![10.0; text.len()];
    wrap(text, &advances, width, style)
        .into_iter()
        .map(|r| &text[r])
        .collect()
}

#[test]
fn breaks_at_the_end_of_the_line_in_style_1() {
    assert_eq!(lines("aaaa bb cc dd e", 100.0, 1), ["aaaa bb cc", "dd e"]);
    assert_eq!(lines("aaaa bb cc", 70.0, 1), ["aaaa bb", "cc"]);
}

#[test]
fn evens_lines_out_in_styles_0_and_3() {
    for style in [0, 3] {
        assert_eq!(
            lines("aaaa bb cc dd ee ff", 150.0, style),
            ["aaaa bb cc", "dd ee ff"]
        );
        assert_eq!(lines("aaaa bb cc", 70.0, style), ["aaaa", "bb cc"]);
    }
}

#[test]
fn does_not_wrap_in_style_2_or_short_lines() {
    assert_eq!(lines("aaaa bb cc", 30.0, 2), ["aaaa bb cc"]);
    assert_eq!(lines("aaaa bb", 1000.0, 0), ["aaaa bb"]);
    assert_eq!(lines("", 10.0, 0), [""]);
}

#[test]
fn breaks_only_at_plain_spaces() {
    let text = "aa\u{A0}bb cc";
    assert_eq!(lines(text, 60.0, 1), ["aa\u{A0}bb", "cc"]);
    assert_eq!(
        lines("aaaaaaaaaa", 30.0, 1),
        ["aaaaaaaaaa"],
        "a word wider than the line"
    );
    assert_eq!(lines(" lead  two", 40.0, 1), [" lead", "two"]);
}

#[test]
fn a_line_fits_when_its_ink_does() {
    // Ten bytes of 10 pixels, each glyph inked 1 pixel in from each side: 100 pixels of
    // advances, 98 of ink.
    let text = "aaaa bbbbb";
    let advances = vec![10.0; text.len()];
    let bearings = vec![(1.0, 1.0); text.len()];
    let fit = |width| -> Vec<&str> {
        super::lines(text, (&advances, &bearings), width, 1)
            .into_iter()
            .map(|r| &text[r])
            .collect()
    };
    assert_eq!(fit(98.0), ["aaaa bbbbb"]);
    assert_eq!(fit(97.0), ["aaaa", "bbbbb"]);
}
