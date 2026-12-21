use super::*;
use crate::testing::{el, master, text, uint as u};

fn simple_tag(name: &str, value: &str, more: &[Vec<u8>]) -> Vec<u8> {
    let mut children = vec![text(ids::TAG_NAME, name), text(ids::TAG_STRING, value)];
    children.extend_from_slice(more);
    master(ids::SIMPLE_TAG, &children)
}

#[test]
fn reads_a_tracks_duration_tag_and_nested_tags() {
    let targets = master(
        ids::TARGETS,
        &[
            u(ids::TARGET_TYPE_VALUE, 30),
            u(ids::TAG_TRACK_UID, 77),
            u(ids::TAG_CHAPTER_UID, 0),
        ],
    );
    let nested = simple_tag(
        "ARTIST",
        "Someone",
        &[simple_tag("SORT_WITH", "One, Some", &[])],
    );
    let body = master(
        ids::TAG,
        &[
            targets,
            simple_tag("DURATION", "00:00:01.000000000", &[]),
            nested,
        ],
    );
    let tags = parse(&body, 0, &Limits::default()).unwrap();
    let t = &tags[0];
    assert_eq!((t.target_type_value, t.track_uids.clone()), (30, vec![77]));
    assert!(
        t.chapter_uids.is_empty(),
        "a UID of zero means all, so it isn't kept"
    );
    assert_eq!(t.simple_tags[0].name, "DURATION");
    assert_eq!(
        t.simple_tags[0].value,
        TagValue::String("00:00:01.000000000".to_owned())
    );
    assert_eq!(
        (t.simple_tags[0].language.as_str(), t.simple_tags[0].default),
        ("und", true)
    );
    assert_eq!(t.simple_tags[1].children[0].name, "SORT_WITH");
}

#[test]
fn a_tag_without_targets_is_about_the_whole_file_and_may_hold_bytes() {
    let body = master(
        ids::TAG,
        &[master(
            ids::SIMPLE_TAG,
            &[
                text(ids::TAG_NAME, "COVER"),
                el(ids::TAG_BINARY, &[1, 2, 3]),
                text(ids::TAG_LANGUAGE_BCP47, "en-GB"),
            ],
        )],
    );
    let t = &parse(&body, 0, &Limits::default()).unwrap()[0];
    assert_eq!(t.target_type_value, 50);
    assert!(t.track_uids.is_empty());
    assert_eq!(t.simple_tags[0].value, TagValue::Binary(vec![1, 2, 3]));
    assert_eq!(t.simple_tags[0].language, "en-GB");
}

#[test]
fn nesting_stays_within_the_limits() {
    let mut deep = simple_tag("D", "4", &[]);
    for depth in (1..4).rev() {
        deep = simple_tag("D", &depth.to_string(), &[deep]);
    }
    let body = master(ids::TAG, &[deep]);
    let shallow = Limits {
        max_depth: 3,
        ..Limits::default()
    };
    assert!(matches!(
        parse(&body, 0, &shallow),
        Err(Error::TooLarge { .. })
    ));
}

#[test]
fn reads_a_target_types_name_and_drops_one_that_isnt_ascii() {
    let tag = |name: &[u8]| {
        let targets = master(
            ids::TARGETS,
            &[u(ids::TARGET_TYPE_VALUE, 60), el(ids::TARGET_TYPE, name)],
        );
        master(ids::TAG, &[targets, simple_tag("TITLE", "A show", &[])])
    };
    let tags = parse(&tag(b"SEASON"), 0, &Limits::default()).unwrap();
    assert_eq!(
        (tags[0].target_type_value, tags[0].target_type.as_deref()),
        (60, Some("SEASON"))
    );
    let tags = parse(&tag(b"SAISON\xC9"), 0, &Limits::default()).unwrap();
    assert_eq!(
        (tags[0].target_type_value, tags[0].target_type.clone()),
        (60, None)
    );
    assert_eq!(tags[0].simple_tags[0].name, "TITLE");
    let untold = master(ids::TAG, &[simple_tag("TITLE", "A film", &[])]);
    let tags = parse(&untold, 0, &Limits::default()).unwrap();
    assert_eq!(tags[0].target_type, None);
}

#[test]
fn tells_a_tags_language_and_default_flag_as_written() {
    let written = |more: &[Vec<u8>]| {
        let body = master(ids::TAG, &[simple_tag("TITLE", "A film", more)]);
        parse(&body, 0, &Limits::default()).unwrap()[0].simple_tags[0].clone()
    };
    let bare = written(&[]);
    assert_eq!(
        (bare.older_language.clone(), bare.default_flag),
        (None, None)
    );
    assert_eq!((bare.language.as_str(), bare.default), ("und", true));
    let both = written(&[
        text(ids::TAG_LANGUAGE, "fre"),
        text(ids::TAG_LANGUAGE_BCP47, "fr"),
        u(ids::TAG_DEFAULT, 0),
    ]);
    assert_eq!(both.older_language.as_deref(), Some("fre"));
    assert_eq!((both.language.as_str(), both.default), ("fr", false));
    assert_eq!(both.default_flag, Some(false));
    // Saying what the elements' defaults say means the same, but isn't written the same.
    let said = written(&[text(ids::TAG_LANGUAGE, "und"), u(ids::TAG_DEFAULT, 1)]);
    assert_eq!((said.language.as_str(), said.default), ("und", true));
    assert_ne!(said, bare);
}
