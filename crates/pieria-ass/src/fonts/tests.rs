use super::*;

pub(crate) fn lato() -> Vec<Vec<u8>> {
    ["Lato-Regular.ttf", "Lato-RegularItalic.ttf"]
        .map(|f| {
            std::fs::read(format!(
                "{}/tests/files/fonts/{f}",
                env!("CARGO_MANIFEST_DIR")
            ))
            .unwrap()
        })
        .to_vec()
}

#[test]
fn matches_attached_fonts_by_family() {
    let fonts = Fonts::new(lato(), None);
    assert_eq!(fonts.faces.len(), 2);
    let regular = fonts.choose("lato", 400, false).unwrap();
    assert_eq!(
        (regular.face, regular.embolden, regular.slant),
        (0, false, false)
    );
    let italic = fonts.choose(" LATO ", 400, true).unwrap();
    assert_eq!((italic.face, italic.slant), (1, false));
    let bold = fonts.choose("Lato", 700, false).unwrap();
    assert_eq!(
        (bold.face, bold.embolden),
        (0, true),
        "no bold face: made bolder"
    );
    assert_eq!(
        fonts.choose("Lato Italic", 400, false).unwrap().face,
        1,
        "by full name"
    );
    assert_eq!(
        fonts.choose("@Lato", 400, false).unwrap().face,
        0,
        "vertical-text marker"
    );
    assert!(fonts.choose("Other", 400, false).is_none(), "no fallback");
}

#[test]
fn falls_back_to_the_fallback_font() {
    let [regular, italic] = <[Vec<u8>; 2]>::try_from(lato()).unwrap();
    let fonts = Fonts::new(vec![italic], Some(regular));
    let other = fonts.choose("Other", 400, false).unwrap();
    assert_eq!((other.face, other.embolden, other.slant), (1, false, false));
    let slanted = fonts.choose("Other", 400, true).unwrap();
    assert_eq!((slanted.face, slanted.slant), (1, true));
    assert_eq!(
        fonts.choose("Lato", 400, false).unwrap().face,
        0,
        "attached first"
    );
    assert!(fonts.has(0, 'a') && !fonts.has(0, '\u{5D0}'));
    assert_eq!(fonts.fallback_for('a', 0), Some(1));
    assert_eq!(fonts.fallback_for('\u{5D0}', 0), None);
}

#[test]
fn leaves_out_what_is_not_a_font() {
    let regular = lato().remove(0);
    let mut broken = regular.clone();
    broken.truncate(2000);
    let mut flipped = regular.clone();
    for byte in flipped.iter_mut().skip(300).step_by(7) {
        *byte ^= 0x5A;
    }
    // A collection header claiming four billion fonts, each at a bad offset.
    let mut collection = b"ttcf\x00\x01\x00\x00\xFF\xFF\xFF\xFF".to_vec();
    collection.extend([0xFF; 64]);
    let fonts = Fonts::new(
        vec![
            b"not a font".to_vec(),
            broken,
            flipped,
            collection,
            Vec::new(),
        ],
        None,
    );
    assert!(fonts.faces.len() <= 2);
    for face in 0..fonts.faces.len() {
        let _ = fonts.has(face, 'a');
    }
    let _ = fonts.choose("Lato", 400, false);
}
