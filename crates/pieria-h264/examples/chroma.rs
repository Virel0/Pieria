//! Makes an H.264 test stream no encoder at hand writes: one whose Cb and Cr components are
//! scaled differently. `chroma OUT IN CB CR` copies IN, an Annex B stream of x264's with 8x8
//! transforms, writing its picture parameter sets anew (7.3.2.2) with `chroma_qp_index_offset`
//! CB, `second_chroma_qp_index_offset` CR, and a scaling matrix of its own whose eight lists all
//! differ, Cb's from Cr's too. Neither changes how the slice data parses, only how its levels
//! are scaled and its edges filtered, so the stream decodes, away from the source.

#![allow(
    clippy::indexing_slicing,
    clippy::unwrap_used,
    reason = "a tool make.sh runs on the files it has just made, which may stop at the first surprise"
)]

use pieria_core::Limits;
use pieria_headers::h264::{Pps, parse_picture, parse_sequence};
use pieria_headers::nal::annex_b;

#[path = "../tests/synth/mod.rs"]
mod synth;

use synth::Writer;

type Failure = Box<dyn std::error::Error>;

/// The values of list `i` in the order `scaling_list()` sends them: 4x4 lists 0 to 5 (intra Y,
/// Cb, Cr, then inter), 8x8 lists 6 and 7 (intra Y, inter Y). Each starts near the flat 16 and
/// rises by 1 every few places along the scan, at a pace of its own; all stay below 32, so the
/// levels of a stream coded for flat lists stay within the ranges a decoder keeps.
fn list(i: usize) -> Vec<u8> {
    // Its length, its first value, and how many places it keeps each value.
    let (len, first, every) = [
        (16, 16, 4),
        (16, 12, 2),
        (16, 20, 8),
        (16, 17, 4),
        (16, 10, 3),
        (16, 22, 5),
        (64, 16, 8),
        (64, 13, 6),
    ][i];
    (0..len).map(|j: u8| first + j / every).collect()
}

/// `scaling_list()` (7.3.2.1.1.1) sending `values`, none of them 0.
fn scaling_list(w: &mut Writer, values: &[u8]) {
    let mut last = 8i32;
    for &v in values {
        let delta = (i32::from(v) - last + 128).rem_euclid(256) - 128;
        w.se(delta);
        last = i32::from(v);
    }
}

/// `p` written anew (7.3.2.2) with the chroma QP offsets `cb` and `cr` and the scaling lists of
/// [`list`].
fn pps_nal(header: u8, p: &Pps, (cb, cr): (i8, i8)) -> Result<Vec<u8>, Failure> {
    if p.slice_groups.is_some() || !p.transform_8x8_mode {
        return Err("IN must have one slice group and 8x8 transforms".into());
    }
    let mut w = Writer::default();
    w.ue(p.pic_parameter_set_id.into())
        .ue(p.seq_parameter_set_id.into())
        .u(1, p.entropy_coding_mode.into())
        .u(1, p.bottom_field_pic_order_in_frame_present.into())
        .ue(0)
        .ue(p.num_ref_idx_l0_default_active_minus1.into())
        .ue(p.num_ref_idx_l1_default_active_minus1.into())
        .u(1, p.weighted_pred.into())
        .u(2, p.weighted_bipred_idc.into())
        .se(p.pic_init_qp_minus26.into())
        .se(p.pic_init_qs_minus26.into())
        .se(cb.into())
        .u(1, p.deblocking_filter_control_present.into())
        .u(1, p.constrained_intra_pred.into())
        .u(1, p.redundant_pic_cnt_present.into())
        .u(1, 1)
        .u(1, 1);
    for i in 0..8 {
        w.u(1, 1);
        scaling_list(&mut w, &list(i));
    }
    w.se(cr.into());
    Ok(w.nal(header, true))
}

fn main() -> Result<(), Failure> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [out_path, in_path, cb, cr] = args.as_slice() else {
        return Err("usage: chroma OUT IN CB CR".into());
    };
    let offsets: (i8, i8) = (cb.parse()?, cr.parse()?);
    let data = std::fs::read(in_path)?;
    let limits = Limits::default();
    let units = annex_b(&data);
    let sps_nal = units.iter().find(|u| u[0] & 0x1F == 7).ok_or("no SPS")?;
    let sps = parse_sequence(sps_nal, &limits)?;
    let mut bytes = Vec::new();
    for unit in &units {
        let nal = if unit[0] & 0x1F == 8 {
            let pps = parse_picture(unit, &sps, &limits)?;
            let nal = pps_nal(unit[0], &pps, offsets)?;
            // Read back, to check the writing against the reader.
            let read = parse_picture(&nal, &sps, &limits)?;
            let lists = read.scaling.ok_or("no scaling matrix read back")?.lists;
            let both = (
                read.chroma_qp_index_offset,
                read.second_chroma_qp_index_offset,
            );
            if both != offsets || lists.list_4x4[1] == lists.list_4x4[2] {
                return Err("the picture parameter set reads back otherwise".into());
            }
            nal
        } else {
            unit.to_vec()
        };
        bytes.extend_from_slice(&[0, 0, 0, 1]);
        bytes.extend_from_slice(&nal);
    }
    std::fs::write(out_path, bytes)?;
    Ok(())
}
