//! Drives the decoded picture buffer through every stream `tests/files/hevc/make.sh` made with
//! ffmpeg's libx265 and checks it against ffmpeg used as a black box: the pictures go out in the
//! order ffprobe puts the frames out (`NAME.order`), pictures ffmpeg skips (RASL pictures after
//! a random access, pictures before the first IRAP picture) are skipped, and every slice's
//! lists are as long as its active references and name stored references only.

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::panic,
    reason = "a test stops at the first surprise"
)]

use std::collections::HashMap;
use std::path::PathBuf;

use pieria_core::Limits;
use pieria_headers::hevc::{
    Dpb, MOST_SLOTS, NalHeader, Output, Picture, Pps, SliceHeader, SliceType, Sps, nal_header,
    parse_picture, parse_sequence, parse_slice_header, picture_ids, slice_pps_id,
};
use pieria_headers::nal::annex_b;

fn path(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/files/hevc")
        .join(name)
}

/// What a stream made the buffer do.
#[derive(Default)]
struct Decoded {
    /// The pictures put out, as their access units' indices in decoding order.
    order: Vec<usize>,
    /// Each picture decoded: its access unit's index, first slice and what beginning it gave.
    pictures: Vec<(usize, SliceHeader, Picture)>,
    /// Access units skipped.
    skipped: usize,
    /// List entries checked.
    entries: usize,
    /// Pictures made up by 8.3.3.
    generated: usize,
}

fn decode(name: &str) -> Decoded {
    let stream = std::fs::read(path(&format!("{name}.h265"))).unwrap();
    let limits = Limits::default();
    let (mut spss, mut ppss): (HashMap<u8, Sps>, HashMap<u8, Pps>) = Default::default();
    let mut dpb = Dpb::new();
    let mut d = Decoded::default();
    let mut owner = [usize::MAX; MOST_SLOTS];
    let mut units = 0;
    let mut open = false;
    let put_out = |out: &[Output], owner: &[usize], order: &mut Vec<usize>| {
        order.extend(out.iter().map(|o| owner[usize::from(o.slot)]));
    };
    for nal in annex_b(&stream) {
        let h = nal_header(nal).unwrap();
        match h.nal_unit_type {
            NalHeader::SPS => {
                let s = parse_sequence(nal, &limits).unwrap();
                spss.insert(s.sps_seq_parameter_set_id, s);
            }
            NalHeader::PPS => {
                let (_, sps_id) = picture_ids(nal).unwrap();
                let p = parse_picture(nal, &spss[&sps_id]).unwrap();
                ppss.insert(p.pps_pic_parameter_set_id, p);
            }
            NalHeader::EOS => {
                if open {
                    put_out(&dpb.end_picture().unwrap(), &owner, &mut d.order);
                    open = false;
                }
                dpb.end_of_sequence();
            }
            _ if h.is_slice() => {
                let pps = &ppss[&slice_pps_id(nal).unwrap()];
                let sps = &spss[&pps.pps_seq_parameter_set_id];
                let s = parse_slice_header(nal, sps, pps, None, &limits).unwrap();
                if s.first_slice_segment_in_pic {
                    if open {
                        put_out(&dpb.end_picture().unwrap(), &owner, &mut d.order);
                    }
                    let index = units;
                    units += 1;
                    let Some(picture) = dpb.begin_picture(sps, &s).unwrap() else {
                        open = false;
                        d.skipped += 1;
                        continue;
                    };
                    open = true;
                    put_out(&picture.output, &owner, &mut d.order);
                    owner[usize::from(picture.slot)] = index;
                    d.generated += picture.references.iter().filter(|r| r.generated).count();
                    d.pictures.push((index, s.clone(), picture));
                }
                if open {
                    check_lists(&dpb, &s, &mut d);
                }
            }
            _ => {}
        }
    }
    if open {
        put_out(&dpb.end_picture().unwrap(), &owner, &mut d.order);
    }
    put_out(&dpb.flush(), &owner, &mut d.order);
    d
}

