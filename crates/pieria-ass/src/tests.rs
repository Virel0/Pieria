use super::*;

fn lato() -> Vec<Vec<u8>> {
    fonts::tests::lato()
}

fn script(events: &str) -> Subtitles {
    let text = format!(
        "[Script Info]\nPlayResX: 640\nPlayResY: 360\n\n[V4+ Styles]\n\
         Format: Name, Fontname, Fontsize, Outline, Shadow, Alignment\n\
         Style: Default,Lato,40,2,2,2\n\n[Events]\n\
         Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n{events}"
    );
    pieria_subs::read_file(text.as_bytes(), &Limits::default()).unwrap()
}

fn renderer(subtitles: &Subtitles) -> Renderer {
    Renderer::new(subtitles, lato(), None, 640, 360, &Limits::default()).unwrap()
}

#[test]
fn draws_the_events_showing_in_order() {
    let subtitles = script(
        "Dialogue: 1,0:00:01.00,0:00:03.00,Default,,0,0,0,,Over\n\
         Dialogue: 0,0:00:02.00,0:00:04.00,Default,,0,0,0,,{\\an8}Under\n\
         Dialogue: 0,0:00:00.00,0:00:01.00,Default,,0,0,0,,Before\n",
    );
    let mut r = renderer(&subtitles);
    let at = |r: &mut Renderer, s: f64| r.render((s * 1e9) as i64).unwrap();
    assert_eq!(at(&mut r, 0.5).len(), 1);
    assert_eq!(
        at(&mut r, 1.0).len(),
        1,
        "an event ends where the next starts"
    );
    let both = at(&mut r, 2.5);
    assert_eq!(both.len(), 2);
    assert!(
        both[0].y < 100 && both[1].y > 250,
        "layer 0 first, then layer 1"
    );
    assert!(at(&mut r, 4.0).is_empty());
    assert_eq!(at(&mut r, 2.5), both, "the same again, after jumping back");
    for image in &both {
        assert_eq!(
            image.pixels.len(),
            (image.width * image.height * 4) as usize
        );
        assert!(image.x >= 0 && image.y >= 0);
        assert!(image.x as u32 + image.width <= 640 && image.y as u32 + image.height <= 360);
    }
}

#[test]
fn moves_overlapping_events_apart() {
    let subtitles = script(
        "Dialogue: 0,0:00:00.00,0:00:05.00,Default,,0,0,0,,One\n\
         Dialogue: 0,0:00:01.00,0:00:05.00,Default,,0,0,0,,Two\n",
    );
    let mut r = renderer(&subtitles);
    let first = r.render(500_000_000).unwrap()[0].clone();
    let both = r.render(1_500_000_000).unwrap();
    assert_eq!(both[0].y, first.y);
    assert!(
        both[1].y + both[1].height as i32 <= first.y + 10,
        "{} {}",
        both[1].y,
        first.y
    );
}

#[test]
fn draws_text_whose_font_is_missing_with_the_fallback_or_not_at_all() {
    let subtitles = script("Dialogue: 0,0:00:00.00,0:00:01.00,Default,,0,0,0,,{\\fnNone}Text\n");
    let limits = Limits::default();
    let mut none = Renderer::new(&subtitles, Vec::new(), None, 64, 36, &limits).unwrap();
    assert!(none.render(0).unwrap().is_empty());
    let mut fallback =
        Renderer::new(&subtitles, Vec::new(), lato().pop(), 64, 36, &limits).unwrap();
    assert_eq!(fallback.render(0).unwrap().len(), 1);
}

#[test]
fn keeps_within_the_limits() {
    let subtitles =
        script("Dialogue: 0,0:00:00.00,0:00:01.00,Default,,0,0,0,,{\\fs100000\\bord1000}W\n");
    let limits = Limits {
        max_allocation: 640 * 360 * 6,
        ..Limits::default()
    };
    // A huge size still makes a picture no larger than the frame.
    let mut r = Renderer::new(&subtitles, lato(), None, 640, 360, &limits).unwrap();
    for image in r.render(0).unwrap() {
        assert!(image.width <= 640 && image.height <= 360);
    }
    let tight = Limits {
        max_allocation: 1000,
        ..Limits::default()
    };
    assert!(Renderer::new(&subtitles, lato(), None, 640, 360, &tight).is_err());
    assert!(Renderer::new(&subtitles, lato(), None, 0, 360, &limits).is_err());
    let small = Limits {
        max_allocation: 2000,
        ..Limits::default()
    };
    let mut r = Renderer::new(&subtitles, lato(), None, 10, 10, &small).unwrap();
    let many = script(&"Dialogue: 0,0:00:00.00,0:00:01.00,Default,,0,0,0,,{\\fs500}W\n".repeat(6));
    let mut crowded = Renderer::new(&many, lato(), None, 10, 10, &small).unwrap();
    assert!(r.render(0).is_ok());
    assert!(
        crowded.render(0).is_err(),
        "six full-frame pictures pass the limit"
    );
}

#[test]
fn draws_subtitles_without_a_script() {
    let mut subtitles = script("Dialogue: 0,0:00:00.00,0:00:01.00,Default,,0,0,0,,Plain\n");
    subtitles.script = None;
    let mut r = Renderer::new(
        &subtitles,
        Vec::new(),
        lato().pop(),
        640,
        360,
        &Limits::default(),
    )
    .unwrap();
    assert_eq!(r.render(0).unwrap().len(), 1);
}
