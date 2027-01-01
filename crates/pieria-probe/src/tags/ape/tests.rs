use super::*;

/// An item, its value a text, data (`flags` 2) or a link (4).
fn item(name: &str, flags: u32, value: &[u8]) -> Vec<u8> {
    let len = value.len() as u32;
    [
        &len.to_le_bytes(),
        &flags.to_le_bytes(),
        name.as_bytes(),
        b"\0",
        value,
    ]
    .concat()
}

/// A file's sound, then a tag of `items` whose footer counts `count`.
fn file(items: &[Vec<u8>], count: u32) -> Vec<u8> {
    let items = items.concat();
    let mut out = b"MAC \x96\x0F and the frames".to_vec();
    out.extend(&items);
    out.extend(b"APETAGEX");
    for number in [2000, items.len() as u32 + 32, count, 0, 0, 0] {
        out.extend(number.to_le_bytes());
    }
    out
}

fn read(file: &[u8]) -> Option<Tag> {
    Tag::read(file, &Limits::default()).unwrap()
}

fn texts(file: &[u8]) -> Vec<(String, String)> {
    read(file).map_or_else(Vec::new, |tag| tag.texts())
}

fn pairs(expected: &[(&str, &str)]) -> Vec<(String, String)> {
    expected
        .iter()
        .map(|&(name, value)| (name.to_owned(), value.to_owned()))
        .collect()
}

#[test]
fn texts_and_links_are_tags_named_as_the_file_names_them() {
    let items = [
        item("Album Artist", 0, b"AA"),
        item("title", 0, b" spaced "),
        item("Year", 1, b"2003-05"),
        item("Empty", 0, b""),
        item("Lyrics", 0, "é漢\nline".as_bytes()),
        item("Link", 4, b"http://x"),
        item("Encoder", 0, b"left out"),
        item("Data", 2, b"left out"),
        item("ARTIST", 0, b"One\0Two"),
    ];
    let expected = pairs(&[
        ("Album Artist", "AA"),
        ("title", " spaced "),
        ("Year", "2003-05"),
        ("Empty", ""),
        ("Lyrics", "é漢\nline"),
        ("Link", "http://x"),
        ("ARTIST", "One;Two"),
    ]);
    assert_eq!(texts(&file(&items, 9)), expected);
    // Before an ID3v1 tag too.
    let old = [&b"TAG"[..], &[0; 125]].concat();
    assert_eq!(texts(&[file(&items, 9), old].concat()), expected);
}

#[test]
fn a_name_given_again_replaces_the_first() {
    let items = [item("Artist", 0, b"One"), item("ARTIST", 0, b"Two")];
    assert_eq!(texts(&file(&items, 2)), pairs(&[("ARTIST", "Two")]));
}

#[test]
fn an_item_without_a_name_is_left_out() {
    let items = [item("", 0, b"One"), item("Artist", 0, b"Two")];
    assert_eq!(texts(&file(&items, 2)), pairs(&[("Artist", "Two")]));
}

#[test]
fn the_footer_says_how_many_items_there_are() {
    let items = [item("A1", 0, b"1"), item("A2", 0, b"2")];
    assert_eq!(texts(&file(&items, 1)), pairs(&[("A1", "1")]));
    assert_eq!(texts(&file(&items, 900)).len(), 2);
}

#[test]
fn covers_are_pictures() {
    let png = b"\x89PNG\r\n\x1A\n and the rest";
    let named = [b"front.png\0", &png[..]].concat();
    let items = [
        item("Cover Art (Front)", 2, &named),
        item("Cover Art (Back)", 2, b"back.xyz\0what is this"),
        item("Cuesheet", 0, b"text"),
    ];
    let pictures = read(&file(&items, 3)).unwrap().pictures();
    assert_eq!(
        pictures,
        [Picture {
            media_type: "image/png".to_owned(),
            description: "front.png".to_owned(),
            size: png.len() as u64,
            head: png.to_vec(),
        }]
    );
}

#[test]
fn damage_ends_the_items() {
    let good = item("Good", 0, b"1");
    let mut long = item("Long", 0, b"2");
    long[..4].copy_from_slice(&u32::MAX.to_le_bytes());
    let whole = file(&[good, long, item("After", 0, b"3")], 3);
    assert_eq!(texts(&whole), pairs(&[("Good", "1")]));
    // A size larger than the file, and files too short for a footer.
    let mut huge = whole.clone();
    let at = huge.len() - 20;
    huge[at..at + 4].copy_from_slice(&u32::MAX.to_le_bytes());
    assert!(read(&huge).is_none());
    assert!(read(b"MAC ").is_none());
    assert!(read(&whole[..whole.len() - 1]).is_none());
}

#[test]
fn a_wavpack_files_id3v1_tag_gives_what_its_ape_tag_leaves_out() {
    let mut old = [0u8; 128];
    old[..9].copy_from_slice(b"TAGCut of");
    old[33..39].copy_from_slice(b"Artist");
    old[127] = 255;
    let items = [item("Title", 0, b"Cut off no more"), item("ARTIST", 0, b"")];
    let wavpack = |tags: &[&[u8]]| {
        let file = [b"wvpk and the blocks", &tags.concat()[..]].concat();
        crate::tags::read(file.as_slice(), &Limits::default()).unwrap()
    };
    let tag = &file(&items, 2)[21..];
    let expected = pairs(&[("artist", "Artist"), ("Title", "Cut off no more")]);
    assert_eq!(wavpack(&[tag, &old]), expected);
    let expected = pairs(&[("Title", "Cut off no more"), ("ARTIST", "")]);
    assert_eq!(wavpack(&[tag]), expected);
    let expected = pairs(&[("title", "Cut of"), ("artist", "Artist")]);
    assert_eq!(wavpack(&[&old]), expected);
    assert!(wavpack(&[]).is_empty());
}
