//! Makes interlaced H.264 test streams no encoder at hand writes: field pictures (PAFF), alone
//! or mixed with frames, from x264's streams. `fields OUT FRAMES TOP BOTTOM PATTERN [EDIT...]`
//! takes three encodes of one source with the same pictures in the same order: FRAMES at full
//! height, coded as possibly interlaced (its sequence parameter set is the output's), and TOP
//! and BOTTOM, CAVLC streams at half height of the source's top and bottom fields. Picture `i`
//! of the output is FRAMES' picture `i` where PATTERN's `i`-th letter (the pattern repeats) is
//! `F`, and TOP's and BOTTOM's pictures `i` as its top and bottom fields where it is `f`.
//!
//! Every slice header is written anew: frame numbers counted again, order counts 2d and 2d + 1
//! for the fields of the d-th frame from its IDR picture, the second field of an IDR frame
//! made a non-IDR I field, and each reference list spelled out by modifications so that every
//! index names the picture the encoder meant, or, in a field, that picture's field of the same
//! parity. The slice data is copied as it is: a CAVLC field's data means the same in a field,
//! but for the field scan of its coefficients, so the fields decode close to the source. The
//! edits:
//!
//! - `cross`: in the second field of each P frame, index 0 names the frame's first field
//!   instead, so fields predict from the other field of their own frame;
//! - `drop=N`: leaves out the second field of picture N, leaving its first field unpaired.

#![allow(
    clippy::indexing_slicing,
    clippy::unwrap_used,
    reason = "a tool make.sh runs on the files it has just made, which may stop at the first surprise"
)]

use pieria_core::Limits;
use pieria_headers::h264::{
    Dpb, ListModification, Pps, RefPicMarking, SliceHeader, SliceKind, Sps, parse_picture,
    parse_sequence, parse_slice_header,
};
use pieria_headers::nal::{annex_b, rbsp};

#[path = "../tests/synth/mod.rs"]
mod synth;

use synth::Writer;

type Failure = Box<dyn std::error::Error>;

/// A slice of a source picture, with the source pictures its lists name, by decoding order.
struct SourceSlice {
    nal: Vec<u8>,
    header: SliceHeader,
    lists: [Vec<usize>; 2],
}

/// A picture of a source stream.
struct SourcePicture {
    slices: Vec<SourceSlice>,
    /// Its frame's place in output order from its IDR picture.
    d: i32,
}

/// A source stream: its parameter sets and pictures.
struct Source {
    sps_nal: Vec<u8>,
    pps_nal: Vec<u8>,
    sps: Sps,
    pps: Pps,
    pictures: Vec<SourcePicture>,
}

/// Reads `path`'s parameter sets and pictures, with each slice's lists as the decoded picture
/// buffer builds them.
fn read(path: &str) -> Result<Source, Failure> {
    let data = std::fs::read(path)?;
    let limits = Limits::default();
    let units = annex_b(&data);
    let sps_nal = units
        .iter()
        .find(|u| u[0] & 0x1F == 7)
        .ok_or("no SPS")?
        .to_vec();
    let pps_nal = units
        .iter()
        .find(|u| u[0] & 0x1F == 8)
        .ok_or("no PPS")?
        .to_vec();
    let sps = parse_sequence(&sps_nal, &limits)?;
    let pps = parse_picture(&pps_nal, &sps, &limits)?;
    let mut sets = Vec::new();
    for u in units.iter().filter(|u| u[0] & 0x1F == 8) {
        sets.push(parse_picture(u, &sps, &limits)?);
    }
    let mut dpb = Dpb::new();
    let mut slot_picture = [usize::MAX; 17];
    let mut pictures: Vec<SourcePicture> = Vec::new();
    let mut idr_poc = 0;
    for unit in units.iter().filter(|u| matches!(u[0] & 0x1F, 1 | 5)) {
        let id = pieria_headers::h264::slice_pps_id(unit)?;
        let set = sets
            .iter()
            .find(|p| p.pic_parameter_set_id == id)
            .ok_or("no such PPS")?;
        let header = parse_slice_header(unit, &sps, set, &limits)?;
        if header.first_mb_in_slice == 0 {
            if !pictures.is_empty() {
                dpb.end_picture()?;
            }
            let picture = dpb.begin_picture(&sps, &header)?;
            slot_picture[usize::from(picture.slot)] = pictures.len();
            if header.idr {
                idr_poc = picture.order.picture();
            }
            pictures.push(SourcePicture {
                slices: Vec::new(),
                d: (picture.order.picture() - idr_poc) / 2,
            });
        }
        if matches!(
            &header.dec_ref_pic_marking,
            Some(RefPicMarking::Adaptive(_))
        ) {
            return Err("memory management operations aren't rewritten".into());
        }
        let lists = dpb
            .lists(&header)
            .map_err(|e| format!("picture {}: {e}", pictures.len()))?;
        let names = |list: &[Option<pieria_headers::h264::ListEntry>]| -> Vec<usize> {
            list.iter()
                .map(|e| slot_picture[usize::from(e.unwrap().slot)])
                .collect()
        };
        let lists = [names(&lists.l0), names(&lists.l1)];
        pictures
            .last_mut()
            .ok_or("no picture")?
            .slices
            .push(SourceSlice {
                nal: unit.to_vec(),
                header,
                lists,
            });
    }
    dpb.end_picture()?;
    Ok(Source {
        sps_nal,
        pps_nal,
        sps,
        pps,
        pictures,
    })
}

