use super::*;
use crate::fonts::tests::lato;
use crate::tags::{self, Look};
use pieria_subs::styles::Style;

fn look() -> Look {
    tags::Look::of(&Style {
        font_name: "Lato".to_owned(),
        font_size: 24.0,
        ..Style::default()
    })
}

fn shaped(text: &str, looks: Vec<usize>, all: &[Look]) -> Shaped {
    let fonts = Fonts::new(lato(), None);
    let choices: Vec<_> = all
        .iter()
        .map(|l| fonts.choose(&l.font, l.weight, l.italic))
        .collect();
    let cx = Context {
        fonts: &fonts,
        looks: all,
        choices: &choices,
        scale: 1.0,
    };
    shape(text.to_owned(), looks, &cx)
}

/// The characters of `text` in the order its glyphs are drawn, left to right.
fn drawn(text: &str, looks: Vec<usize>, all: &[Look]) -> String {
    let shaped = shaped(text, looks, all);
    let levels: Vec<Level> = shaped.items.iter().map(|i| i.level).collect();
    visual_order(&levels)
        .into_iter()
        .flat_map(|n| shaped.items[n].glyphs.iter().map(|g| g.cluster))
        .map(|c| text[c..].chars().next().unwrap())
        .filter(|c| !matches!(c, '\u{202A}'..='\u{202E}'))
        .collect()
}

#[test]
fn orders_runs_by_the_bidirectional_algorithm() {
    let one = [look()];
    let text = "Left \u{202E}right to left\u{202C} left";
    assert_eq!(
        drawn(text, vec![0; text.len()], &one),
        "Left tfel ot thgir left"
    );
    // Across a change of look, the override still reverses the whole run (libass was seen to
    // reverse each look's part on its own).
    let yellow = Look {
        colours: [0xFFFF, 0, 0, 0],
        ..look()
    };
    let text = "\u{202E}Reversed in yellow\u{202C}";
    let split = text.find(" in").unwrap();
    let looks = (0..text.len()).map(|i| usize::from(i >= split)).collect();
    assert_eq!(drawn(text, looks, &[look(), yellow]), "wolley ni desreveR");
    // Brackets pair, digits and words keep their own order inside the embedding (UAX 9's
    // rules W7 and N0), and brackets at odd levels are drawn mirrored by the shaper.
    let text = "\u{202B}(one) 23 [four]\u{202C}";
    assert_eq!(drawn(text, vec![0; text.len()], &one), "23 [four] )one(");
}

#[test]
fn reverses_stretches_from_the_highest_level_down() {
    let levels = |l: &[u8]| {
        l.iter()
            .map(|&n| Level::new(n).unwrap())
            .collect::<Vec<_>>()
    };
    assert_eq!(visual_order(&levels(&[0, 0, 0])), [0, 1, 2]);
    assert_eq!(visual_order(&levels(&[1, 1, 1])), [2, 1, 0]);
    assert_eq!(visual_order(&levels(&[0, 1, 2, 1, 0])), [0, 3, 2, 1, 4]);
    assert_eq!(visual_order(&levels(&[1, 2, 2, 1])), [3, 1, 2, 0]);
    assert!(visual_order(&[]).is_empty());
}

#[test]
fn shapes_without_kerning() {
    let one = [look()];
    let pair = shaped("To", vec![0; 2], &one);
    let alone: f32 = ["T", "o"]
        .iter()
        .map(|c| shaped(c, vec![0], &one).advances.iter().sum::<f32>())
        .sum();
    assert_eq!(pair.advances.iter().sum::<f32>(), alone);
    // 24-pixel Lato: 20 pixels per em, as the size is the line's height (2400 of 2000 units).
    assert_eq!(pair.items[0].ppem, 20.0);
}

#[test]
fn draws_missing_characters_with_the_fallback() {
    let [regular, italic] = <[Vec<u8>; 2]>::try_from(lato()).unwrap();
    let fonts = Fonts::new(vec![italic], Some(regular));
    let other = Look {
        font: "Other".to_owned(),
        ..look()
    };
    let all = [look(), other];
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
    let text = "ab";
    let shaped = shape(text.to_owned(), vec![0, 1], &cx);
    let faces: Vec<usize> = shaped
        .items
        .iter()
        .map(|i| i.choice.unwrap().face)
        .collect();
    assert_eq!(faces, [0, 1]);
}

#[test]
fn moves_on_after_italic_text_only_left_to_right() {
    // Lato Italic's f reaches past its advance, so upright text after it moves on; within a
    // right-to-left run that would open a gap inside the italic word instead.
    let mut italic = look();
    italic.italic = true;
    let all = [look(), italic];
    let advances = |text: &str| -> Vec<f32> {
        let looks = text
            .char_indices()
            .flat_map(|(i, c)| {
                let look = usize::from(i < text.len() - 1);
                std::iter::repeat_n(look, c.len_utf8())
            })
            .collect();
        let shaped = shaped(text, looks, &all);
        let mut glyphs: Vec<&Glyph> = shaped.items.iter().flat_map(|i| &i.glyphs).collect();
        glyphs.sort_by_key(|g| g.cluster);
        glyphs.iter().map(|g| g.advance).collect()
    };
    let ltr = advances("ffH");
    assert!(ltr[1] > ltr[0], "the last italic f is widened: {ltr:?}");
    // U+202E starts a right-to-left override; its own glyph comes first.
    let rtl = advances("\u{202E}ffH");
    assert_eq!(
        rtl[1], rtl[2],
        "both italic f's keep their advance: {rtl:?}"
    );
}
