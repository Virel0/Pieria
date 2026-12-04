use super::*;
use crate::testing::{master, text, uint as u};

fn chapter(uid: u64, start: u64, more: &[Vec<u8>]) -> Vec<u8> {
    let mut children = vec![u(ids::CHAPTER_UID, uid), u(ids::CHAPTER_TIME_START, start)];
    children.extend_from_slice(more);
    master(ids::CHAPTER_ATOM, &children)
}

fn display(title: &str, language: Option<&str>) -> Vec<u8> {
    let mut children = vec![text(ids::CHAP_STRING, title)];
    if let Some(l) = language {
        children.push(text(ids::CHAP_LANGUAGE_BCP47, l));
    }
    master(ids::CHAPTER_DISPLAY, &children)
}

#[test]
fn reads_editions_with_nested_chapters_and_their_titles() {
    let opening = chapter(
        1,
        0,
        &[
            u(ids::CHAPTER_TIME_END, 90_000_000_000),
            display("Opening", None),
            display("Ouverture", Some("fr")),
        ],
    );
    let scene = chapter(3, 100_000_000_000, &[display("A scene", None)]);
    let part = chapter(2, 90_000_000_000, &[u(ids::CHAPTER_FLAG_HIDDEN, 1), scene]);
    let edition = master(
        ids::EDITION_ENTRY,
        &[
            u(ids::EDITION_UID, 9),
            u(ids::EDITION_FLAG_DEFAULT, 1),
            opening,
            part,
        ],
    );
    let editions = parse(&edition, 0, &Limits::default()).unwrap();
    let e = &editions[0];
    assert_eq!((e.uid, e.default, e.ordered), (Some(9), true, false));
    assert_eq!(e.chapters.len(), 2);
    let first = &e.chapters[0];
    assert_eq!(
        (first.start_ns, first.end_ns, first.hidden),
        (0, Some(90_000_000_000), false)
    );
    assert_eq!(
        first.titles,
        vec![
            ChapterTitle {
                text: "Opening".to_owned(),
                language: "eng".to_owned()
            },
            ChapterTitle {
                text: "Ouverture".to_owned(),
                language: "fr".to_owned()
            },
        ]
    );
    let second = &e.chapters[1];
    assert!(second.hidden);
    assert_eq!(second.chapters[0].titles[0].text, "A scene");
}

#[test]
fn refuses_a_chapter_without_an_id_or_a_start() {
    let no_start = master(
        ids::EDITION_ENTRY,
        &[master(ids::CHAPTER_ATOM, &[u(ids::CHAPTER_UID, 1)])],
    );
    assert!(parse(&no_start, 0, &Limits::default()).is_err());
    let no_uid = master(
        ids::EDITION_ENTRY,
        &[master(ids::CHAPTER_ATOM, &[u(ids::CHAPTER_TIME_START, 0)])],
    );
    assert!(parse(&no_uid, 0, &Limits::default()).is_err());
}

#[test]
fn nesting_and_counts_stay_within_the_limits() {
    let mut deep = chapter(4, 0, &[]);
    for uid in (1..4).rev() {
        deep = chapter(uid, 0, &[deep]);
    }
    let edition = master(ids::EDITION_ENTRY, &[deep]);
    let shallow = Limits {
        max_depth: 3,
        ..Limits::default()
    };
    assert!(matches!(
        parse(&edition, 0, &shallow),
        Err(Error::TooLarge { .. })
    ));
    let few = Limits {
        max_elements: 3,
        ..Limits::default()
    };
    assert!(matches!(
        parse(&edition, 0, &few),
        Err(Error::TooLarge { .. })
    ));
    assert!(parse(&edition, 0, &Limits::default()).is_ok());
}
