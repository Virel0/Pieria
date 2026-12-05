//! What a transport stream's descriptors say beyond the stream type: DVB's codec descriptors
//! and its subtitling and AAC types (ETSI EN 300 468), and the audio type of H.222.0's ISO 639
//! language descriptor.

use pieria_ts::{Descriptor, Stream};

use crate::Codec;

/// H.222.0's ISO 639 language descriptor.
const LANGUAGE: u8 = 0x0A;
/// EN 300 468's descriptors (table 12) and extended descriptors (table 109).
const SUBTITLING: u8 = 0x59;
const AC3: u8 = 0x6A;
const EAC3: u8 = 0x7A;
const DTS: u8 = 0x7B;
const AAC: u8 = 0x7C;
const EXTENSION: u8 = 0x7F;
const DTS_HD: u8 = 0x0E;

fn find(s: &Stream, tag: u8) -> Option<&Descriptor> {
    s.descriptors.iter().find(|d| d.tag == tag)
}

/// The codec a DVB descriptor names, for private data streams (type 0x06).
pub(super) fn codec(s: &Stream) -> Option<Codec> {
    if s.stream_type != 0x06 {
        return None;
    }
    let has = |tag| find(s, tag).is_some();
    let extension = |tag| {
        s.descriptors
            .iter()
            .any(|d| d.tag == EXTENSION && d.data.first() == Some(&tag))
    };
    Some(if has(SUBTITLING) {
        Codec::DvbSub
    } else if has(AC3) {
        Codec::Ac3
    } else if has(EAC3) {
        Codec::Eac3
    } else if has(DTS) || extension(DTS_HD) {
        Codec::Dts
    } else if has(AAC) {
        Codec::Aac
    } else {
        return None;
    })
}

/// The language a DVB subtitling descriptor gives its first subtitles.
pub(super) fn subtitle_language(s: &Stream) -> Option<String> {
    let code = find(s, SUBTITLING)?.data.first_chunk::<3>()?;
    code.iter().all(u8::is_ascii_alphabetic).then(|| {
        code.iter()
            .map(|&b| char::from(b.to_ascii_lowercase()))
            .collect()
    })
}

/// Who a stream is for, as its descriptors say: for the hard of hearing, for the visually
/// impaired, and commentary. Each is unknown where nothing says.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct Purpose {
    pub hearing_impaired: Option<bool>,
    pub visual_impaired: Option<bool>,
    pub commentary: Option<bool>,
}

/// The stream's purpose from the first of: DVB's subtitling type (table 26, stream content
/// 0x3), DVB's AAC type (table 26, stream content 0x6), or H.222.0's audio type (table 2-63).
pub(super) fn purpose(s: &Stream) -> Purpose {
    let known = |hearing: bool, visual: bool, commentary: bool| Purpose {
        hearing_impaired: Some(hearing),
        visual_impaired: Some(visual),
        commentary: Some(commentary),
    };
    if let Some(t) = find(s, SUBTITLING).and_then(|d| d.data.get(3)) {
        match t {
            0x10..=0x16 => return known(false, false, false),
            0x20..=0x26 => return known(true, false, false),
            _ => {}
        }
    }
    if let Some(t) = aac_type(s) {
        match t {
            0x01 | 0x03 | 0x05 | 0x43 => return known(false, false, false),
            0x41 | 0x45 => return known(true, false, false),
            0x40 | 0x44 | 0x47..=0x4A => return known(false, true, false),
            _ => {}
        }
    }
    match find(s, LANGUAGE).and_then(|d| d.data.get(3)) {
        Some(0x01 | 0x80..=0x82) => known(false, false, false),
        Some(0x02) => known(true, false, false),
        Some(0x03) => known(false, true, false),
        Some(0x83 | 0x84) => known(false, false, true),
        _ => Purpose::default(),
    }
}

