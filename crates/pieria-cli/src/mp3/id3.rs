//! The ID3v2.4 tag an MP3 file starts with (id3.org's ID3v2.4.0 structure and frames), written
//! as ffmpeg's `mp3` muxer writes the metadata it is given (`docs/observations/mp3-writing.md`):
//! each name in the order given, as its text frame where ffmpeg has one and as a `TXXX` frame
//! named for it otherwise, UTF-8 and ended with a zero byte; `TSSE` always `Pieria`; then 10
//! bytes of padding. Before the padding comes the gapless comment Apple's decoders read, a
//! `COMM` frame named `iTunSMPB`, which ffmpeg doesn't write.

/// Names ffmpeg writes as their own frames, and those it writes as `TXXX` frames named for an
/// ID3 frame.
const FRAMES: [(&str, &[u8; 4]); 18] = [
    ("title", b"TIT2"),
    ("artist", b"TPE1"),
    ("album", b"TALB"),
    ("album_artist", b"TPE2"),
    ("composer", b"TCOM"),
    ("date", b"TDRC"),
    ("track", b"TRCK"),
    ("disc", b"TPOS"),
    ("genre", b"TCON"),
    ("copyright", b"TCOP"),
    ("grouping", b"TIT1"),
    ("language", b"TLAN"),
    ("publisher", b"TPUB"),
    ("performer", b"TPE3"),
    ("encoded_by", b"TENC"),
    ("title-sort", b"TSOT"),
    ("artist-sort", b"TSOP"),
    ("album-sort", b"TSOA"),
];
const RENAMED: [(&str, &str); 2] = [("lyrics", "USLT"), ("compilation", "TCMP")];

/// The tag's bytes, and where in them the gapless comment's text is.
pub(super) struct Tag {
    pub(super) bytes: Vec<u8>,
    pub(super) gapless_at: usize,
}

/// A frame: its id, its size as four seven-bit bytes, no flags, and `body`.
fn frame(id: &[u8; 4], body: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(10 + body.len());
    out.extend_from_slice(id);
    out.extend_from_slice(&syncsafe(body.len()));
    out.extend_from_slice(&[0, 0]);
    out.extend_from_slice(body);
    out
}

/// A size in four bytes of seven bits each, most significant first.
fn syncsafe(n: usize) -> [u8; 4] {
    let n = n.min(0x0FFF_FFFF) as u32;
    [
        (n >> 21) as u8 & 0x7F,
        (n >> 14) as u8 & 0x7F,
        (n >> 7) as u8 & 0x7F,
        n as u8 & 0x7F,
    ]
}

/// UTF-8 text (encoding 3), ended with a zero byte.
fn text(parts: &[&str]) -> Vec<u8> {
    let mut out = vec![3];
    for part in parts {
        out.extend_from_slice(part.as_bytes());
        out.push(0);
    }
    out
}

/// The gapless comment's text: the encoder's delay, the padding and the samples, in hex, among
/// zeros, as iTunes writes it.
pub(super) fn gapless(delay: u64, padding: u64, samples: u64) -> Vec<u8> {
    let mut out = format!(
        " 00000000 {:08X} {:08X} {:016X}",
        delay.min(u64::from(u32::MAX)),
        padding.min(u64::from(u32::MAX)),
        samples
    );
    for _ in 0..8 {
        out.push_str(" 00000000");
    }
    out.into_bytes()
}

