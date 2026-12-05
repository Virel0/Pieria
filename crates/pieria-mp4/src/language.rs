//! Macintosh language codes as ISO 639-2/T codes. The codes and their languages are the table in
//! Apple's QuickTime File Format ("Language code values"); each language is given its
//! ISO 639-2/T code.

use crate::track::Language;

/// Each Macintosh code with its language's ISO 639-2/T code. Chinese, Traditional and
/// Simplified, are both `zho`; Flemish is Dutch's `nld`, and Moldavian Romanian's `ron`, as
/// ISO 639-2 lists them; Saami is the Sami languages' `smi`.
const MACINTOSH: [(u16, &str); 105] = [
    (0, "eng"),
    (1, "fra"),
    (2, "deu"),
    (3, "ita"),
    (4, "nld"),
    (5, "swe"),
    (6, "spa"),
    (7, "dan"),
    (8, "por"),
    (9, "nor"),
    (10, "heb"),
    (11, "jpn"),
    (12, "ara"),
    (13, "fin"),
    (14, "ell"),
    (15, "isl"),
    (16, "mlt"),
    (17, "tur"),
    (18, "hrv"),
    (19, "zho"),
    (20, "urd"),
    (21, "hin"),
    (22, "tha"),
    (23, "kor"),
    (24, "lit"),
    (25, "pol"),
    (26, "hun"),
    (27, "est"),
    (28, "lav"),
    (29, "smi"),
    (30, "fao"),
    (31, "fas"),
    (32, "rus"),
    (33, "zho"),
    (34, "nld"),
    (35, "gle"),
    (36, "sqi"),
    (37, "ron"),
    (38, "ces"),
    (39, "slk"),
    (40, "slv"),
    (41, "yid"),
    (42, "srp"),
    (43, "mkd"),
    (44, "bul"),
    (45, "ukr"),
    (46, "bel"),
    (47, "uzb"),
    (48, "kaz"),
    (49, "aze"),
    (50, "aze"),
    (51, "hye"),
    (52, "kat"),
    (53, "ron"),
    (54, "kir"),
    (55, "tgk"),
    (56, "tuk"),
    (57, "mon"),
    (58, "mon"),
    (59, "pus"),
    (60, "kur"),
    (61, "kas"),
    (62, "snd"),
    (63, "bod"),
    (64, "nep"),
    (65, "san"),
    (66, "mar"),
    (67, "ben"),
    (68, "asm"),
    (69, "guj"),
    (70, "pan"),
    (71, "ori"),
    (72, "mal"),
    (73, "kan"),
    (74, "tam"),
    (75, "tel"),
    (76, "sin"),
    (77, "mya"),
    (78, "khm"),
    (79, "lao"),
    (80, "vie"),
    (81, "ind"),
    (82, "tgl"),
    (83, "msa"),
    (84, "msa"),
    (85, "amh"),
    (87, "orm"),
    (88, "som"),
    (89, "swa"),
    (90, "kin"),
    (91, "run"),
    (92, "nya"),
    (93, "mlg"),
    (94, "epo"),
    (128, "cym"),
    (129, "eus"),
    (130, "cat"),
    (131, "lat"),
    (132, "que"),
    (133, "grn"),
    (134, "aym"),
    (135, "tat"),
    (136, "uig"),
    (137, "dzo"),
    (138, "jav"),
];

impl Language {
    /// The language as an ISO 639-2/T code: an ISO code as it is, a Macintosh code as its
    /// language's. None for a Macintosh code Apple's table doesn't list, or no language.
    pub fn iso639(&self) -> Option<&str> {
        match self {
            Self::Iso639(code) => Some(code),
            Self::Macintosh(code) => MACINTOSH
                .iter()
                .find(|(c, _)| c == code)
                .map(|&(_, iso)| iso),
            Self::Unspecified => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gives_iso_codes_for_macintosh_codes() {
        assert_eq!(Language::Macintosh(0).iso639(), Some("eng"));
        assert_eq!(Language::Macintosh(11).iso639(), Some("jpn"));
        assert_eq!(Language::Macintosh(138).iso639(), Some("jav"));
        // 86 and 95 to 127 aren't in Apple's table.
        assert_eq!(Language::Macintosh(86).iso639(), None);
        assert_eq!(Language::Macintosh(100).iso639(), None);
        assert_eq!(Language::Iso639("fra".into()).iso639(), Some("fra"));
        assert_eq!(Language::Unspecified.iso639(), None);
    }

    #[test]
    fn lists_each_code_once_in_order() {
        assert!(
            MACINTOSH
                .windows(2)
                .all(|w| matches!(w, [a, b] if a.0 < b.0))
        );
        assert!(MACINTOSH.iter().all(|(_, iso)| iso.len() == 3));
    }
}
