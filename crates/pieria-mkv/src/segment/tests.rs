use super::*;
use crate::testing::{el, float as f, master, text, uint as u};
use crate::{DocType, TrackKind};

fn ebml_header(doc_type: &str) -> Vec<u8> {
    master(
        ids::EBML,
        &[text(ids::DOC_TYPE, doc_type), u(ids::DOC_TYPE_VERSION, 4)],
    )
}

fn info() -> Vec<u8> {
    master(
        ids::INFO,
        &[u(ids::TIMESTAMP_SCALE, 1_000_000), f(ids::DURATION, 2000.0)],
    )
}

fn tracks() -> Vec<u8> {
    let video = master(
        ids::VIDEO,
        &[u(ids::PIXEL_WIDTH, 64), u(ids::PIXEL_HEIGHT, 48)],
    );
    master(
        ids::TRACKS,
        &[master(
            ids::TRACK_ENTRY,
            &[
                u(ids::TRACK_NUMBER, 1),
                u(ids::TRACK_TYPE, 1),
                text(ids::CODEC_ID, "V_AV1"),
                video,
            ],
        )],
    )
}

/// A cluster of unknown size, as a live recording writes it: every size bit set.
fn open_cluster() -> Vec<u8> {
    let mut out = vec![0x1F, 0x43, 0xB6, 0x75, 0xFF];
    out.extend_from_slice(&[0xE7, 0x81, 0x00]);
    out
}

/// A seek head entry for `id` at `position` from the segment's data, the position in eight
/// bytes so an entry's length doesn't depend on it.
fn seek(id: u32, position: u64) -> Vec<u8> {
    master(
        ids::SEEK,
        &[
            el(ids::SEEK_ID, &id.to_be_bytes()),
            el(ids::SEEK_POSITION, &position.to_be_bytes()),
        ],
    )
}

#[test]
fn reads_a_file_laid_out_in_the_usual_order() {
    let cluster = el(0x1F43_B675, &[0xE7, 0x81, 0x00]);
    let file = [
        ebml_header("webm"),
        master(ids::SEGMENT, &[info(), tracks(), cluster]),
    ]
    .concat();
    let mkv = read(file.as_slice(), &Limits::default()).unwrap();
    assert_eq!((mkv.doc_type, mkv.doc_type_version), (DocType::WebM, 4));
    assert_eq!(mkv.info.duration_ns, Some(2_000_000_000));
    assert_eq!(mkv.tracks.len(), 1);
    assert_eq!(mkv.tracks[0].kind, TrackKind::Video);
    assert_eq!(
        mkv.tracks[0].video.as_ref().map(|v| v.pixel_width),
        Some(64)
    );
}

#[test]
fn steps_over_void_elements_before_the_segment() {
    let file = [
        ebml_header("matroska"),
        el(ids::VOID, &[0; 5]),
        master(ids::SEGMENT, &[info(), tracks()]),
    ]
    .concat();
    assert_eq!(
        read(file.as_slice(), &Limits::default()).unwrap().doc_type,
        DocType::Matroska
    );
}

#[test]
fn finds_tracks_behind_a_cluster_of_unknown_size_through_the_seek_head() {
    // Segment data: seek head, info, a cluster of unknown size, then the tracks.
    let seek_head_len =
        master(ids::SEEK_HEAD, &[seek(ids::INFO, 0), seek(ids::TRACKS, 0)]).len() as u64;
    let (info, cluster) = (info(), open_cluster());
    let tracks_at = seek_head_len + (info.len() + cluster.len()) as u64;
    let seek_head = master(
        ids::SEEK_HEAD,
        &[seek(ids::INFO, seek_head_len), seek(ids::TRACKS, tracks_at)],
    );
    let mut segment = vec![0x18, 0x53, 0x80, 0x67, 0xFF];
    segment.extend([seek_head, info, cluster, tracks()].concat());
    // The segment's own header is five bytes: its four-byte ID and an unknown size.
    let file = [ebml_header("matroska"), segment].concat();
    let mkv = read(file.as_slice(), &Limits::default()).unwrap();
    assert_eq!(mkv.tracks[0].codec_id, "V_AV1");
}

#[test]
fn says_what_is_missing_or_wrong() {
    let no_tracks = [ebml_header("matroska"), master(ids::SEGMENT, &[info()])].concat();
    assert!(matches!(
        read(no_tracks.as_slice(), &Limits::default()),
        Err(Error::Invalid { .. })
    ));
    let not_ebml = b"RIFF\0\0\0\0WAVE".to_vec();
    assert!(read(not_ebml.as_slice(), &Limits::default()).is_err());
    let no_segment = [ebml_header("matroska"), info()].concat();
    assert!(matches!(
        read(no_segment.as_slice(), &Limits::default()),
        Err(Error::Invalid { .. })
    ));
    let cut = [
        ebml_header("matroska"),
        master(ids::SEGMENT, &[info(), tracks()]),
    ]
    .concat();
    assert!(matches!(
        read(&cut[..cut.len() - 4], &Limits::default()),
        Err(Error::Truncated { .. })
    ));
}

#[test]
fn refuses_a_seek_head_pointing_at_the_wrong_element() {
    let seek_head = master(ids::SEEK_HEAD, &[seek(ids::TRACKS, 0)]);
    let mut segment = vec![0x18, 0x53, 0x80, 0x67, 0xFF];
    segment.extend([seek_head, info(), open_cluster()].concat());
    let file = [ebml_header("matroska"), segment].concat();
    assert!(matches!(
        read(file.as_slice(), &Limits::default()),
        Err(Error::Invalid { .. })
    ));
}