/// How an output picture is coded.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Coded {
    Frame,
    /// A field, bottom if true.
    Field(bool),
}

/// What the output knows of each frame it has written: its `frame_num`.
struct Out {
    sps: Sps,
    frame_nums: Vec<u32>,
    cross: bool,
    /// The frames marked as references, oldest first, as the sliding window keeps them.
    window: Vec<usize>,
}

impl Out {
    /// Marks frame `i` as a reference, by the sliding window, if it isn't already.
    fn mark(&mut self, i: usize) {
        if self.window.contains(&i) {
            return;
        }
        if self.window.len() >= usize::from(self.sps.max_num_ref_frames).max(1) {
            self.window.remove(0);
        }
        self.window.push(i);
    }
}

impl Out {
    /// `PicNum` of `coded` (a frame or field of output frame `j`) seen from a picture coded as
    /// `current` with `frame_num` `num` (8.2.4.1), and the largest.
    fn pic_num(&self, num: u32, current: Coded, j: usize, coded: Coded) -> (i64, i64) {
        let max = i64::from(self.sps.max_frame_num());
        let n = i64::from(self.frame_nums[j]);
        let wrap = if n > i64::from(num) { n - max } else { n };
        match (current, coded) {
            (Coded::Frame, _) => (wrap, max),
            (Coded::Field(c), Coded::Field(p)) => (2 * wrap + i64::from(c == p), 2 * max),
            (Coded::Field(_), Coded::Frame) => (2 * wrap + 1, 2 * max),
        }
    }

    /// The modifications making a list of `targets` for a picture coded as `current`.
    fn modifications(
        &self,
        num: u32,
        current: Coded,
        targets: &[(usize, Coded)],
    ) -> Vec<ListModification> {
        let (curr, max) = match current {
            Coded::Frame => (i64::from(num), i64::from(self.sps.max_frame_num())),
            Coded::Field(_) => (
                2 * i64::from(num) + 1,
                2 * i64::from(self.sps.max_frame_num()),
            ),
        };
        let mut pred = curr;
        let mut steps = Vec::new();
        for &(j, coded) in targets {
            let (n, _) = self.pic_num(num, current, j, coded);
            let no_wrap = if n < 0 { n + max } else { n };
            let diff = no_wrap - pred;
            steps.push(match diff {
                0 => ListModification::Subtract((max - 1) as u32),
                d if d < 0 => ListModification::Subtract((-d - 1) as u32),
                d => ListModification::Add((d - 1) as u32),
            });
            pred = no_wrap;
        }
        steps
    }
}

/// A slice header written for the output, from the source slice's.
struct Written<'a> {
    source: &'a SourceSlice,
    pps: &'a Pps,
    pps_id: u32,
    coded: Coded,
    frame_num: u32,
    idr: bool,
    poc_lsb: u32,
    lists: [Vec<ListModification>; 2],
}

/// Writes `steps` as a list's modifications.
fn modification_list(w: &mut Writer, steps: &[ListModification]) {
    w.u(1, 1);
    for s in steps {
        match *s {
            ListModification::Subtract(v) => w.ue(0).ue(v),
            ListModification::Add(v) => w.ue(1).ue(v),
            ListModification::LongTerm(v) => w.ue(2).ue(v),
        };
    }
    w.ue(3);
}

/// Writes one list's prediction weights.
fn weights(w: &mut Writer, entries: &[pieria_headers::h264::PredWeight]) {
    for e in entries {
        match e.luma {
            Some((wt, o)) => w.u(1, 1).se(i32::from(wt)).se(i32::from(o)),
            None => w.u(1, 0),
        };
        match e.chroma {
            Some(c) => {
                w.u(1, 1);
                for (wt, o) in c {
                    w.se(i32::from(wt)).se(i32::from(o));
                }
            }
            None => {
                w.u(1, 0);
            }
        }
    }
}

