use super::*;
use crate::fonts::Fonts;
use crate::fonts::tests::lato;
use crate::tags::Look;
use pieria_subs::styles::Style;

fn block(text: &str, sizes: &[f64], looks: Vec<usize>, settings: &Settings) -> Block {
    let fonts = Fonts::new(lato(), None);
    let all: Vec<Look> = sizes
        .iter()
        .map(|&s| {
            Look::of(&Style {
                font_name: "Lato".to_owned(),
                font_size: s,
                ..Style::default()
            })
        })
        .collect();
    let choices: Vec<_> = all
        .iter()
        .map(|l| fonts.choose(&l.font, l.weight, l.italic))
        .collect();
    let cx = Context {
        fonts: &fonts,
        looks: &all,
        choices: &choices,
        scale: 1.0,
    };
    lay_out(text, &looks, &cx, settings)
}

fn settings(across: u8) -> Settings {
    Settings {
        wrap_width: 1000.0,
        wrap_style: 0,
        across,
    }
}

#[test]
fn stacks_lines_by_their_largest_text() {
    // Lato's line is 1974 units up and 426 down of 2400, so a 24-pixel line has its baseline
    // 19.74 pixels down.
    let one = block("I", &[24.0], vec![0], &settings(0));
    assert_eq!(one.height, 24.0);
    assert!((one.glyphs[0].y - 19.74).abs() < 1e-4);
    let text = "I\nII";
    let two = block(text, &[24.0, 48.0], vec![0, 0, 1, 1], &settings(0));
    assert_eq!(two.height, 72.0);
    assert!((two.glyphs[1].y - (24.0 + 39.48)).abs() < 1e-3);
    let empty = block("I\n\nI", &[24.0], vec![0; 4], &settings(0));
    assert_eq!(
        empty.height, 72.0,
        "an empty line is as high as its text would be"
    );
}

#[test]
fn aligns_lines_within_the_block() {
    let text = "IIII\nI";
    let looks = vec![0; text.len()];
    let left = block(text, &[24.0], looks.clone(), &settings(0));
    let centre = block(text, &[24.0], looks.clone(), &settings(1));
    let right = block(text, &[24.0], looks, &settings(2));
    let last = |b: &Block| b.glyphs.last().unwrap().x;
    let advance = left.width / 4.0;
    assert!((left.width - centre.width).abs() < 1e-4);
    assert_eq!(last(&left), left.glyphs[0].x);
    assert!((last(&centre) - (last(&left) + 1.5 * advance)).abs() < 1e-3);
    assert!((last(&right) - (last(&left) + 3.0 * advance)).abs() < 1e-3);
}

#[test]
fn wraps_long_lines() {
    let text = "II II II";
    let narrow = Settings {
        wrap_width: 10.0,
        wrap_style: 1,
        across: 0,
    };
    let wrapped = block(text, &[24.0], vec![0; text.len()], &narrow);
    assert_eq!(wrapped.height, 72.0);
    assert_eq!(
        wrapped.glyphs.len(),
        6,
        "the spaces lines break at aren't drawn"
    );
}
