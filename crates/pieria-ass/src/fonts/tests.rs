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

/// A collection of `count` faces, every one Lato Regular: one copy of its tables, each face's
/// directory moved after the collection's header.
fn collection(count: u32) -> Vec<u8> {
    let font = lato().remove(0);
    let tables = u16::from_be_bytes([font[4], font[5]]) as usize;
    let directory = 12 + 16 * tables;
    let header = 12 + 4 * count as usize;
    let mut out = b"ttcf\x00\x01\x00\x00".to_vec();
    out.extend(count.to_be_bytes());
    for _ in 0..count {
        out.extend((header as u32).to_be_bytes());
    }
    let mut moved = font.clone();
    for t in 0..tables {
        let at = 12 + 16 * t + 8;
        let offset = u32::from_be_bytes(moved[at..at + 4].try_into().unwrap());
        moved[at..at + 4].copy_from_slice(&(offset + header as u32).to_be_bytes());
    }
    out.extend(&moved[..directory]);
    out.extend(&font[directory..]);
    out
}

#[test]
fn always_loads_the_fallback() {
    let attached = collection(1200);
    let italic = lato().remove(1);
    let fonts = Fonts::new(vec![attached], Some(italic));
    assert_eq!(fonts.faces.len(), MAX_FACES + 1);
    let other = fonts.choose("Arial", 400, false).unwrap();
    assert_eq!(
        other.face, MAX_FACES,
        "the fallback, after the attached faces"
    );
}

#[test]
fn guards_sizes_against_a_line_of_no_height() {
    let mut face = Fonts::new(lato(), None).faces.remove(0);
    assert_eq!(face.ppem(24.0), 20.0);
    face.ascent = 0.0;
    face.descent = 0.0;
    assert_eq!(face.ppem(24.0), 24.0);
    face.units_per_em = 0.0;
    face.ascent = 1.0;
    assert!(face.ppem(24.0).is_finite());
}