/// The slice NAL unit `x` describes: its header written anew, then the source's slice data.
fn slice_nal(sps: &Sps, x: &Written<'_>) -> Vec<u8> {
    let h = &x.source.header;
    let mut w = Writer::default();
    w.ue(h.first_mb_in_slice)
        .ue(u32::from(h.slice_type))
        .ue(x.pps_id);
    w.u(
        u32::from(sps.log2_max_frame_num_minus4) + 4,
        u64::from(x.frame_num),
    );
    if let Coded::Field(bottom) = x.coded {
        w.u(1, 1).u(1, u64::from(bottom));
    } else if !sps.frame_mbs_only {
        w.u(1, 0);
    }
    if x.idr {
        w.ue(u32::from(h.idr_pic_id));
    }
    let lsb_bits = match sps.pic_order_cnt {
        pieria_headers::h264::PicOrderCntType::Lsb {
            log2_max_pic_order_cnt_lsb_minus4,
        } => u32::from(log2_max_pic_order_cnt_lsb_minus4) + 4,
        _ => 0,
    };
    w.u(lsb_bits, u64::from(x.poc_lsb));
    if x.pps.bottom_field_pic_order_in_frame_present && x.coded == Coded::Frame {
        w.se(1);
    }
    if x.pps.redundant_pic_cnt_present {
        w.ue(0);
    }
    let kind = h.kind();
    if kind == SliceKind::B {
        w.u(1, u64::from(h.direct_spatial_mv_pred));
    }
    if matches!(kind, SliceKind::P | SliceKind::B) {
        w.u(1, 1).ue(u32::from(h.num_ref_idx_l0_active_minus1));
        if kind == SliceKind::B {
            w.ue(u32::from(h.num_ref_idx_l1_active_minus1));
        }
        modification_list(&mut w, &x.lists[0]);
        if kind == SliceKind::B {
            modification_list(&mut w, &x.lists[1]);
        }
    }
    if let Some(t) = &h.pred_weight_table {
        w.ue(u32::from(t.luma_log2_weight_denom));
        w.ue(u32::from(t.chroma_log2_weight_denom));
        weights(&mut w, &t.l0);
        if kind == SliceKind::B {
            weights(&mut w, &t.l1);
        }
    }
    if h.nal_ref_idc != 0 {
        match (&h.dec_ref_pic_marking, x.idr) {
            (
                Some(RefPicMarking::Idr {
                    no_output_of_prior_pics,
                    long_term_reference,
                }),
                true,
            ) => {
                w.u(1, u64::from(*no_output_of_prior_pics))
                    .u(1, u64::from(*long_term_reference));
            }
            _ => {
                w.u(1, 0);
            }
        }
    }
    if x.pps.entropy_coding_mode && kind != SliceKind::I {
        w.ue(u32::from(h.cabac_init_idc));
    }
    w.se(i32::from(h.slice_qp_delta));
    if x.pps.deblocking_filter_control_present {
        w.ue(u32::from(h.disable_deblocking_filter_idc));
        if h.disable_deblocking_filter_idc != 1 {
            w.se(i32::from(h.slice_alpha_c0_offset_div2));
            w.se(i32::from(h.slice_beta_offset_div2));
        }
    }
    let data = rbsp(&x.source.nal[1..]);
    let mut start = (h.header_bits - 8) as usize;
    if x.pps.entropy_coding_mode {
        while !w_aligned(&w) {
            w.u(1, 1);
        }
        start = start.div_ceil(8) * 8;
    }
    let end = last_one(&data);
    for i in start..end {
        w.u(1, u64::from(data[i / 8] >> (7 - i % 8) & 1));
    }
    let reference = h.nal_ref_idc;
    w.nal((reference << 5) | if x.idr { 5 } else { 1 }, true)
}

/// Whether the writer's bits are a whole number of bytes, counting the NAL header byte.
fn w_aligned(w: &Writer) -> bool {
    w.len().is_multiple_of(8)
}

/// The place of the RBSP's stop bit.
fn last_one(data: &[u8]) -> usize {
    let bits = data.len() * 8;
    (0..bits)
        .rev()
        .find(|&i| data[i / 8] >> (7 - i % 8) & 1 == 1)
        .unwrap_or(bits)
}

/// The picture parameter set `nal` given `id` instead of its own.
fn renumbered(nal: &[u8], id: u32) -> Vec<u8> {
    let data = rbsp(&nal[1..]);
    let mut at = 0;
    let mut read_ue = || {
        let zeros = (at..)
            .take_while(|&i| data[i / 8] >> (7 - i % 8) & 1 == 0)
            .count();
        let mut v = 1u32;
        for i in at + zeros + 1..at + 2 * zeros + 1 {
            v = v << 1 | u32::from(data[i / 8] >> (7 - i % 8) & 1);
        }
        at += 2 * zeros + 1;
        v - 1
    };
    let _ = read_ue();
    let sps_id = read_ue();
    let mut w = Writer::default();
    w.ue(id).ue(sps_id);
    for i in at..last_one(&data) {
        w.u(1, u64::from(data[i / 8] >> (7 - i % 8) & 1));
    }
    w.nal(nal[0], true)
}

