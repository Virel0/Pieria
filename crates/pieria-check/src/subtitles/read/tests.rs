use super::*;

fn event(text: &str, style: &str) -> Event {
    Event {
        start_ns: 0,
        duration_ns: 1,
        read_order: 0,
        layer: 0,
        style: style.to_owned(),
        name: String::new(),
        margin_l: String::new(),
        margin_r: String::new(),
        margin_v: String::new(),
        effect: String::new(),
        text: text.to_owned(),
    }
}

#[test]
fn a_line_is_placed_by_its_tags_or_its_style() {
    let style = |name: &str, alignment| Style {
        name: name.to_owned(),
        alignment,
        ..Style::default()
    };
    let styles = [style("Foot", 2), style("Top", 8)];
    for (text, named, expected) in [
        ("Hello", "Foot", Shown::Plain),
        ("Hello", "Unknown", Shown::Plain),
        ("Hello", "Top", Shown::Placed),
        ("{\\i1}Hello{\\i0}\\Nyou", "Foot", Shown::Plain),
        // A tag that starts as another does.
        ("{\\alpha&H80&\\kern}Hello", "Foot", Shown::Plain),
        ("{\\an8}Hello", "Foot", Shown::Placed),
        ("{\\an2}Hello", "Top", Shown::Plain),
        ("{\\a6}Hello", "Foot", Shown::Placed),
        ("{\\fs12\\pos(3,4)}Hello", "Foot", Shown::Placed),
        ("{\\move(1,2,3,4)}Hello", "Foot", Shown::Placed),
        ("{\\k20}Hel{\\kf9}lo", "Foot", Shown::Placed),
        ("{\\p1}m 0 0 l 1 1", "Foot", Shown::Placed),
        ("{\\p0}Hello", "Foot", Shown::Plain),
        ("", "Foot", Shown::Blank),
        ("{\\pos(3,4)} \\N\\h", "Foot", Shown::Blank),
        ("{unclosed", "Foot", Shown::Plain),
    ] {
        assert_eq!(shown(&event(text, named), &styles), expected, "{text}");
    }
    let mut scrolls = event("Hello", "Foot");
    scrolls.effect = "Banner;5".to_owned();
    assert_eq!(shown(&scrolls, &styles), Shown::Placed);
}

#[test]
fn a_few_are_spread_over_all() {
    let of = |len, most| spread(len, most).collect::<Vec<_>>();
    assert_eq!(of(0, 3), []);
    assert_eq!(of(2, 3), [0, 1]);
    assert_eq!(of(9, 3), [1, 4, 7]);
    assert_eq!(of(100, 1), [50]);
}
