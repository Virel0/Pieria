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

#[test]
fn finds_cues_and_tags_written_after_the_clusters_through_the_seek_head() {
    let cluster = el(ids::CLUSTER, &[0xE7, 0x81, 0x00]);
    let cues = master(
        ids::CUES,
        &[master(
            ids::CUE_POINT,
            &[
                u(ids::CUE_TIME, 0),
                master(
                    ids::CUE_TRACK_POSITIONS,
                    &[u(ids::CUE_TRACK, 1), el(ids::CUE_CLUSTER_POSITION, &[0; 8])],
                ),
            ],
        )],
    );
    let tags = master(
        ids::TAGS,
        &[master(
            ids::TAG,
            &[master(
                ids::SIMPLE_TAG,
                &[text(ids::TAG_NAME, "TITLE"), text(ids::TAG_STRING, "Test")],
            )],
        )],
    );
    // Laid out as: seek head, info, tracks, cluster, cues, tags.
    let ids_in_order = [ids::INFO, ids::TRACKS, ids::CUES, ids::TAGS];
    let seek_head_len = master(ids::SEEK_HEAD, &ids_in_order.map(|id| seek(id, 0))).len() as u64;
    let (info, tracks) = (info(), tracks());
    let cluster_at = seek_head_len + (info.len() + tracks.len()) as u64;
    let cues_at = cluster_at + cluster.len() as u64;
    let tags_at = cues_at + cues.len() as u64;
    let seek_head = master(
        ids::SEEK_HEAD,
        &[
            seek(ids::INFO, seek_head_len),
            seek(ids::TRACKS, seek_head_len + info.len() as u64),
            seek(ids::CUES, cues_at),
            seek(ids::TAGS, tags_at),
        ],
    );
    // The cue's cluster position, relative to the segment's data, written over its zeros.
    let mut cues = cues;
    let len = cues.len();
    cues[len - 8..].copy_from_slice(&cluster_at.to_be_bytes());
    let segment = master(
        ids::SEGMENT,
        &[seek_head, info, tracks, cluster, cues, tags],
    );
    let file = [ebml_header("matroska"), segment].concat();
    let segment_data_at = (ebml_header("matroska").len() + 12) as u64;

    let mkv = read(file.as_slice(), &Limits::default()).unwrap();
    assert_eq!(mkv.tags[0].simple_tags[0].name, "TITLE");
    let points = crate::read_cues(file.as_slice(), &mkv, &Limits::default()).unwrap();
    assert_eq!(points.len(), 1);
    assert_eq!(points[0].cluster_at, segment_data_at + cluster_at);
    let at_cue = read_header(file.as_slice(), points[0].cluster_at).unwrap();
    assert_eq!(at_cue.id, ids::CLUSTER, "the cue points at the cluster");
}

/// A file whose seek head points at tags and a second seek head after its cluster, where they start,
/// and the same for a track list there when `tracks_last`.
fn with_tags_last(tracks_last: bool) -> (Vec<u8>, usize) {
    let cluster = el(ids::CLUSTER, &[0xE7, 0x81, 0x00]);
    let tags = master(ids::TAGS, &[master(ids::TAG, &[])]);
    let second = master(ids::SEEK_HEAD, &[seek(ids::INFO, 0)]);
    let last = if tracks_last { ids::TRACKS } else { ids::TAGS };
    let seek_head_len = master(
        ids::SEEK_HEAD,
        &[seek(last, 0), seek(ids::SEEK_HEAD, 0), seek(ids::CUES, 0)],
    )
    .len() as u64;
    let front = if tracks_last {
        info()
    } else {
        [info(), tracks()].concat()
    };
    let last_at = seek_head_len + (front.len() + cluster.len()) as u64;
    let body = if tracks_last { tracks() } else { tags };
    let second_at = last_at + body.len() as u64;
    let seek_head = master(
        ids::SEEK_HEAD,
        &[
            seek(last, last_at),
            seek(ids::SEEK_HEAD, second_at),
            // Cues past even the whole file's end.
            seek(ids::CUES, second_at + 1000),
        ],
    );
    // The segment's size is unknown, so the walk alone doesn't refuse the end.
    let mut segment = vec![0x18, 0x53, 0x80, 0x67, 0xFF];
    segment.extend([seek_head, front, cluster, body, second].concat());
    let start = ebml_header("matroska");
    let at = start.len() + 5 + last_at as usize;
    ([start, segment].concat(), at)
}

#[test]
fn a_file_cut_short_reads_without_what_came_after_the_end() {
    let (file, tags_at) = with_tags_last(false);
    let whole = read(file.as_slice(), &Limits::default()).unwrap();
    assert_eq!(whole.tags.len(), 1);
    for end in tags_at..file.len() {
        let mkv = read(&file[..end], &Limits::default()).unwrap();
        assert_eq!(mkv.tracks, whole.tracks, "cut at {end}");
        assert!(
            crate::read_cues(&file[..end], &mkv, &Limits::default())
                .unwrap()
                .is_empty()
        );
        // The tags are there once all of them is.
        assert!(
            mkv.tags.is_empty() || mkv.tags == whole.tags,
            "cut at {end}"
        );
    }
    assert!(
        read(&file[..tags_at + 1], &Limits::default())
            .unwrap()
            .tags
            .is_empty()
    );
}