fn main() -> Result<(), Failure> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [out_path, frames, top, bottom, pattern, edits @ ..] = args.as_slice() else {
        return Err("usage: fields OUT FRAMES TOP BOTTOM PATTERN [cross] [drop=N]".into());
    };
    let (f, t, b) = (read(frames)?, read(top)?, read(bottom)?);
    if f.sps.frame_mbs_only || !f.sps.direct_8x8_inference {
        return Err("FRAMES isn't coded as possibly interlaced".into());
    }
    if t.pps.entropy_coding_mode || t.pps_nal != b.pps_nal {
        return Err("TOP and BOTTOM must be CAVLC with the same picture parameter set".into());
    }
    let cross = edits.iter().any(|e| e == "cross");
    let drop: Option<usize> = edits
        .iter()
        .find_map(|e| e.strip_prefix("drop="))
        .map(str::parse)
        .transpose()?;
    let pattern: Vec<char> = pattern.chars().collect();
    let count = if pattern.contains(&'F') {
        f.pictures.len().min(t.pictures.len())
    } else {
        t.pictures.len()
    };
    let mut out = Out {
        sps: f.sps.clone(),
        frame_nums: Vec::new(),
        cross,
        window: Vec::new(),
    };
    let mut bytes = Vec::new();
    let mut put = |nal: &[u8]| {
        bytes.extend_from_slice(&[0, 0, 0, 1]);
        bytes.extend_from_slice(nal);
    };
    put(&f.sps_nal);
    put(&f.pps_nal);
    put(&renumbered(&t.pps_nal, 1));
    let mut frame_num = 0;
    for i in 0..count {
        let frame = pattern[i % pattern.len()] == 'F';
        let sources: Vec<(&SourcePicture, Coded)> = if frame {
            vec![(&f.pictures[i], Coded::Frame)]
        } else if drop == Some(i) {
            vec![(&t.pictures[i], Coded::Field(false))]
        } else {
            vec![
                (&t.pictures[i], Coded::Field(false)),
                (&b.pictures[i], Coded::Field(true)),
            ]
        };
        let first = &sources[0].0.slices[0].header;
        if first.idr {
            frame_num = 0;
            out.window.clear();
        }
        out.frame_nums.push(frame_num);
        for (n, &(picture, coded)) in sources.iter().enumerate() {
            if n == 1 && first.nal_ref_idc != 0 {
                // The first field is marked before the second is decoded.
                out.mark(i);
            }
            let pps = if frame { &f.pps } else { &t.pps };
            for s in &picture.slices {
                let lists = out.lists_for(i, n == 1, frame_num, coded, s);
                let lsb = 2 * picture.d + i32::from(n == 1);
                let written = Written {
                    source: s,
                    pps,
                    pps_id: u32::from(!frame),
                    coded,
                    frame_num,
                    idr: s.header.idr && n == 0,
                    poc_lsb: u32::try_from(lsb)?,
                    lists,
                };
                put(&slice_nal(&out.sps, &written));
            }
        }
        if first.nal_ref_idc != 0 {
            out.mark(i);
            frame_num = (frame_num + 1) % out.sps.max_frame_num();
        }
    }
    std::fs::write(out_path, bytes)?;
    // Every slice's lists must build: a modification naming a picture that isn't there fails.
    read(out_path).map_err(|e| format!("the stream written doesn't read back: {e}"))?;
    Ok(())
}

impl Out {
    /// The modifications of slice `s` of output frame `i` (its second field if `second`),
    /// coded as `coded` with `frame_num` `num`: each index names the frame the source meant,
    /// or its field of the same parity.
    fn lists_for(
        &self,
        i: usize,
        second: bool,
        num: u32,
        coded: Coded,
        s: &SourceSlice,
    ) -> [Vec<ListModification>; 2] {
        let mut targets: [Vec<(usize, Coded)>; 2] = s
            .lists
            .clone()
            .map(|l| l.into_iter().map(|j| (j, coded)).collect());
        if self.cross
            && second
            && s.header.kind() == SliceKind::P
            && let Some(t) = targets[0].first_mut()
        {
            *t = (i, Coded::Field(false));
        }
        // A frame the first field's marking pushed out stands for that first field.
        for t in targets.iter_mut().flatten() {
            if t.0 != i && !self.window.contains(&t.0) {
                *t = (i, Coded::Field(false));
            }
        }
        targets.map(|t| self.modifications(num, coded, &t))
    }
}
