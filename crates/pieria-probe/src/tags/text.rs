//! Texts in formats that name no character set: RIFF's, AIFF's and ID3v1's.

/// The text `bytes` hold up to the first zero byte: UTF-8 where they are, a last character cut
/// off by a field's end left out, else Windows-1252, which Windows' taggers write and which
/// gives Latin-1's letters too.
pub(super) fn text(bytes: &[u8]) -> String {
    let bytes = bytes.split(|&b| b == 0).next().unwrap_or_default();
    match std::str::from_utf8(bytes) {
        Ok(text) => text.to_owned(),
        Err(e) => {
            // Cut off in a character: UTF-8 if it had others, and not one Latin-1 letter.
            let whole = bytes.get(..e.valid_up_to()).unwrap_or_default();
            match std::str::from_utf8(whole) {
                Ok(text) if e.error_len().is_none() && !text.is_ascii() => text.to_owned(),
                _ => bytes.iter().map(|&b| windows_1252(b)).collect(),
            }
        }
    }
}

/// The character Windows-1252 gives byte `b`: Latin-1's, but for 0x80 to 0x9F. The five it
/// leaves undefined stay the control characters Latin-1 has there.
fn windows_1252(b: u8) -> char {
    const HIGH: [char; 32] = [
        '€', '\u{81}', '‚', 'ƒ', '„', '…', '†', '‡', 'ˆ', '‰', 'Š', '‹', 'Œ', '\u{8D}', 'Ž',
        '\u{8F}', '\u{90}', '‘', '’', '“', '”', '•', '–', '—', '˜', '™', 'š', '›', 'œ', '\u{9D}',
        'ž', 'Ÿ',
    ];
    b.checked_sub(0x80)
        .and_then(|i| HIGH.get(usize::from(i)))
        .copied()
        .unwrap_or(char::from(b))
}

#[cfg(test)]
mod tests;