/// Each list is as long as the slice's active references, and every entry names a stored
/// reference, long-term as the entry says; valid streams leave no entry missing.
fn check_lists(dpb: &Dpb, s: &SliceHeader, d: &mut Decoded) {
    let lists = dpb.lists(s).unwrap();
    let (_, _, picture) = d.pictures.last().unwrap();
    let active = |minus1: u8, used: bool| if used { usize::from(minus1) + 1 } else { 0 };
    let inter = s.slice_type != SliceType::I;
    assert_eq!(
        lists.l0.len(),
        active(s.num_ref_idx_l0_active_minus1, inter)
    );
    assert_eq!(
        lists.l1.len(),
        active(s.num_ref_idx_l1_active_minus1, s.slice_type == SliceType::B)
    );
    for entry in lists.l0.iter().chain(&lists.l1) {
        let entry = entry.unwrap();
        let r = picture
            .references
            .iter()
            .find(|r| r.slot == entry.slot)
            .unwrap();
        assert_eq!(r.long_term, entry.long_term);
        assert!(!r.generated);
        d.entries += 1;
    }
}

/// Checks a stream's output order against ffprobe's, giving what it decoded.
fn checked(name: &str) -> Decoded {
    let decoded = decode(name);
    let order: Vec<usize> = std::fs::read_to_string(path(&format!("{name}.order")))
        .unwrap()
        .split_whitespace()
        .map(|n| n.parse().unwrap())
        .collect();
    assert_eq!(decoded.order, order, "{name}: output order");
    for (_, _, p) in &decoded.pictures {
        let rps = &p.rps;
        let current = rps
            .st_curr_before
            .iter()
            .chain(&rps.st_curr_after)
            .chain(&rps.lt_curr);
        assert!(
            current.clone().all(Option::is_some),
            "{name}: a missing reference"
        );
    }
    decoded
}

#[test]
fn x265_streams_from_the_header_tests() {
    for name in ["slices", "main10", "sublayers", "sps-sets", "scaling"] {
        let d = checked(name);
        assert_eq!((d.skipped, d.generated), (0, 0), "{name}");
    }
}

#[test]
fn open_gops_keep_their_rasl_pictures_inside_a_stream() {
    let d = checked("open-gop");
    assert_eq!(d.skipped, 0);
    assert!(d.pictures.iter().any(|(_, s, _)| s.nal.is_rasl()));
    assert!(
        d.pictures
            .iter()
            .any(|(_, s, p)| s.nal.is_cra() && !p.no_rasl_output)
    );
    assert!(d.entries > 0);
}

#[test]
fn a_b_pyramid_of_seven_with_closed_gops() {
    let d = checked("pyramid");
    let most = d.pictures.iter().map(|(_, _, p)| p.references.len()).max();
    assert!(most.unwrap() >= 4);
    assert!(d.pictures.iter().filter(|(_, s, _)| s.nal.is_idr()).count() >= 2);
}

#[test]
fn a_random_access_at_a_cra_picture_skips_its_rasl_pictures() {
    // Cut at the CRA picture: its RASL pictures go, and 8.3.3 makes up the pictures before it
    // that it keeps for them.
    let cut = checked("cut");
    assert!(cut.skipped > 0);
    assert!(cut.pictures[0].2.no_rasl_output && cut.generated > 0);
    // Cut a few pictures before it: those go too.
    let mid = checked("mid");
    assert_eq!(mid.skipped, cut.skipped + 3);
}

#[test]
fn an_end_of_sequence_before_a_cra_picture_drops_what_waits() {
    // ffmpeg puts out every picture of open-gop but those still waiting when the CRA picture
    // after the end of sequence begins: H.265 has a CRA picture starting a sequence drop them.
    let whole = checked("open-gop");
    let eos = checked("eos");
    assert!(eos.order.len() < whole.order.len() + checked("cut").order.len());
}
