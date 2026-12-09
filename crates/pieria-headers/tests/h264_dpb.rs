//! Drives the decoded picture buffer through every stream `tests/files/h264/make.sh` made with
//! ffmpeg's libx264 and checks it against ffmpeg used as a black box: the pictures go out in the
//! order ffprobe puts the frames out (`NAME.order`), the references stored as each picture
//! begins are those ffmpeg's decoder had stored (`NAME.refs`), and each slice's lists are as long
//! as its active references and name stored references only, decoded ones but where pictures
//! were lost.

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::panic,
    reason = "a test stops at the first surprise"
)]

use std::collections::{BTreeSet, HashMap};
use std::path::PathBuf;

use pieria_core::Limits;
use pieria_headers::h264::{
    Dpb, ListEntry, MOST_SLOTS, Marking, Output, Picture, Pps, Reference, SliceHeader, SliceKind,
    Sps, Structure, parse_picture, parse_sequence, parse_slice_header, picture_ids, slice_pps_id,
};
use pieria_headers::nal::annex_b;

fn read_file(name: &str) -> String {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/files/h264")
        .join(name);
    std::fs::read_to_string(path).unwrap()
}

/// Each slice of a stream in decoding order, with its sequence parameter set.
fn slices(name: &str) -> Vec<(SliceHeader, Sps)> {
    let path =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(format!("tests/files/h264/{name}.h264"));
    let stream = std::fs::read(path).unwrap();
    let limits = Limits::default();
    let (mut spss, mut ppss): (HashMap<u8, Sps>, HashMap<u8, Pps>) = Default::default();
    let mut slices = Vec::new();
    for nal in annex_b(&stream) {
        match nal[0] & 0x1F {
            7 => {
                let s = parse_sequence(nal, &limits).unwrap();
                spss.insert(s.seq_parameter_set_id, s);
            }
            8 => {
                let (_, sps_id) = picture_ids(nal).unwrap();
                let p = parse_picture(nal, &spss[&sps_id], &limits).unwrap();
                ppss.insert(p.pic_parameter_set_id, p);
            }
            1 | 5 => {
                let pps = &ppss[&slice_pps_id(nal).unwrap()];
                let sps = &spss[&pps.seq_parameter_set_id];
                slices.push((
                    parse_slice_header(nal, sps, pps, &limits).unwrap(),
                    sps.clone(),
                ));
            }
            other => panic!("{name}: an unexpected NAL unit type {other}"),
        }
    }
    slices
}

/// What a stream made the buffer do.
#[derive(Default)]
struct Decoded {
    /// The pictures put out, as their indices in decoding order.
    order: Vec<usize>,
    /// Each picture's first slice and what beginning it gave.
    pictures: Vec<(SliceHeader, Picture)>,
    /// List entries checked.
    entries: usize,
    /// List entries naming frames inferred for a gap.
    inferred: usize,
    /// Slices whose lists were refused.
    refused: usize,
}

fn decode(name: &str) -> Decoded {
    let mut dpb = Dpb::new();
    let mut decoded = Decoded::default();
    // The picture in each slot, as its index in decoding order.
    let mut owner = [usize::MAX; MOST_SLOTS];
    let put_out = |out: &[Output], owner: &[usize], order: &mut Vec<usize>| {
        order.extend(out.iter().map(|o| owner[usize::from(o.slot)]));
    };
    for (slice, sps) in slices(name) {
        if slice.first_mb_in_slice == 0 {
            if !decoded.pictures.is_empty() {
                put_out(&dpb.end_picture().unwrap(), &owner, &mut decoded.order);
            }
            let picture = dpb.begin_picture(&sps, &slice).unwrap();
            put_out(&picture.output, &owner, &mut decoded.order);
            owner[usize::from(picture.slot)] = decoded.pictures.len();
            decoded.pictures.push((slice.clone(), picture));
        }
        let Ok(lists) = dpb.lists(&slice) else {
            decoded.refused += 1;
            continue;
        };
        let (_, picture) = decoded.pictures.last().unwrap();
        let active = |minus1: u8, used: bool| if used { usize::from(minus1) + 1 } else { 0 };
        let kind = slice.kind();
        let p_or_b = matches!(kind, SliceKind::P | SliceKind::B);
        assert_eq!(
            lists.l0.len(),
            active(slice.num_ref_idx_l0_active_minus1, p_or_b)
        );
        assert_eq!(
            lists.l1.len(),
            active(slice.num_ref_idx_l1_active_minus1, kind == SliceKind::B)
        );
        for entry in lists.l0.iter().chain(&lists.l1) {
            let entry = entry.unwrap_or_else(|| panic!("{name}: a missing reference"));
            let reference = stored(&picture.references, entry);
            let reference = reference.unwrap_or_else(|| panic!("{name}: {entry:?}"));
            decoded.inferred += usize::from(reference.non_existing);
            decoded.entries += 1;
        }
    }
    put_out(&dpb.end_picture().unwrap(), &owner, &mut decoded.order);
    put_out(&dpb.flush(), &owner, &mut decoded.order);
    decoded
}

/// The stored reference a list entry names, if it is marked as the entry says.
fn stored(references: &[Reference], entry: ListEntry) -> Option<&Reference> {
    let want = |m: Option<Marking>| match m {
        Some(Marking::LongTerm(_)) => entry.long_term,
        Some(Marking::ShortTerm) => !entry.long_term,
        None => false,
    };
    references.iter().find(|r| {
        r.slot == entry.slot
            && match entry.structure {
                Structure::Frame => want(r.top) && want(r.bottom),
                Structure::Top => want(r.top),
                Structure::Bottom => want(r.bottom),
            }
    })
}

