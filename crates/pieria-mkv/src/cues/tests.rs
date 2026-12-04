use super::*;
use crate::testing::{master, uint as u};

fn point(time: u64, positions: &[(u64, u64, Option<u64>)]) -> Vec<u8> {
    let mut children = vec![u(ids::CUE_TIME, time)];
    for &(track, cluster, relative) in positions {
        let mut p = vec![
            u(ids::CUE_TRACK, track),
            u(ids::CUE_CLUSTER_POSITION, cluster),
        ];
        if let Some(r) = relative {
            p.push(u(ids::CUE_RELATIVE_POSITION, r));
        }
        children.push(master(ids::CUE_TRACK_POSITIONS, &p));
    }
    master(ids::CUE_POINT, &children)
}

#[test]
fn reads_one_point_per_track_position_with_clusters_placed_in_the_file() {
    let body = [
        point(0, &[(1, 100, Some(5)), (2, 100, None)]),
        point(2000, &[(1, 900, None)]),
    ]
    .concat();
    let points = parse(&body, 0, 40, &Limits::default()).unwrap();
    assert_eq!(
        points,
        vec![
            CuePoint {
                time: 0,
                track: 1,
                cluster_at: 140,
                relative_position: Some(5)
            },
            CuePoint {
                time: 0,
                track: 2,
                cluster_at: 140,
                relative_position: None
            },
            CuePoint {
                time: 2000,
                track: 1,
                cluster_at: 940,
                relative_position: None
            },
        ]
    );
}

#[test]
fn refuses_cues_missing_what_they_need_and_keeps_to_the_limit() {
    let no_time = master(
        ids::CUE_POINT,
        &[master(
            ids::CUE_TRACK_POSITIONS,
            &[u(ids::CUE_TRACK, 1), u(ids::CUE_CLUSTER_POSITION, 0)],
        )],
    );
    assert!(parse(&no_time, 0, 0, &Limits::default()).is_err());
    let no_cluster = master(
        ids::CUE_POINT,
        &[
            u(ids::CUE_TIME, 0),
            master(ids::CUE_TRACK_POSITIONS, &[u(ids::CUE_TRACK, 1)]),
        ],
    );
    assert!(parse(&no_cluster, 0, 0, &Limits::default()).is_err());
    let far = point(0, &[(1, u64::MAX, None)]);
    assert!(
        parse(&far, 0, 1, &Limits::default()).is_err(),
        "a position past any file"
    );
    let many = [
        point(0, &[(1, 0, None)]),
        point(1, &[(1, 0, None)]),
        point(2, &[(1, 0, None)]),
    ]
    .concat();
    let two = Limits {
        max_elements: 2,
        ..Limits::default()
    };
    assert!(matches!(
        parse(&many, 0, 0, &two),
        Err(Error::TooLarge { .. })
    ));
}
