use super::*;
use crate::work;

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

fn big(events: &str, scaled: bool, play_res: u32) -> Subtitles {
    let text = format!(
        "[Script Info]\nPlayResX: {play_res}\nPlayResY: {play_res}\nScaledBorderAndShadow: {}\n\n\
         [V4+ Styles]\nFormat: Name, Fontname, Fontsize, Outline, Shadow, Alignment\n\
         Style: Default,Lato,60,2,2,2\nStyle: Wide,Lato,60,1000000000000,0,2\n\n[Events]\n\
         Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n{events}",
        if scaled { "yes" } else { "no" }
    );
    pieria_subs::read_file(text.as_bytes(), &Limits::default()).unwrap()
}

fn line(style: &str, text: &str) -> String {
    format!("Dialogue: 0,0:00:00.00,0:00:05.00,{style},,0,0,0,,{text}\n")
}

#[test]
fn draws_huge_outlines_and_shadows_without_panicking() {
    let cases = [
        (line("Default", "{\\bord10000000000}Hi"), false, 1920),
        (line("Default", "{\\bord1000000000000000000}Hi"), true, 1920),
        (line("Default", "{\\shad1e15\\fs1e30}Hi"), true, 1920),
        (line("Default", "{\\bord10000000}Hi"), true, 1),
        (line("Wide", "Hi"), true, 1920),
        (
            line("Default", "{\\pos(1e30,-1e30)\\bord1e12}Hi"),
            true,
            1920,
        ),
    ];
    for (events, scaled, play_res) in cases {
        let subtitles = big(&events, scaled, play_res);
        let mut r =
            Renderer::new(&subtitles, lato(), None, 1920, 1080, &Limits::default()).unwrap();
        for image in r.render(1_000_000_000).unwrap() {
            assert!(image.width <= 1920 && image.height <= 1080, "{events}");
        }
    }
}

/// Renders `events` once on a `width` × `height` frame, giving the pictures and the work it
/// took (counted, not timed, so the bounds hold on any machine and build).
fn measured(events: &str, width: u32, height: u32) -> (Vec<Image>, work::Work) {
    let subtitles = big(events, true, 1920);
    let mut r = Renderer::new(&subtitles, lato(), None, width, height, &Limits::default()).unwrap();
    work::take();
    let images = r.render(1_000_000_000).unwrap();
    (images, work::take())
}

fn pixels(images: &[Image]) -> u64 {
    images
        .iter()
        .map(|i| u64::from(i.width) * u64::from(i.height))
        .sum()
}

#[test]
fn many_looks_in_one_event_stay_cheap() {
    let looks: String = (0..1600).map(|i| format!("{{\\1c&H{i:06X}&}}W ")).collect();
    let (images, work) = measured(&line("Default", &looks), 1920, 1080);
    assert_eq!(images.len(), 1);
    // Painting is bounded by the picture, not by the looks: every look and layer painting
    // the whole picture came to thousands of times its pixels.
    assert!(
        work.painted <= draw::PAINT_BUDGET * pixels(&images),
        "{work:?}"
    );
    // One look found per run of text, where comparing with each came to over a million.
    assert!(work.looks <= 1600, "{work:?}");
}

#[test]
fn many_events_at_once_stay_cheap() {
    let offscreen = line("Default", "{\\an8}The same line").replace(",0,0,0,,", ",0,0,-100000,,");
    let (images, some) = measured(&offscreen.repeat(3000), 640, 360);
    assert!(images.is_empty());
    let (_, more) = measured(&offscreen.repeat(6000), 640, 360);
    // Placing events apart looks at each box once per event placed, at most MAX_SHOWN of
    // them, however many the script has.
    let most = (MAX_SHOWN * MAX_SHOWN / 2) as u64;
    assert_eq!(some.compared, more.compared);
    assert!(more.compared <= most, "{more:?}");
    let (images, work) = measured(
        &line("Default", "The same line of dialogue").repeat(4000),
        640,
        360,
    );
    // Events new on screen are drawn within the budget of one call, plus the one that
    // passed it.
    assert!(
        work.points <= NEW_POINTS + outline::MAX_POINTS as u64,
        "{work:?}"
    );
    let frame = 640 * 360;
    assert!(
        work.painted <= NEW_PAINT * frame + draw::PAINT_BUDGET * frame,
        "{work:?}"
    );
    assert!(!images.is_empty());
}