/// The tag for `given` names and values: the names in the order first given, the last value
/// given for each.
pub(super) fn tag(given: &[(String, String)]) -> Tag {
    let mut names: Vec<(&str, &str)> = Vec::new();
    // Each name's place in `names`, by its lower case: a tag of many names stays quick.
    let mut at: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    for (name, value) in given {
        if name.eq_ignore_ascii_case("encoder") {
            continue;
        }
        match at.get(&name.to_lowercase()).and_then(|&i| names.get_mut(i)) {
            Some(slot) => slot.1 = value,
            None => {
                at.insert(name.to_lowercase(), names.len());
                names.push((name, value));
            }
        }
    }
    let mut frames = Vec::new();
    for (name, value) in names {
        let own = FRAMES.iter().find(|(n, _)| n.eq_ignore_ascii_case(name));
        let renamed = RENAMED.iter().find(|(n, _)| n.eq_ignore_ascii_case(name));
        frames.extend(match (own, renamed) {
            (Some((_, id)), _) => frame(id, &text(&[value])),
            (None, Some((_, id))) => frame(b"TXXX", &text(&[id, value])),
            (None, None) => frame(b"TXXX", &text(&[name, value])),
        });
    }
    frames.extend(frame(b"TSSE", &text(&["Pieria"])));
    // The comment: ISO-8859-1 (encoding 0), language, name, text.
    let mut body = vec![0];
    body.extend_from_slice(b"eng");
    body.extend_from_slice(b"iTunSMPB\0");
    let text_at = frames.len() + 10 + body.len();
    body.extend(gapless(0, 0, 0));
    frames.extend(frame(b"COMM", &body));
    frames.extend_from_slice(&[0; 10]);
    let mut bytes = Vec::with_capacity(10 + frames.len());
    bytes.extend_from_slice(b"ID3\x04\x00\x00");
    bytes.extend_from_slice(&syncsafe(frames.len()));
    bytes.extend(frames);
    Tag {
        bytes,
        gapless_at: 10 + text_at,
    }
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
    fn writes_ffmpegs_frames_in_the_order_given() {
        let tag = tag(&given(&[
            ("TITLE", "Tone"),
            ("custom", "x"),
            ("encoder", "something"),
            ("lyrics", "La"),
            ("title", "Tune"),
        ]));
        let b = &tag.bytes;
        assert_eq!(&b[..6], b"ID3\x04\x00\x00");
        let mut frames = Vec::new();
        let mut at = 10;
        while at < b.len() && b[at] != 0 {
            let size = b[at + 4..at + 8]
                .iter()
                .fold(0usize, |a, &v| a << 7 | usize::from(v));
            frames.push((b[at..at + 4].to_vec(), b[at + 10..at + 10 + size].to_vec()));
            at += 10 + size;
        }
        assert_eq!(b.len() - at, 10);
        let expect: Vec<(&[u8], &[u8])> = vec![
            (b"TIT2", b"\x03Tune\0"),
            (b"TXXX", b"\x03custom\0x\0"),
            (b"TXXX", b"\x03USLT\0La\0"),
            (b"TSSE", b"\x03Pieria\0"),
        ];
        for ((id, body), (want_id, want_body)) in frames.iter().zip(&expect) {
            assert_eq!((id.as_slice(), body.as_slice()), (*want_id, *want_body));
        }
        assert_eq!(frames[4].0, b"COMM");
        let text = gapless(527, 1000, 44_100);
        assert_eq!(text.len(), gapless(0, 0, 0).len());
        assert_eq!(
            &b[tag.gapless_at..tag.gapless_at + text.len()],
            &gapless(0, 0, 0)[..]
        );
        assert!(
            String::from_utf8(text)
                .unwrap()
                .starts_with(" 00000000 0000020F 000003E8 000000000000AC44")
        );
    }

    #[test]
    fn many_names_take_time_in_proportion() {
        // Eight times the names take about eight times as long, where searching the list would
        // take 64 times. The bound sits between, so a busy machine slowing one side still can't
        // pass a search.
        let twice = |n: usize| -> Vec<(String, String)> {
            (0..2 * n)
                .map(|i| (format!("name{}", i % n), i.to_string()))
                .collect()
        };
        let (small, large) = (twice(10_000), twice(80_000));
        let ratio = shortest(|| drop(tag(&large))).as_secs_f64()
            / shortest(|| drop(tag(&small))).as_secs_f64();
        assert!(ratio < 32.0, "{ratio}");
    }
    /// The shortest of five runs of `f`.
    fn shortest(mut f: impl FnMut()) -> std::time::Duration {
        (0..5)
            .map(|_| {
                let started = std::time::Instant::now();
                f();
                started.elapsed()
            })
            .min()
            .unwrap_or_default()
    }
}
