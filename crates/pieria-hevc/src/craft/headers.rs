//! The crafted streams' parameter sets and slice segment headers (ITU-T H.265, 7.3.2 and
//! 7.3.6), written field by field.

use pieria_headers::nal::emulation_prevented;

use super::{Config, Writer};

/// NAL unit types (table 7-1).
const IDR_N_LP: u8 = 20;
const VPS: u8 = 32;
const SPS: u8 = 33;
const PPS: u8 = 34;

/// A NAL unit of `kind` holding `rbsp`.
pub(super) fn nal(kind: u8, rbsp: &[u8]) -> Vec<u8> {
    let mut out = vec![kind << 1, 1];
    out.extend_from_slice(&emulation_prevented(rbsp));
    out
}

/// `profile_tier_level( 1, 0 )`: Main, or Main 10 above 8 bits, at level 4.
pub(super) fn profile_tier_level(w: &mut Writer, bit_depth: u32) {
    let profile = if bit_depth > 8 { 2 } else { 1 };
    w.put(profile, 8); // general_profile_space, general_tier_flag, general_profile_idc
    w.put(0x6000_0000 >> (profile - 1) & 0x6000_0000 | 0x2000_0000, 32);
    w.put(0b1001, 4); // progressive, not interlaced, not packed, frames only
    w.put(0, 44);
    w.put(120, 8);
}

/// A video parameter set for `bit_depth`, with up to `buffered` pictures kept besides the one
/// being decoded and as many put out later than they are decoded as H.265 allows with them, 4
/// at most.
pub(super) fn video_parameter_set(bit_depth: u32, buffered: u64) -> Vec<u8> {
    let mut v = Writer::default();
    v.put(0, 4);
    v.put(0b11, 2);
    v.put(0, 6 + 3);
    v.flag(true);
    v.put(0xFFFF, 16);
    profile_tier_level(&mut v, bit_depth);
    v.flag(true);
    v.ue(buffered);
    v.ue(buffered.min(4));
    v.ue(0); // no latency limit
    v.put(0, 6);
    v.ue(0);
    v.put(0, 2); // no timing, no extension
    v.trailing();
    nal(VPS, &v.bytes)
}

/// The video, sequence and picture parameter sets of `c`'s stream.
pub(crate) fn parameter_sets(c: &Config) -> Vec<Vec<u8>> {
    vec![
        video_parameter_set(c.bit_depth, 0),
        nal(SPS, &sequence(c).bytes),
        nal(PPS, &picture(c).bytes),
    ]
}

fn sequence(c: &Config) -> Writer {
    let mut s = Writer::default();
    s.put(0, 4 + 3);
    s.flag(true);
    profile_tier_level(&mut s, c.bit_depth);
    s.ue(0);
    s.ue(1); // 4:2:0
    s.ue(c.size[0] as u64);
    s.ue(c.size[1] as u64);
    s.flag(false);
    s.ue(u64::from(c.bit_depth - 8));
    s.ue(u64::from(c.bit_depth - 8));
    s.ue(4);
    s.flag(true);
    for value in [0, 0, 0] {
        s.ue(value);
    }
    s.ue(0); // coding blocks from 8
    s.ue(u64::from(c.ctb_log2 - 3));
    s.ue(0); // transform blocks from 4
    s.ue(u64::from(c.ctb_log2.min(5) - 2));
    s.ue(0);
    s.ue(0); // no transform hierarchy beyond what sizes force
    s.flag(false); // no scaling lists
    s.flag(false); // no asymmetric partitions
    s.flag(c.sao);
    s.flag(c.pcm_every != 0);
    if c.pcm_every != 0 {
        // PCM samples two bits short of the bit depth for luma and three for chroma, in
        // coding blocks of 8 to 32.
        s.put(u64::from(c.bit_depth - 3), 4);
        s.put(u64::from(c.bit_depth - 4), 4);
        s.ue(0);
        s.ue(u64::from(c.ctb_log2.min(5) - 3));
        s.flag(c.pcm_loop_filter_disabled);
    }
    s.ue(0); // no short-term reference picture sets
    s.flag(false);
    s.flag(false);
    s.flag(true); // strong intra smoothing
    s.put(0, 2); // no VUI, no extension
    s.trailing();
    s
}

