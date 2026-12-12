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

/// A folder of the test's own under the system's temporary folder, emptied first.
pub(crate) fn folder(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("pieria-ass-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// Fonts from `sources`, the built-in one last.
fn with(sources: FontSources) -> Fonts {
    Fonts::from_sources(FontSources {
        bundled: true,
        ..sources
    })
}

fn shared(files: Vec<Vec<u8>>) -> Vec<Arc<Vec<u8>>> {
    files.into_iter().map(Arc::new).collect()
}

#[test]
fn a_missing_family_falls_through_to_the_folders_then_the_built_in_font() {
    let dir = folder("family");
    std::fs::create_dir_all(dir.join("sub")).unwrap();
    std::fs::write(dir.join("sub/regular.ttf"), &lato()[0]).unwrap();
    let empty = folder("family-empty");
    let looks = [("Lato", 400, false), ("Nothing", 400, false)];
    let mut fonts = with(FontSources {
        folders: vec![empty.clone(), dir.clone()],
        ..FontSources::default()
    });
    fonts.prepare(&looks, "ab".chars().map(|c| (c, 0)));
    let lato = fonts.choose("Lato", 400, false).unwrap();
    assert_eq!(
        fonts.faces[lato.face].tier,
        Tier::System,
        "the folders' Lato"
    );
    let other = fonts.choose("Nothing", 400, false).unwrap();
    assert_eq!(fonts.faces[other.face].tier, Tier::Fallback);
    assert!(
        fonts.faces[other.face]
            .names
            .contains(&"noto sans".to_owned())
    );
    // With nothing in the folders, Lato is missing too.
    let mut without = with(FontSources {
        folders: vec![empty.clone()],
        ..FontSources::default()
    });
    without.prepare(&looks, "ab".chars().map(|c| (c, 0)));
    let lato = without.choose("Lato", 400, false).unwrap();
    assert_eq!(without.faces[lato.face].tier, Tier::Fallback);
    std::fs::remove_dir_all(&dir).unwrap();
    std::fs::remove_dir_all(&empty).unwrap();
}

#[test]
fn searches_attached_then_given_fonts_then_the_folders() {
    let [regular, italic] = <[Vec<u8>; 2]>::try_from(lato()).unwrap();
    let dir = folder("order");
    std::fs::write(dir.join("italic.ttf"), &italic).unwrap();
    let looks = [("Lato", 400, false)];
    let mut fonts = with(FontSources {
        attached: shared(vec![italic.clone()]),
        given: shared(vec![regular.clone()]),
        folders: vec![dir.clone()],
        ..FontSources::default()
    });
    fonts.prepare(&looks, "ab".chars().map(|c| (c, 0)));
    let chosen = fonts.choose("Lato", 400, false).unwrap();
    assert_eq!(
        fonts.faces[chosen.face].tier,
        Tier::Attached,
        "the attached italic, though the given regular is nearer"
    );
    assert_eq!(
        fonts.folders().unwrap().searched(),
        None,
        "nothing was missing, so the folders weren't read"
    );
    let mut given = with(FontSources {
        given: shared(vec![regular]),
        folders: vec![dir.clone()],
        ..FontSources::default()
    });
    given.prepare(&looks, "ab".chars().map(|c| (c, 0)));
    let chosen = given.choose("Lato", 400, true).unwrap();
    assert_eq!(given.faces[chosen.face].tier, Tier::Given);
    assert!(
        chosen.slant,
        "the given regular, slanted, before the folders' italic"
    );
    assert_eq!(given.folders().unwrap().searched(), None);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_character_the_chosen_face_lacks_comes_from_the_first_face_that_has_it() {
    // Lato 1.105 has no Cyrillic; Noto Sans, in the folder and built in, has.
    let dir = folder("character");
    std::fs::write(dir.join("noto.ttf"), NOTO_SANS).unwrap();
    let looks = [("Lato", 400, false)];
    let text = "aЖ\u{5D0}";
    let mut fonts = with(FontSources {
        attached: shared(vec![lato().remove(0)]),
        folders: vec![dir.clone()],
        ..FontSources::default()
    });
    fonts.prepare(&looks, text.chars().map(|c| (c, 0)));
    let lato = fonts.choose("Lato", 400, false).unwrap().face;
    assert!(fonts.has(lato, 'a') && !fonts.has(lato, 'Ж'));
    let found = fonts.fallback_for('Ж', lato).unwrap();
    assert_eq!(
        fonts.faces[found].tier,
        Tier::System,
        "before the built-in font"
    );
    assert!(fonts.has(found, 'Ж'));
    assert_eq!(
        fonts.fallback_for('\u{5D0}', lato),
        None,
        "no face has Hebrew"
    );
    let read = fonts.folders().unwrap().searched().unwrap();
    assert!(
        read > 0 && read < 1 << 20,
        "{read} bytes read to index one font"
    );
    let mut built_in = with(FontSources {
        attached: shared(vec![lato_regular()]),
        ..FontSources::default()
    });
    built_in.prepare(&looks, text.chars().map(|c| (c, 0)));
    let found = built_in.fallback_for('Ж', 0).unwrap();
    assert_eq!(built_in.faces[found].tier, Tier::Fallback);
    std::fs::remove_dir_all(&dir).unwrap();
}

fn lato_regular() -> Vec<u8> {
    lato().remove(0)
}

#[test]
fn the_built_in_font_covers_latin_greek_and_cyrillic() {
    let fonts = with(FontSources::default());
    assert_eq!(fonts.faces.len(), 1);
    for c in "Aaßéŋ€ΩλЖжё".chars() {
        assert!(fonts.has(0, c), "{c}");
    }
    let chosen = fonts.choose("Anything", 700, true).unwrap();
    assert_eq!(
        (chosen.face, chosen.embolden, chosen.slant),
        (0, true, true)
    );
}

#[test]
fn lists_the_systems_font_folders() {
    let folders = system_folders();
    if cfg!(target_os = "linux") {
        assert!(folders.starts_with(&["/usr/share/fonts".into(), "/usr/local/share/fonts".into()]));
    }
    if cfg!(target_os = "macos") {
        assert!(folders.starts_with(&["/System/Library/Fonts".into(), "/Library/Fonts".into()]));
    }
    assert!(folders.iter().all(|f| f.is_absolute()));
}
