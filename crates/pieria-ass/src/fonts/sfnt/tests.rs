use std::io::Cursor;
use std::sync::Arc;

use super::*;
use crate::fonts::tests::lato;
use crate::fonts::{Data, names};

/// Writes `value` big-endian at `at`.
fn put(bytes: &mut [u8], at: usize, value: &[u8]) {
    bytes[at..at + value.len()].copy_from_slice(value);
}

#[test]
fn reads_only_the_tables_asked_for() {
    let font = lato().remove(0);
    let mut file = Cursor::new(&font);
    assert_eq!(faces(&mut file).unwrap(), [0]);
    let directory = directory(&mut file, 0).unwrap();
    assert!(directory.records.len() > 10);
    let wanted = |tag: [u8; 4]| {
        [*b"name", *b"cmap", *b"maxp"]
            .contains(&tag)
            .then_some(1 << 20)
    };
    let mut budget = 1 << 20;
    let tables = subset(&mut file, &directory, wanted, &mut budget).unwrap();
    assert!(tables.len() < font.len() / 4, "{} bytes", tables.len());
    let taken = (1 << 20) - budget;
    assert!(
        taken >= tables.len() as u64 - 12 - 16 * 3,
        "the tables' bytes come off the budget"
    );
    let data: Data = Arc::new(tables);
    let read = skrifa::font::Font::new(data, 0).unwrap();
    assert!(names(&read).contains(&"lato".to_owned()));
    assert!(read.charmap().map_unicode('a').is_some());
}

#[test]
fn reads_a_whole_face_as_a_font_of_its_own() {
    let font = lato().remove(0);
    let mut file = Cursor::new(&font);
    let directory = directory(&mut file, 0).unwrap();
    let mut budget = font.len() as u64 * 2;
    let copy = subset(&mut file, &directory, |_| Some(u32::MAX), &mut budget).unwrap();
    let (a, b): (Data, Data) = (Arc::new(font.clone()), Arc::new(copy));
    let (a, b) = (
        skrifa::font::Font::new(a, 0).unwrap(),
        skrifa::font::Font::new(b, 0).unwrap(),
    );
    assert_eq!(a.num_glyphs(), b.num_glyphs());
    assert_eq!(a.units_per_em(), b.units_per_em());
    let id = a.charmap().map_unicode('g').unwrap();
    assert_eq!(b.charmap().map_unicode('g'), Some(id));
    // Too little budget: nothing is read, and the budget is left as it was.
    let mut little = 1000;
    assert!(subset(&mut file, &directory, |_| Some(u32::MAX), &mut little).is_err());
    assert_eq!(little, 1000);
    // A table longer than allowed is left out.
    let mut budget = 1 << 20;
    let small = subset(&mut file, &directory, |_| Some(64), &mut budget).unwrap();
    assert!(small.len() < 1024);
}

#[test]
fn bounds_what_a_header_asks_for() {
    // A collection claiming four billion faces: only the first 256 offsets are read.
    let mut collection = b"ttcf\x00\x01\x00\x00\xFF\xFF\xFF\xFF".to_vec();
    collection.extend([0u8; 4 * 300]);
    let offsets = faces(&mut Cursor::new(&collection)).unwrap();
    assert_eq!(offsets.len(), MAX_FACES_PER_FILE as usize);
    // Each points at the collection's own header, which isn't a face.
    assert!(directory(&mut Cursor::new(&collection), 0).is_err());
    // A face claiming 65,535 tables: at most 256 records are read.
    let mut face = vec![0u8; 12 + 16 * 300];
    put(&mut face, 0, &[0, 1, 0, 0]);
    put(&mut face, 4, &u16::MAX.to_be_bytes());
    for n in 0..300u32 {
        put(&mut face, 12 + 16 * n as usize, &n.to_be_bytes());
    }
    let read = directory(&mut Cursor::new(&face), 0).unwrap();
    assert_eq!(read.records.len(), usize::from(MAX_TABLES));
    // A collection cut short, and bytes that aren't a font.
    assert!(faces(&mut Cursor::new(&collection[..20])).is_err());
    assert!(faces(&mut Cursor::new(b"not a font file")).is_err());
    assert!(faces(&mut Cursor::new(b"OTTO")).is_err());
}

#[test]
fn leaves_out_tables_past_the_end_of_the_file_uncharged() {
    let font = lato().remove(0);
    let mut cut = font.clone();
    cut.truncate(font.len() / 2);
    let mut file = Cursor::new(&cut);
    let directory = directory(&mut file, 0).unwrap();
    let within = directory
        .records
        .iter()
        .filter(|r| u64::from(r.offset) + u64::from(r.length) <= cut.len() as u64)
        .count();
    assert!(within < directory.records.len());
    let mut budget = 1 << 30;
    let tables = subset(&mut file, &directory, |_| Some(u32::MAX), &mut budget).unwrap();
    assert_eq!(u16::from_be_bytes([tables[4], tables[5]]) as usize, within);
    assert!((1 << 30) - budget <= cut.len() as u64 + 3 * within as u64);
}