fn picture(c: &Config) -> Writer {
    let mut p = Writer::default();
    p.ue(0);
    p.ue(0);
    p.flag(c.dependent);
    p.flag(false);
    p.put(0, 3);
    p.flag(false); // no sign data hiding
    p.flag(false);
    p.ue(0);
    p.ue(0);
    p.se(4); // init_qp_minus26
    p.flag(c.constrained_intra);
    p.flag(false); // no transform skip
    p.flag(c.qp_delta_depth.is_some());
    if let Some(depth) = c.qp_delta_depth {
        p.ue(u64::from(depth));
    }
    p.se(2); // pps_cb_qp_offset
    p.se(-3); // pps_cr_qp_offset
    p.flag(false);
    p.put(0, 2); // no weighted prediction
    p.flag(false); // no transquant bypass
    let tiles = c.columns.len() > 1 || c.rows.len() > 1 || c.uniform.is_some();
    p.flag(tiles);
    p.flag(c.wavefront);
    if tiles {
        match c.uniform {
            Some([columns, rows]) => {
                p.ue(columns as u64 - 1);
                p.ue(rows as u64 - 1);
                p.flag(true);
            }
            None => {
                p.ue(c.columns.len() as u64 - 1);
                p.ue(c.rows.len() as u64 - 1);
                p.flag(false);
                for span in [&c.columns, &c.rows] {
                    for &n in &span[..span.len() - 1] {
                        p.ue(n as u64 - 1);
                    }
                }
            }
        }
        p.flag(c.across_tiles);
    }
    p.flag(true); // pps_loop_filter_across_slices_enabled_flag
    p.flag(true); // deblocking_filter_control_present_flag
    p.flag(true); // deblocking_filter_override_enabled_flag
    p.flag(!c.deblocking);
    if c.deblocking {
        p.se(1);
        p.se(-1);
    }
    p.flag(false);
    p.flag(false);
    p.ue(0);
    p.flag(false);
    p.flag(false);
    p.trailing();
    p
}

/// What a slice segment's header says besides what the stream's configuration fixes.
#[derive(Debug, Clone, Default)]
pub(super) struct Segment {
    /// `slice_segment_address`.
    pub(super) address: usize,
    pub(super) dependent: bool,
    /// `slice_sao_luma_flag` and `slice_sao_chroma_flag`.
    pub(super) sao: [bool; 2],
    pub(super) qp_delta: i64,
    /// `slice_deblocking_filter_disabled_flag`, with the offsets if it isn't, when the slice
    /// overrides the picture parameter set's.
    pub(super) deblocking: Option<(bool, [i64; 2])>,
    /// `slice_loop_filter_across_slices_enabled_flag`.
    pub(super) across_slices: bool,
}

/// The slice segment NAL unit of `segment`, whose data is `data`, with substreams starting
/// at the bytes `entries` of it.
pub(super) fn slice_segment(
    c: &Config,
    segment: &Segment,
    data: &[u8],
    entries: &[usize],
) -> Vec<u8> {
    let ctbs = c.size.map(|s| s.div_ceil(1 << c.ctb_log2));
    let mut h = Writer::default();
    h.flag(segment.address == 0);
    h.flag(false); // no_output_of_prior_pics_flag
    h.ue(0);
    if segment.address != 0 {
        if c.dependent {
            h.flag(segment.dependent);
        }
        let count = ctbs[0] * ctbs[1];
        h.put(
            segment.address as u64,
            usize::BITS - (count - 1).leading_zeros(),
        );
    }
    if !segment.dependent {
        h.ue(2); // an I slice
        if c.sao {
            h.flag(segment.sao[0]);
            h.flag(segment.sao[1]);
        }
        h.se(segment.qp_delta);
        h.flag(segment.deblocking.is_some());
        let mut filtered = c.deblocking;
        if let Some((off, [beta, tc])) = segment.deblocking {
            h.flag(off);
            filtered = !off;
            if !off {
                h.se(beta);
                h.se(tc);
            }
        }
        if (c.sao && segment.sao != [false; 2]) || filtered {
            h.flag(segment.across_slices);
        }
    }
    let tiles = c.columns.len() > 1 || c.rows.len() > 1 || c.uniform.is_some();
    // Entry points count the bytes of the data as the NAL unit stores it, emulation
    // prevention bytes included, so the data is written out first to find them.
    let stored = emulation_prevented(data);
    if tiles || c.wavefront {
        let at = |raw: usize| emulation_prevented(&data[..raw]).len();
        let sizes: Vec<usize> = entries
            .iter()
            .scan(0, |from, &e| {
                let size = at(e) - *from;
                *from = at(e);
                Some(size)
            })
            .collect();
        h.ue(sizes.len() as u64);
        if !sizes.is_empty() {
            h.ue(31);
            for size in sizes {
                h.put(size as u64 - 1, 32);
            }
        }
    }
    h.trailing();
    let mut out = vec![IDR_N_LP << 1, 1];
    out.extend_from_slice(&emulation_prevented(&h.bytes));
    out.extend_from_slice(&stored);
    out
}
