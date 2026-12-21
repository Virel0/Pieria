//! Each stream's language, title and roles through the probe's report, checked against what
//! ffprobe listed of the same committed files (`labels-ffprobe.txt`): MP4 track names and
//! `kind` roles, Ogg streams' comments, and Matroska subtitles' names and default flags.

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "a test stops at the first surprise"
)]

use std::collections::BTreeMap;

#[allow(
    dead_code,
    reason = "labels need neither common::video nor common::audio"
)]
mod common;

use common::report;

/// One of ffprobe's streams: language, title, then default, forced, comment, hearing impaired
/// and visually impaired.
type Listed = (String, String, [bool; 5]);

fn reference() -> BTreeMap<String, Vec<Listed>> {
    listed_in("labels-ffprobe.txt")
}

/// ffprobe's streams for each file named in the list `name`.
fn listed_in(name: &str) -> BTreeMap<String, Vec<Listed>> {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/files")
        .join(name);
    let mut out: BTreeMap<String, Vec<Listed>> = BTreeMap::new();
    let mut file = String::new();
    for line in std::fs::read_to_string(path).unwrap().lines() {
        let fields: Vec<&str> = line.split(',').collect();
        if fields.len() != 9 {
            file = line.to_owned();
            continue;
        }
        let flags: Vec<bool> = fields[4..].iter().map(|f| *f == "1").collect();
        out.entry(file.clone()).or_default().push((
            fields[2].to_owned(),
            fields[3].to_owned(),
            flags.try_into().unwrap(),
        ));
    }
    out
}

#[test]
fn gives_each_streams_language_roles_and_flags_as_ffprobe_does() {
    let reference = reference();
    for name in ["labels.mp4", "labels.opus", "labels.mkv"] {
        let r = report("pieria-probe", name);
        let listed = &reference[name];
        assert_eq!(r.streams.len(), listed.len(), "{name}");
        for (s, (language, title, flags)) in r.streams.iter().zip(listed) {
            let i = s.index;
            // `und` and an empty language are no language.
            let want = Some(language.as_str()).filter(|l| !l.is_empty() && *l != "und");
            assert_eq!(s.language.as_deref(), want, "{name} {i}");
            // ffprobe gives no MP4 track's name; the others' titles are its title tags.
            if !name.ends_with(".mp4") {
                let want = Some(title.as_str()).filter(|t| !t.is_empty());
                assert_eq!(s.title.as_deref(), want, "{name} {i}");
            }
            let [default, forced, comment, hearing, visual] = *flags;
            assert_eq!((s.default, s.forced), (default, forced), "{name} {i}");
            // A role ffprobe marks is known to be so; one it doesn't is unknown or not so.
            for (got, want) in [
                (s.commentary, comment),
                (s.hearing_impaired, hearing),
                (s.visual_impaired, visual),
            ] {
                assert_eq!(got.unwrap_or(false), want, "{name} {i}");
            }
        }
    }
}

#[test]
fn names_mp4_tracks_from_their_user_data() {
    // The names ffmpeg's writer put in each track's `udta` `name` atom.
    let r = report("pieria-probe", "labels.mp4");
    let titles: Vec<Option<&str>> = r.streams.iter().map(|s| s.title.as_deref()).collect();
    assert_eq!(
        titles,
        [
            None,
            Some("Main audio"),
            Some("Director commentary"),
            Some("English SDH")
        ]
    );
    assert_eq!(r.streams[2].commentary, Some(true));
    assert_eq!(r.streams[3].hearing_impaired, Some(true));
    assert!(r.streams[3].forced);
    // Without a role, it's unknown.
    assert_eq!(r.streams[1].commentary, None);
}

#[test]
fn reads_an_audio_description_tracks_role() {
    // ffmpeg's writer gives the track marked for the visually impaired the `description` role,
    // which ffprobe reads back as that flag.
    let r = report("pieria-probe", "labels-described.mp4");
    let listed = &reference()["labels-described.mp4"];
    assert_eq!((r.streams.len(), listed.len()), (1, 1));
    let [default, forced, comment, hearing, visual] = listed[0].2;
    assert!(visual && default && !forced && !comment && !hearing);
    let s = &r.streams[0];
    assert_eq!(s.visual_impaired, Some(true));
    assert!(s.default && !s.forced);
    assert_eq!(s.title.as_deref(), Some("Audio description"));
    // Roles the track doesn't name are unknown.
    assert_eq!((s.commentary, s.hearing_impaired), (None, None));
}

/// `name`'s languages and roles, each stream's checked against ffprobe's: `und` and an empty
/// language are none.
fn languages_and_roles(name: &str) -> Vec<(Option<String>, [Option<bool>; 3])> {
    let r = report("pieria-probe", name);
    let listed = &listed_in("labels-untold-ffprobe.txt")[name];
    assert_eq!(r.streams.len(), listed.len(), "{name}");
    let mut out = Vec::new();
    for (s, (language, _, flags)) in r.streams.iter().zip(listed) {
        let i = s.index;
        let want = Some(language.as_str()).filter(|l| !l.is_empty() && *l != "und");
        assert_eq!(s.language.as_deref(), want, "{name} {i}");
        let [default, forced, roles @ ..] = *flags;
        assert_eq!((s.default, s.forced), (default, forced), "{name} {i}");
        let got = [s.commentary, s.hearing_impaired, s.visual_impaired];
        assert_eq!(got.map(|g| g.unwrap_or(false)), roles, "{name} {i}");
        out.push((s.language.clone(), got));
    }
    out
}

#[test]
fn reads_matroskas_roles_and_languages_left_untold() {
    let yes = Some(true);
    let language = |l: &str| Some(l.to_owned());
    assert_eq!(
        languages_and_roles("labels-roles.mkv"),
        [
            // `und`, then an empty language.
            (None, [None, None, None]),
            (None, [yes, None, None]),
            (language("fra"), [None, None, yes]),
            // Without the element, RFC 9559's default.
            (language("eng"), [None, None, None]),
            (language("eng"), [None, yes, None]),
        ]
    );
}

#[test]
fn reads_transport_stream_languages_left_untold() {
    let languages: Vec<Option<String>> = languages_and_roles("labels-languages.ts")
        .into_iter()
        .map(|(language, _)| language)
        .collect();
    // `und`, an empty one and none at all.
    assert_eq!(languages, [None, None, None, Some("fra".to_owned())]);
}
