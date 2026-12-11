use super::*;

fn style() -> Style {
    Style {
        font_name: "Lato".to_owned(),
        font_size: 20.0,
        primary: 0x00FF_FFFF,
        outline_colour: 0x8000_0000,
        ..Style::default()
    }
}

fn read(text: &str) -> Parsed {
    parse(text, &style(), false)
}

fn texts(parsed: &Parsed) -> Vec<&str> {
    parsed.spans.iter().map(|s| s.text.as_str()).collect()
}

#[test]
fn reads_escapes_and_blocks() {
    let parsed = read("One\\Ntwo\\nthree\\hfour \\x {comment}{\\i1}it{unclosed");
    assert_eq!(
        texts(&parsed),
        ["One\ntwo three\u{A0}four \\x ", "it{unclosed"]
    );
    let hard = parse("a\\nb", &style(), true);
    assert_eq!(texts(&hard), ["a\nb"]);
}

#[test]
fn starts_from_the_style() {
    let look = &read("x").looks[0];
    assert_eq!(look.font, "Lato");
    assert_eq!((look.size, look.weight, look.italic), (20.0, 400, false));
    assert_eq!(look.colours, [0xFF_FFFF, 0xFF_FF00, 0, 0]);
    assert_eq!(look.alphas, [0, 0, 0x80, 0]);
    assert_eq!((look.border, look.shadow), (2.0, 2.0));
}

#[test]
fn follows_the_tags_in_scope() {
    let parsed = read(
        "{\\b1\\i1\\fn Other Font \\fs30\\c&H0000FF&\\3c&H00FF00&\\4c&HFF0000&\\bord4\\shad1}a\
         {\\alpha&H40&\\2a&H10&}b{\\b0\\i0\\fn\\fs\\c\\bord-1\\shad\\1a}c{\\b900}d{\\b5}e",
    );
    let looks: Vec<&Look> = parsed.spans.iter().map(|s| &parsed.looks[s.look]).collect();
    let [a, b, c, d, e] = looks[..] else {
        panic!("{looks:?}");
    };
    assert_eq!(
        (a.weight, a.italic, a.font.as_str(), a.size),
        (700, true, "Other Font", 30.0)
    );
    assert_eq!(
        a.colours,
        [0x00_00FF, 0xFF_FF00, 0x00_FF00, 0xFF_0000],
        "0xBBGGRR"
    );
    assert_eq!((a.border, a.shadow), (4.0, 1.0));
    assert_eq!(b.alphas, [0x40, 0x10, 0x40, 0x40]);
    assert_eq!(
        (c.weight, c.italic, c.font.as_str(), c.size),
        (400, false, "Lato", 20.0)
    );
    assert_eq!(c.colours[0], 0xFF_FFFF, "\\c alone is the style's colour");
    assert_eq!(c.border, 2.0, "a negative outline is the style's");
    assert_eq!(c.shadow, 2.0);
    assert_eq!(
        c.alphas,
        [0, 0x10, 0x40, 0x40],
        "\\1a alone is the style's alpha"
    );
    assert_eq!(d.weight, 900);
    assert_eq!(e.weight, 400);
}

#[test]
fn takes_the_first_alignment_position_and_fade() {
    let parsed = read("{\\an8\\pos(10.5,20)\\fad(100,200)}a{\\an2\\pos(1,2)\\fad(5,5)\\an0}b");
    assert_eq!(parsed.alignment, Some(8));
    assert_eq!(parsed.pos, Some((10.5, 20.0)));
    assert_eq!(parsed.fade, Some((100.0, 200.0)));
    let bad = read("{\\an10\\pos(1)\\fad(a,b)}x");
    assert_eq!((bad.alignment, bad.pos, bad.fade), (None, None, None));
    assert_eq!(
        read("{\\an0\\an4}x").alignment,
        Some(4),
        "an invalid \\an isn't the first"
    );
}

#[test]
fn skips_tags_out_of_scope_without_misreading_them() {
    let parsed = read(
        "{\\blur3\\be1\\bord2\\fscx150\\fsp4\\frz10\\iclip(0,0,1,1)\\clip(1,2,3,4)\\t(\\b1)\\move(1,2,3,4)\\alpha&H00&}x",
    );
    let look = &parsed.looks[0];
    assert_eq!((look.weight, look.size, look.italic), (400, 20.0, false));
    assert_eq!(parsed.pos, None);
    assert_eq!(texts(&parsed), ["x"]);
}

#[test]
fn hides_drawings() {
    let parsed = read("a{\\p1}m 0 0 l 10 0 10 10{\\p0}b");
    assert_eq!(texts(&parsed), ["ab"]);
}

#[test]
fn keeps_one_look_for_equal_runs() {
    let parsed = read("a{\\b1}b{\\b0}c");
    assert_eq!(parsed.looks.len(), 2);
    let looks: Vec<usize> = parsed.spans.iter().map(|s| s.look).collect();
    assert_eq!(looks, [0, 1, 0]);
}

#[test]
fn reads_at_most_max_chars_of_text() {
    let long = format!("{}{{\\b1}}", "a".repeat(MAX_CHARS + 10));
    let parsed = read(&long);
    assert_eq!(
        parsed
            .spans
            .iter()
            .map(|s| s.text.chars().count())
            .sum::<usize>(),
        MAX_CHARS
    );
    // Braces that never close are text, read once, not searched for again and again.
    let braces = "{".repeat(200_000);
    crate::work::take();
    let parsed = read(&braces);
    assert_eq!(parsed.spans[0].text.len(), MAX_CHARS);
    let scanned = crate::work::take().scanned;
    assert!(scanned <= braces.len() as u64, "{scanned}");
}

#[test]
fn finds_repeated_looks_without_comparing_each() {
    let text: String = (0..3000)
        .map(|i| format!("{{\\1c&H{:06X}&}}x", i % 1500))
        .collect();
    crate::work::take();
    let parsed = read(&text);
    assert_eq!(parsed.looks.len(), 1500);
    assert_eq!(parsed.spans.len(), 3000);
    // One look found per run of text; comparing with each came to over two million.
    let looks = crate::work::take().looks;
    assert!(looks <= 3000, "{looks}");
}
