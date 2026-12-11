use super::*;

fn event(start_ms: i64, end_ms: i64) -> Event {
    Event {
        start: start_ms * 1_000_000,
        end: end_ms * 1_000_000,
        order: 0,
        layer: 0,
        style: String::new(),
        margins: [None; 3],
        text: String::new(),
    }
}

#[test]
fn fades_in_and_out() {
    let e = event(1000, 3000);
    let at = |ms: i64, fade| e.fade_alpha(fade, ms * 1_000_000);
    assert_eq!(at(1000, None), 255);
    let fade = Some((500.0, 1000.0));
    assert_eq!(at(1000, fade), 0);
    assert_eq!(at(1250, fade), 128);
    assert_eq!(at(1500, fade), 255);
    assert_eq!(at(2500, fade), 128);
    assert_eq!(at(3000, fade), 0);
    // Fades longer than the event meet in the middle.
    assert_eq!(
        event(0, 100).fade_alpha(Some((1000.0, 1000.0)), 50_000_000),
        13
    );
}

#[test]
fn finds_styles_by_name_then_default() {
    let named = |name: &str| Style {
        name: name.to_owned(),
        ..Style::default()
    };
    let styles = [named("Sign"), named("Default")];
    assert_eq!(style(&styles, " *Sign ").name, "Sign");
    assert_eq!(style(&styles, "Other").name, "Default");
    assert_eq!(style(&styles[..1], "Other"), Style::default());
}

#[test]
fn takes_margins_the_event_sets() {
    let e = Event::from(&pieria_subs::Event {
        start_ns: 5,
        duration_ns: 10,
        read_order: 3,
        layer: 2,
        style: "S".to_owned(),
        name: String::new(),
        margin_l: "0010".to_owned(),
        margin_r: "0".to_owned(),
        margin_v: "x".to_owned(),
        effect: String::new(),
        text: "t".to_owned(),
    });
    assert_eq!((e.start, e.end, e.order, e.layer), (5, 15, 3, 2));
    assert_eq!(e.margins, [Some(10), None, None]);
}