#[test]
fn a_huge_event_stays_cheap() {
    // 300 letters already run past both sides of the frame.
    let (images, wide) = measured(&line("Default", &"a".repeat(300)), 1920, 1080);
    assert_eq!(images.len(), 1);
    let (images, work) = measured(&line("Default", &"a".repeat(1_000_000)), 1920, 1080);
    assert_eq!(images.len(), 1);
    // Only the letters near the frame are pathed, as many as for the 300 (give or take one at
    // each side); every letter of the million was.
    assert!(
        work.points <= wide.points * 11 / 10,
        "{work:?} against {wide:?}"
    );
}

#[test]
fn draws_a_pile_of_new_events_over_several_frames() {
    let heavy = line(
        "Default",
        &format!("{{\\pos(960,540)\\fs12\\bord3}}{}", "W@ ".repeat(1365)),
    );
    let subtitles = big(&heavy.repeat(6), true, 1920);
    let mut r = Renderer::new(&subtitles, lato(), None, 1920, 1080, &Limits::default()).unwrap();
    let first = r.render(1_000_000_000).unwrap().len();
    assert!((1..6).contains(&first), "{first}");
    let mut later = first;
    for frame in 1..6 {
        later = r.render(1_000_000_000 + frame).unwrap().len();
    }
    assert_eq!(later, 6, "the rest come in on the following frames");
}

#[test]
fn a_frame_that_passes_new_can_be_drawn_whole() {
    let subtitles = big(&line("Default", "{\\fs2000}W"), true, 1920);
    let (w, h) = (64u32, 36u32);
    let exact = Limits {
        max_allocation: u64::from(w * h) * 6,
        ..Limits::default()
    };
    let mut r = Renderer::new(&subtitles, lato(), None, w, h, &exact).unwrap();
    assert_eq!(r.render(1_000_000_000).unwrap().len(), 1);
    let short = Limits {
        max_allocation: u64::from(w * h) * 5,
        ..Limits::default()
    };
    assert!(Renderer::new(&subtitles, lato(), None, w, h, &short).is_err());
}

#[test]
fn draws_text_whose_font_is_missing_with_the_built_in_font() {
    let subtitles = script("Dialogue: 0,0:00:00.00,0:00:01.00,Default,,0,0,0,,{\\fnNone}Text Ωж\n");
    let sources = FontSources {
        bundled: true,
        ..FontSources::default()
    };
    let limits = Limits::default();
    let mut r = Renderer::with_sources(&subtitles, sources, 640, 360, &limits).unwrap();
    let images = r.render(0).unwrap();
    assert_eq!(images.len(), 1);
    assert!(images[0].pixels.chunks(4).filter(|p| p[3] > 0).count() > 500);
}

#[test]
fn moves_text_after_italic_text_on_by_its_overhang() {
    // libass moved an upright H after a slanted Noto Sans H by about 9.5 pixels at size 100
    // (the slanted H's reach past its advance), and an upright H after a slanted full stop not
    // at all.
    let place = |text: &str| {
        let line = format!(
            "Dialogue: 0,0:00:00.00,0:00:01.00,Default,,0,0,0,,{{\\an7\\pos(10,10)\\fs100\\bord0\\shad0}}{text}\n"
        );
        let sources = FontSources {
            bundled: true,
            ..FontSources::default()
        };
        let mut r =
            Renderer::with_sources(&script(&line), sources, 640, 360, &Limits::default()).unwrap();
        let image = r.render(0).unwrap().remove(0);
        image.x + image.width as i32
    };
    let shift = place("{\\i1}H{\\i0}H") - place("HH");
    assert!((9..=10).contains(&shift), "{shift}");
    assert_eq!(place("{\\i1}H.{\\i0}H"), place("H.H"));
    assert_eq!(
        place("{\\i1}HH"),
        place("{\\i1}H{\\b1}H") - 1,
        "no move between italic looks"
    );
}
