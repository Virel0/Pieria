use super::*;

/// Bytes before a tag of these fields, each filled up with zeros.
fn file(title: &[u8], comment: &[u8], genre: u8) -> Vec<u8> {
    let mut out = b"the sound".to_vec();
    let mut tag = [0u8; LENGTH];
    tag[..3].copy_from_slice(b"TAG");
    tag[3..3 + title.len()].copy_from_slice(title);
    tag[33..39].copy_from_slice(b"Artist");
    tag[93..97].copy_from_slice(b"1999");
    tag[97..97 + comment.len()].copy_from_slice(comment);
    tag[127] = genre;
    out.extend(tag);
    out
}

fn read(file: &[u8]) -> Vec<(String, String)> {
    tags(file).unwrap()
}

fn pairs(expected: &[(&str, &str)]) -> Vec<(String, String)> {
    expected
        .iter()
        .map(|&(name, value)| (name.to_owned(), value.to_owned()))
        .collect()
}

#[test]
fn reads_the_fields_that_say_something() {
    let expected = pairs(&[
        ("title", " Caf\u{e9}"),
        ("artist", "Artist"),
        ("date", "1999"),
        ("comment", "Said"),
        ("genre", "Psybient"),
    ]);
    assert_eq!(read(&file(b" Caf\xE9  ", b"Said\0\0junk", 191)), expected);
}

#[test]
fn the_comments_last_byte_is_a_track_after_a_zero() {
    let mut comment = [b'c'; 30];
    let told = |comment: &[u8]| read(&file(b"", comment, 255));
    let base = [("artist", "Artist"), ("date", "1999")];
    // Thirty characters of comment, and no such genre.
    let all = "c".repeat(30);
    assert_eq!(
        told(&comment),
        pairs(&[base[0], base[1], ("comment", &all)])
    );
    comment[28] = 0;
    comment[29] = 7;
    let expected = pairs(&[base[0], base[1], ("comment", &all[..28]), ("track", "7")]);
    assert_eq!(told(&comment), expected);
}

#[test]
fn files_without_one_have_none() {
    let mut other = file(b"T", b"", 0);
    let at = other.len() - LENGTH;
    other[at] = b'X';
    assert!(read(&other).is_empty());
    assert!(read(b"TAG").is_empty());
}