/// DVB's AAC type, if the stream's AAC descriptor gives one (annex H, table H.1).
fn aac_type(s: &Stream) -> Option<u8> {
    let d = find(s, AAC)?;
    let flags = *d.data.get(1)?;
    (flags & 0x80 != 0)
        .then(|| d.data.get(2).copied())
        .flatten()
}

/// Whether DVB's AAC type says HE-AAC v2. Its other values name HE-AAC for plain AAC too
/// (table 26, note 7), so they don't tell the profile.
pub(super) fn he_aac_v2(s: &Stream) -> bool {
    matches!(aac_type(s), Some(0x43..=0x46 | 0x49 | 0x4A))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stream(stream_type: u8, descriptors: &[(u8, &[u8])]) -> Stream {
        Stream {
            pid: 0x100,
            stream_type,
            language: None,
            registration: None,
            descriptors: descriptors
                .iter()
                .map(|&(tag, data)| Descriptor {
                    tag,
                    data: data.to_vec(),
                })
                .collect(),
            first_pts: None,
            last_pts: None,
        }
    }

    #[test]
    fn names_codecs_by_dvb_descriptors_on_private_data() {
        let named = |tag, data: &[u8]| codec(&stream(0x06, &[(tag, data)]));
        assert_eq!(
            named(SUBTITLING, b"eng\x10\0\x01\0\x01"),
            Some(Codec::DvbSub)
        );
        assert_eq!(named(AC3, &[0]), Some(Codec::Ac3));
        assert_eq!(named(EAC3, &[0]), Some(Codec::Eac3));
        assert_eq!(named(DTS, &[0; 5]), Some(Codec::Dts));
        assert_eq!(named(EXTENSION, &[DTS_HD, 0]), Some(Codec::Dts));
        assert_eq!(named(AAC, &[0x58]), Some(Codec::Aac));
        assert_eq!(named(0x56, b"eng"), None, "teletext");
        // Only on private data.
        assert_eq!(codec(&stream(0x0F, &[(AC3, &[0])])), None);
    }

    #[test]
    fn reads_who_a_stream_is_for() {
        let p = |tag, data: &[u8]| purpose(&stream(0x06, &[(tag, data)]));
        assert_eq!(
            p(SUBTITLING, b"deu\x20\0\x01\0\x01").hearing_impaired,
            Some(true)
        );
        assert_eq!(
            p(SUBTITLING, b"deu\x10\0\x01\0\x01").hearing_impaired,
            Some(false)
        );
        assert_eq!(p(AAC, &[0x58, 0x80, 0x40]).visual_impaired, Some(true));
        assert_eq!(p(AAC, &[0x58, 0x80, 0x45]).hearing_impaired, Some(true));
        assert_eq!(p(LANGUAGE, b"eng\x02").hearing_impaired, Some(true));
        assert_eq!(p(LANGUAGE, b"eng\x03").visual_impaired, Some(true));
        assert_eq!(p(LANGUAGE, b"eng\x83").commentary, Some(true));
        assert_eq!(p(LANGUAGE, b"eng\x80").commentary, Some(false));
        assert_eq!(p(LANGUAGE, b"eng\x00"), Purpose::default());
        assert_eq!(p(LANGUAGE, b"eng"), Purpose::default());
        assert_eq!(
            subtitle_language(&stream(0x06, &[(SUBTITLING, b"FRA\x10\0\x01\0\x01")])),
            Some("fra".into())
        );
    }

    #[test]
    fn tells_he_aac_v2_only() {
        let s = |t| stream(0x0F, &[(AAC, &[0x58, 0x80, t])]);
        assert!(he_aac_v2(&s(0x43)));
        assert!(he_aac_v2(&s(0x4A)));
        assert!(
            !he_aac_v2(&s(0x03)),
            "HE-AAC's value, used for plain AAC too"
        );
        assert!(
            !he_aac_v2(&stream(0x0F, &[(AAC, &[0x58, 0x00, 0x43])])),
            "no type flag"
        );
    }
}
