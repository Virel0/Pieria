//! The tags a host gives, as ffmpeg's Ogg muxer writes the metadata of the same names into an
//! Opus stream's comments (`docs/observations/opus-in-ogg-writing.md`): `encoder` first, then
//! each name once, at its first place with its last value, as it was given, but for the four
//! ffmpeg renames. A name a comment can't hold (outside ASCII from space to `}`, or with `=`) is
//! left out.

/// The names ffmpeg's Ogg muxer writes as others.
const RENAMED: [(&str, &str); 4] = [
    ("album_artist", "ALBUMARTIST"),
    ("track", "TRACKNUMBER"),
    ("disc", "DISCNUMBER"),
    ("comment", "DESCRIPTION"),
];

/// The comments, each `NAME=value`, for `given` names and values.
pub(super) fn comments(given: &[(String, String)]) -> Vec<String> {
    let mut out: Vec<(String, String)> = vec![("encoder".to_owned(), "Pieria".to_owned())];
    for (name, value) in given {
        let valid = !name.is_empty()
            && name
                .bytes()
                .all(|b| (0x20..=0x7D).contains(&b) && b != b'=');
        if !valid || name.eq_ignore_ascii_case("encoder") {
            continue;
        }
        let name = RENAMED
            .iter()
            .find(|(from, _)| from.eq_ignore_ascii_case(name))
            .map_or_else(|| name.clone(), |(_, to)| (*to).to_owned());
        match out.iter_mut().find(|(n, _)| n.eq_ignore_ascii_case(&name)) {
            Some((_, v)) => v.clone_from(value),
            None => out.push((name, value.clone())),
        }
    }
    out.into_iter().map(|(n, v)| format!("{n}={v}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn given(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
        pairs
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect()
    }

    #[test]
    fn comments_come_as_ffmpegs_ogg_muxer_writes_them() {
        let got = comments(&given(&[
            ("title", "Tone"),
            ("album_artist", "AA"),
            ("track", "3/12"),
            ("encoder", "something"),
            ("Comment", "C"),
            ("disc", "1/2"),
            ("title", "Tone 2"),
            ("bad=name", "x"),
            ("replaygain_track_gain", "-3 dB"),
        ]));
        assert_eq!(
            got,
            [
                "encoder=Pieria",
                "title=Tone 2",
                "ALBUMARTIST=AA",
                "TRACKNUMBER=3/12",
                "DESCRIPTION=C",
                "DISCNUMBER=1/2",
                "replaygain_track_gain=-3 dB",
            ]
        );
    }
}
