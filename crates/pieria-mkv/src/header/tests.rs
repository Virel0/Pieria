use super::*;
use crate::testing::{text, uint as u};

#[test]
fn reads_the_document_type_and_version() {
    let body = [text(ids::DOC_TYPE, "webm"), u(ids::DOC_TYPE_VERSION, 4)].concat();
    assert_eq!(parse(&body, 0), Ok((DocType::WebM, 4)));
    let body = text(ids::DOC_TYPE, "matroska");
    assert_eq!(
        parse(&body, 0),
        Ok((DocType::Matroska, 1)),
        "version 1 unless said"
    );
}

#[test]
fn refuses_what_it_cant_read() {
    let other = text(ids::DOC_TYPE, "mkv3d");
    assert!(matches!(parse(&other, 0), Err(Error::Unsupported { .. })));
    assert!(
        matches!(parse(&[], 0), Err(Error::Unsupported { .. })),
        "no document type"
    );
    let newer = [
        text(ids::DOC_TYPE, "matroska"),
        u(ids::DOC_TYPE_READ_VERSION, 5),
    ]
    .concat();
    assert!(matches!(parse(&newer, 0), Err(Error::Unsupported { .. })));
    let long_ids = [
        u(ids::EBML_MAX_ID_LENGTH, 5),
        text(ids::DOC_TYPE, "matroska"),
    ]
    .concat();
    assert!(matches!(
        parse(&long_ids, 0),
        Err(Error::Unsupported { .. })
    ));
    let read2 = [
        u(ids::EBML_READ_VERSION, 2),
        text(ids::DOC_TYPE, "matroska"),
    ]
    .concat();
    assert!(matches!(parse(&read2, 0), Err(Error::Unsupported { .. })));
}