/// The references stored as each picture began, as ffmpeg's `NAME.refs` lists them: short-term
/// and long-term (frame number, order count) pairs.
type Sets = (BTreeSet<(u32, i32)>, BTreeSet<(u32, i32)>);

fn ffmpeg_sets(name: &str) -> Vec<Sets> {
    read_file(&format!("{name}.refs"))
        .lines()
        .map(|line| {
            let mut sets = Sets::default();
            let mut long = false;
            for word in line.split(' ').skip(1) {
                match word.split_once(':') {
                    _ if word == "short" => long = false,
                    _ if word == "long" => long = true,
                    Some((n, poc)) => {
                        let set = if long { &mut sets.1 } else { &mut sets.0 };
                        set.insert((n.parse().unwrap(), poc.parse().unwrap()));
                    }
                    None => panic!("{name}: {line}"),
                }
            }
            sets
        })
        .collect()
}

/// Ours, with order counts moved by `offset`.
fn our_sets(references: &[Reference], offset: i32) -> Sets {
    let mut sets = Sets::default();
    for r in references {
        let set = match (r.top, r.bottom) {
            (Some(Marking::LongTerm(_)), _) | (_, Some(Marking::LongTerm(_))) => &mut sets.1,
            _ => &mut sets.0,
        };
        set.insert((r.frame_num, r.order.picture() + offset));
    }
    sets
}

/// Checks a stream against ffmpeg, giving what it decoded.
fn checked(name: &str) -> Decoded {
    let decoded = decode(name);
    let order: Vec<usize> = read_file(&format!("{name}.order"))
        .split_whitespace()
        .map(|n| n.parse().unwrap())
        .collect();
    assert_eq!(decoded.order, order, "{name}: output order");
    let sets = ffmpeg_sets(name);
    assert_eq!(sets.len(), decoded.pictures.len(), "{name}: pictures");
    // ffmpeg's order counts are ours plus a constant: the first stored reference's tells it.
    let offset = sets
        .iter()
        .zip(&decoded.pictures)
        .find_map(|(theirs, (_, ours))| {
            Some(theirs.0.first()?.1 - our_sets(&ours.references, 0).0.first()?.1)
        })
        .unwrap();
    if name != "gaps" {
        assert_eq!((decoded.inferred, decoded.refused), (0, 0), "{name}");
    }
    for (i, (theirs, (_, ours))) in sets.iter().zip(&decoded.pictures).enumerate() {
        assert_eq!(
            &our_sets(&ours.references, offset),
            theirs,
            "{name}: picture {i}"
        );
    }
    decoded
}

fn non_existing(decoded: &Decoded) -> usize {
    let mut frames = BTreeSet::new();
    for (_, p) in &decoded.pictures {
        frames.extend(
            p.references
                .iter()
                .filter(|r| r.non_existing)
                .map(|r| r.frame_num),
        );
    }
    frames.len()
}

#[test]
fn x264_streams_from_the_header_tests() {
    for name in [
        "baseline",
        "main",
        "high",
        "high444",
        "defaults-a",
        "defaults-b",
        "mbaff",
    ] {
        checked(name);
    }
}

#[test]
fn b_pyramids_with_an_idr_picture_and_an_open_gop() {
    // Asked for: three B-frames as a pyramid, four or three references, an I picture every 9
    // frames: IDR, or not in the open GOP, where the B-frames before it refer back past it.
    let pyramid = checked("pyramid");
    let idrs = pyramid.pictures.iter().filter(|(s, _)| s.idr).count();
    assert_eq!(idrs, 2);
    let open = checked("open-gop");
    let idrs = open.pictures.iter().filter(|(s, _)| s.idr).count();
    assert_eq!(idrs, 1);
    for decoded in [&pyramid, &open] {
        assert!(decoded.entries > 0);
        assert!(
            decoded
                .pictures
                .iter()
                .any(|(s, _)| s.kind() == SliceKind::B && s.nal_ref_idc != 0)
        );
    }
}

#[test]
fn five_references_with_weighted_duplicates() {
    let refs = checked("refs");
    let most = refs.pictures.iter().map(|(_, p)| p.references.len()).max();
    assert_eq!(most, Some(5));
    assert!(
        refs.pictures
            .iter()
            .any(|(s, _)| !s.modifications_l0.is_empty()),
        "x264 reorders the duplicated references"
    );
}

#[test]
fn mbaff_frames_with_a_b_pyramid() {
    let interlaced = checked("interlaced");
    assert!(
        interlaced
            .pictures
            .iter()
            .all(|(_, p)| p.structure == Structure::Frame)
    );
}

#[test]
fn dropped_pictures_leave_frames_inferred_for_the_gap() {
    // Pictures 4 to 6 of `refs` dropped: frame numbers 4 to 6 are inferred, and ffmpeg's set
    // holds them too, with the order counts type 2 gives them.
    let gaps = checked("gaps");
    assert_eq!(non_existing(&gaps), 3);
    // The five pictures after it each name an inferred frame in their list modifications
    // (x264's duplicates for weighted prediction), which H.264 forbids: their lists are refused.
    assert_eq!((gaps.refused, gaps.inferred), (5, 0));
}
