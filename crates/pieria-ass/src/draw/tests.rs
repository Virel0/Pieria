use super::*;
use crate::fonts::tests::lato;
use crate::fonts::{Choice, Fonts};
use crate::layout::Placed;
use crate::outline::{Canvas, Scalers};
use crate::tags::Look;
use pieria_core::Limits;
use pieria_subs::styles::Style;
use tiny_skia::PathBuilder;

fn look(border: f64, shadow: f64, fill_alpha: u8) -> Look {
    let mut look = Look::of(&Style {
        font_name: "Lato".to_owned(),
        outline: border,
        shadow,
        ..Style::default()
    });
    look.alphas[0] = fill_alpha;
    look
}

/// An 'I' at 60 pixels per em drawn with `looks[0]` at (20, 70), with the picture's box and its
/// pixels' alpha total.
fn draw_i(looks: &[Look], embolden: bool) -> Option<(i32, i32, u32, u32, u64)> {
    let fonts = Fonts::new(lato(), None);
    let id = fonts.faces[0]
        .font
        .charmap()
        .map_unicode('I')
        .unwrap()
        .to_u32();
    let choice = Choice {
        face: 0,
        embolden,
        slant: false,
    };
    let block = Block {
        glyphs: vec![Placed {
            id,
            choice,
            look: 0,
            ppem: 60.0,
            x: 0.0,
            y: 0.0,
        }],
        width: 20.0,
        height: 72.0,
    };
    let canvas = Canvas {
        fonts: &fonts,
        looks,
        border_scale: (2.0, 1.0),
        frame: (200, 100),
        limits: &Limits::default(),
    };
    let image = draw(&block, (20.0, 70.0), &canvas, &mut Scalers::default())
        .unwrap()
        .0?;
    let alpha = image.pixels.chunks(4).map(|p| u64::from(p[3])).sum();
    Some((image.x, image.y, image.width, image.height, alpha))
}

#[test]
fn draws_outline_and_shadow_around_the_glyph() {
    let (x, y, w, h, plain) = draw_i(&[look(0.0, 0.0, 0)], false).unwrap();
    assert!(x >= 18 && y >= 10 && w < 20 && h < 60, "{x} {y} {w} {h}");
    let (bx, _, bw, _, outlined) = draw_i(&[look(2.0, 0.0, 0)], false).unwrap();
    assert!(
        bx <= x - 4 && bw >= w + 8,
        "the outline is twice as wide across: {bx} {bw}"
    );
    assert!(outlined > plain);
    let (_, _, sw, sh, shadowed) = draw_i(&[look(0.0, 3.0, 0)], false).unwrap();
    assert!(sw >= w + 6 && sh >= h + 3 && shadowed > plain);
    let (_, _, _, _, bold) = draw_i(&[look(0.0, 0.0, 0)], true).unwrap();
    assert!(bold > plain);
}

#[test]
fn leaves_the_glyph_out_of_outline_and_shadow_under_a_clear_fill() {
    let clear = draw_i(&[look(0.0, 3.0, 255)], false);
    assert!(
        clear.is_none() || clear.unwrap().4 == 0,
        "no outline: nothing to draw"
    );
    let (.., ring) = draw_i(&[look(2.0, 0.0, 255)], false).unwrap();
    let (.., full) = draw_i(&[look(2.0, 0.0, 0)], false).unwrap();
    let (.., plain) = draw_i(&[look(0.0, 0.0, 0)], false).unwrap();
    // At the glyph's edge the fill is laid over a ring cut to match, which leaves the edge
    // pixels a little see-through (as in libass), so the parts don't add up exactly.
    let difference = (full as f64 - plain as f64 - ring as f64).abs() / full as f64;
    assert!(
        difference < 0.05,
        "the ring is the outline less the glyph: {difference}"
    );
}

#[test]
fn draws_nothing_outside_the_frame() {
    let fonts = Fonts::new(lato(), None);
    let block = Block {
        glyphs: vec![Placed {
            id: 40,
            choice: Choice {
                face: 0,
                embolden: false,
                slant: false,
            },
            look: 0,
            ppem: 60.0,
            x: 0.0,
            y: 0.0,
        }],
        width: 20.0,
        height: 72.0,
    };
    let looks = [look(2.0, 2.0, 0)];
    let canvas = Canvas {
        fonts: &fonts,
        looks: &looks,
        border_scale: (1.0, 1.0),
        frame: (200, 100),
        limits: &Limits::default(),
    };
    for origin in [
        (-500.0, 50.0),
        (50.0, 900.0),
        (f32::MAX, 0.0),
        (f32::NAN, 1.0),
    ] {
        assert!(
            draw(&block, origin, &canvas, &mut Scalers::default())
                .unwrap()
                .0
                .is_none()
        );
    }
}

#[test]
fn widens_by_an_ellipse() {
    let mut pb = PathBuilder::new();
    pb.move_to(0.0, 0.0);
    pb.line_to(10.0, 0.0);
    pb.line_to(10.0, 10.0);
    pb.line_to(0.0, 10.0);
    pb.close();
    let square = pb.finish().unwrap();
    let b = widen(&square, (4.0, 2.0), 0.0).unwrap().bounds();
    assert!((b.left() + 4.0).abs() < 0.1 && (b.right() - 14.0).abs() < 0.1);
    assert!((b.top() + 2.0).abs() < 0.1 && (b.bottom() - 12.0).abs() < 0.1);
    let b = widen(&square, (1.0, 1.0), 2.0).unwrap().bounds();
    assert!((b.left() + 2.0).abs() < 0.1 && (b.top() + 2.0).abs() < 0.1);
}

#[test]
fn clips_to_whole_pixels_in_the_frame() {
    let rect = |l, t, r, b| Rect::from_ltrb(l, t, r, b).unwrap();
    let clipped = clip(rect(-5.5, 2.2, 10.1, 300.0), (100, 50)).unwrap();
    assert_eq!(
        (clipped.x(), clipped.y(), clipped.width(), clipped.height()),
        (0, 2, 11, 48)
    );
    assert!(clip(rect(100.0, 0.0, 120.0, 10.0), (100, 50)).is_none());
}
