use super::*;
use crate::testing::{el, master, text, uint as u};

fn attached(uid: u64, name: &str, data: &[u8]) -> Vec<u8> {
    master(
        ids::ATTACHED_FILE,
        &[
            u(ids::FILE_UID, uid),
            text(ids::FILE_NAME, name),
            text(ids::FILE_MEDIA_TYPE, "font/ttf"),
            el(ids::FILE_DATA, data),
        ],
    )
}

#[test]
fn lists_attachments_and_reads_one_only_when_asked() {
    let file = master(
        ids::ATTACHMENTS,
        &[
            attached(5, "Sans.ttf", b"not really a font"),
            attached(6, "Serif.otf", b"nor this"),
        ],
    );
    let header = read_header(file.as_slice(), 0).unwrap();
    let files = list(file.as_slice(), &header, &Limits::default()).unwrap();
    assert_eq!(files.len(), 2);
    assert_eq!(
        (
            files[0].uid,
            files[0].name.as_str(),
            files[0].media_type.as_str()
        ),
        (5, "Sans.ttf", "font/ttf")
    );
    assert_eq!((files[0].size, files[0].description.clone()), (17, None));
    assert_eq!(
        read_attachment(file.as_slice(), &files[1], &Limits::default()).unwrap(),
        b"nor this"
    );
    let small = Limits {
        max_allocation: 4,
        ..Limits::default()
    };
    assert!(matches!(
        read_attachment(file.as_slice(), &files[0], &small),
        Err(Error::TooLarge { .. })
    ));
}

#[test]
fn refuses_an_attachment_missing_its_data_or_name() {
    let no_data = master(
        ids::ATTACHMENTS,
        &[master(
            ids::ATTACHED_FILE,
            &[
                u(ids::FILE_UID, 5),
                text(ids::FILE_NAME, "a"),
                text(ids::FILE_MEDIA_TYPE, "font/ttf"),
            ],
        )],
    );
    let header = read_header(no_data.as_slice(), 0).unwrap();
    assert!(list(no_data.as_slice(), &header, &Limits::default()).is_err());
}

#[test]
fn an_attachment_past_the_end_of_the_source_is_refused_before_allocating() {
    let file = master(ids::ATTACHMENTS, &[attached(5, "Sans.ttf", b"0123456789")]);
    let header = read_header(file.as_slice(), 0).unwrap();
    let listed = list(file.as_slice(), &header, &Limits::default()).unwrap();
    let cut = &file[..file.len() - 3];
    assert!(matches!(
        read_attachment(cut, &listed[0], &Limits::default()),
        Err(Error::Truncated { .. })
    ));
}
