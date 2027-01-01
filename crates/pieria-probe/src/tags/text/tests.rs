use super::*;

#[test]
fn text_is_utf_8_or_else_windows_1252() {
    assert_eq!(text("Café €\0rest".as_bytes()), "Café €");
    assert_eq!(text(b"\x93Caf\xE9\x94 \x80 \x81"), "“Café” € \u{81}");
    // One letter of Latin-1 at the end reads as the start of a UTF-8 character.
    assert_eq!(text(b"Caf\xE9"), "Café");
    assert_eq!(text(b""), "");
}

#[test]
fn a_character_a_fields_end_cuts_off_is_left_out() {
    let whole = "Ünïcödé 漢字".as_bytes();
    assert_eq!(text(&whole[..whole.len() - 1]), "Ünïcödé 漢");
}
