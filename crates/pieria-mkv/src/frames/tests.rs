use super::*;
use crate::blocks::tests::{ebml_header, open_file, simple, tracks};
use crate::ids;
use crate::read;
use crate::testing::{el, master, text, uint as u};

fn all(data: &[u8], tracks: &[u64], from: Option<u64>) -> Result<Vec<Frame>, Error> {
    let mkv = read(data, &Limits::default())?;
    let mut out = Vec::new();
    each_frame(data, &mkv, tracks, from, &Limits::default(), |f| {
        out.push(f);
        Ok(ControlFlow::Continue(()))
    })?;
    Ok(out)
}

fn summary(frames: &[Frame]) -> Vec<(u64, i64, bool, Vec<u8>)> {
    frames
        .iter()
        .map(|f| (f.track, f.timestamp, f.keyframe, f.data.clone()))
        .collect()
}

#[test]
fn gives_every_frame_in_file_order_with_laces_split_and_headers_put_back() {
    let data = open_file();
    let got = all(&data, &[1, 2], None).unwrap();
    assert_eq!(
        summary(&got),
        [
            (1, 1000, true, b"key".to_vec()),
            (2, 995, true, vec![0x0B, 0x77, 0x01, 0x02]),
            (1, 1040, false, b"delta".to_vec()),
            (2, 1030, true, vec![0x0B, 0x77, 0xAA]),
            (2, 1030, true, vec![0x0B, 0x77, 0xBB]),
            (1, 2000, true, b"key2".to_vec()),
            (1, 2040, false, b"delta2".to_vec()),
        ]
    );
    let video = all(&data, &[1], None).unwrap();
    assert_eq!(video.len(), 4);
    assert!(video.iter().all(|f| f.track == 1 && f.duration.is_none()));
}

#[test]
fn says_where_each_frame_sits_in_its_lace() {
    let data = open_file();
    let laces = |frames: Vec<Frame>| -> Vec<(i64, u16, u16)> {
        frames
            .iter()
            .filter(|f| f.track == 2)
            .map(|f| (f.timestamp, f.lace.index, f.lace.count))
            .collect()
    };
    // The block at 1030 laces two frames; the one at 995 holds one, unlaced.
    let want = [(995, 0, 1), (1030, 0, 2), (1030, 1, 2)];
    assert_eq!(laces(all(&data, &[2], None).unwrap()), want);
    let mkv = read(data.as_slice(), &Limits::default()).unwrap();
    let first = crate::first_frames(data.as_slice(), &mkv, &[2], 3, &Limits::default()).unwrap();
    assert_eq!(laces(first), want);
}

#[test]
fn starts_at_a_cluster_and_stops_when_asked() {
    let data = open_file();
    let second = data
        .windows(4)
        .rposition(|w| w == [0x1F, 0x43, 0xB6, 0x75])
        .unwrap() as u64;
    let got = all(&data, &[1, 2], Some(second)).unwrap();
    assert_eq!(
        summary(&got),
        [
            (1, 2000, true, b"key2".to_vec()),
            (1, 2040, false, b"delta2".to_vec()),
        ]
    );
    let mkv = read(data.as_slice(), &Limits::default()).unwrap();
    let mut seen = 0;
    each_frame(
        data.as_slice(),
        &mkv,
        &[1, 2],
        None,
        &Limits::default(),
        |_| {
            seen += 1;
            Ok(if seen == 3 {
                ControlFlow::Break(())
            } else {
                ControlFlow::Continue(())
            })
        },
    )
    .unwrap();
    assert_eq!(seen, 3);
    assert!(
        all(&data, &[1], Some(10)).is_err(),
        "before the first cluster"
    );
}

#[test]
fn reads_a_block_groups_duration() {
    let info = master(ids::INFO, &[u(ids::TIMESTAMP_SCALE, 1_000_000)]);
    let block = el(ids::BLOCK, &[0x81, 0x00, 0x0A, 0x00, b'c', b'u', b'e']);
    let timed = master(ids::BLOCK_GROUP, &[block, u(ids::BLOCK_DURATION, 1500)]);
    let cluster = master(
        ids::CLUSTER,
        &[
            u(ids::CLUSTER_TIMESTAMP, 0),
            timed,
            simple(1, 20, 0x80, b"x"),
        ],
    );
    let data = [
        ebml_header(),
        master(ids::SEGMENT, &[info, tracks(), cluster]),
    ]
    .concat();
    let got = all(&data, &[1], None).unwrap();
    let durations: Vec<_> = got.iter().map(|f| (f.timestamp, f.duration)).collect();
    assert_eq!(durations, [(10, Some(1500)), (20, None)]);
}

#[test]
fn refuses_tracks_it_cant_copy() {
    let data = open_file();
    assert!(matches!(all(&data, &[3], None), Err(Error::Invalid { .. })));
    // Track 1 compressed with bzip2 (algorithm 1).
    let bzip2 = master(
        ids::CONTENT_ENCODINGS,
        &[master(
            ids::CONTENT_ENCODING,
            &[
                u(ids::CONTENT_ENCODING_SCOPE, 1),
                master(ids::CONTENT_COMPRESSION, &[u(ids::CONTENT_COMP_ALGO, 1)]),
            ],
        )],
    );
    let track = master(
        ids::TRACK_ENTRY,
        &[
            u(ids::TRACK_NUMBER, 1),
            u(ids::TRACK_TYPE, 1),
            text(ids::CODEC_ID, "V_AV1"),
            bzip2,
        ],
    );
    let info = master(ids::INFO, &[u(ids::TIMESTAMP_SCALE, 1_000_000)]);
    let cluster = master(
        ids::CLUSTER,
        &[u(ids::CLUSTER_TIMESTAMP, 0), simple(1, 0, 0x80, b"x")],
    );
    let data = [
        ebml_header(),
        master(
            ids::SEGMENT,
            &[info, master(ids::TRACKS, &[track]), cluster],
        ),
    ]
    .concat();
    let got = all(&data, &[1], None);
    assert!(matches!(got, Err(Error::Unsupported { .. })), "{got:?}");
}