#[test]
fn a_file_cut_before_its_track_list_is_truncated() {
    let (file, tracks_at) = with_tags_last(true);
    assert_eq!(
        read(file.as_slice(), &Limits::default())
            .unwrap()
            .tracks
            .len(),
        1
    );
    for end in [tracks_at, tracks_at + 1, tracks_at + 9] {
        assert!(matches!(
            read(&file[..end], &Limits::default()),
            Err(Error::Truncated { .. })
        ));
    }
}

#[test]
fn a_title_or_date_that_isnt_valid_is_dropped_and_the_file_still_reads() {
    let file = |title: &[u8], date: &[u8]| {
        let info = master(
            ids::INFO,
            &[
                u(ids::TIMESTAMP_SCALE, 1_000_000),
                el(ids::TITLE, title),
                el(ids::DATE_UTC, date),
            ],
        );
        let cluster = el(0x1F43_B675, &[0xE7, 0x81, 0x00]);
        [
            ebml_header("matroska"),
            master(ids::SEGMENT, &[info, tracks(), cluster]),
        ]
        .concat()
    };
    let good = file("Café".as_bytes(), &(-1i64).to_be_bytes());
    let mkv = read(good.as_slice(), &Limits::default()).unwrap();
    assert_eq!(
        (mkv.title.as_deref(), mkv.date_utc_ns),
        (Some("Café"), Some(-1))
    );
    // A Latin-1 title, as older muxers wrote, and a nine-byte date.
    let bad = file(b"Caf\xE9", &[0; 9]);
    let mkv = read(bad.as_slice(), &Limits::default()).unwrap();
    assert_eq!((mkv.title, mkv.date_utc_ns), (None, None));
    assert_eq!(mkv.tracks.len(), 1);
}

#[test]
fn a_segment_of_unknown_size_ends_where_the_file_does() {
    let mut segment = vec![0x18, 0x53, 0x80, 0x67, 0xFF];
    segment.extend([info(), tracks()].concat());
    // Two bytes of an element's header, as a file whose writing stopped there leaves it.
    segment.extend_from_slice(&[0x61, 0xA7]);
    let file = [ebml_header("matroska"), segment].concat();
    let mkv = read(file.as_slice(), &Limits::default()).unwrap();
    assert_eq!(mkv.tracks.len(), 1);
}

#[test]
fn reads_the_segments_links_and_drops_a_uuid_that_isnt_sixteen_bytes() {
    let file = |segment: &[u8], prev: &[u8], next: &[u8]| {
        let info = master(
            ids::INFO,
            &[
                u(ids::TIMESTAMP_SCALE, 1_000_000),
                el(ids::SEGMENT_UUID, segment),
                el(ids::PREV_UUID, prev),
                el(ids::NEXT_UUID, next),
            ],
        );
        let cluster = el(0x1F43_B675, &[0xE7, 0x81, 0x00]);
        [
            ebml_header("matroska"),
            master(ids::SEGMENT, &[info, tracks(), cluster]),
        ]
        .concat()
    };
    let (own, before, after) = ([1; 16], [2; 16], [3; 16]);
    let linked = file(&own, &before, &after);
    let mkv = read(linked.as_slice(), &Limits::default()).unwrap();
    assert_eq!(
        (mkv.segment_uuid, mkv.prev_uuid, mkv.next_uuid),
        (Some(own), Some(before), Some(after))
    );
    let bad = file(&[1; 17], &[], &after);
    let mkv = read(bad.as_slice(), &Limits::default()).unwrap();
    assert_eq!(
        (mkv.segment_uuid, mkv.prev_uuid, mkv.next_uuid),
        (None, None, Some(after))
    );
    assert_eq!(mkv.tracks.len(), 1);
}

#[test]
fn an_all_zero_uuid_is_dropped() {
    let info = master(
        ids::INFO,
        &[
            u(ids::TIMESTAMP_SCALE, 1_000_000),
            el(ids::SEGMENT_UUID, &[0; 16]),
            el(ids::NEXT_UUID, &[0; 16]),
        ],
    );
    let cluster = el(0x1F43_B675, &[0xE7, 0x81, 0x00]);
    let file = [
        ebml_header("matroska"),
        master(ids::SEGMENT, &[info, tracks(), cluster]),
    ]
    .concat();
    let mkv = read(file.as_slice(), &Limits::default()).unwrap();
    assert_eq!((mkv.segment_uuid, mkv.next_uuid), (None, None));
}
