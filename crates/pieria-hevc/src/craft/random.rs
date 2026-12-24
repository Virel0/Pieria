//! Random streams of I, P and B pictures: parameter sets and slice segment headers drawn from
//! what the Main and Main 10 profiles allow, and slice data the decoder's parser writes
//! ([`Picker`](super::picker::Picker)). They reach what no encoder at hand writes in inter
//! pictures: long-term reference pictures, four prediction blocks in an inter coding unit,
//! parallel merge levels, tiles, wavefronts and dependent slice segments, each with the rest.
//!
//! They keep clear of what ffmpeg's decoder was seen to filter otherwise than H.265 says
//! (`docs/observations/hevc-ffmpeg-loop-filters.md`), but for constrained intra prediction, so
//! most of them can have ffmpeg's output as their reference.

use pieria_headers::nal::emulation_prevented;

use super::headers::{nal, profile_tier_level, video_parameter_set};
use super::{Random, Writer};

mod pictures;
mod tests;

const SPS: u8 = 33;
const PPS: u8 = 34;

/// PCM's bit depths for luma and chroma, the base-2 logarithms of its smallest and largest
/// coding blocks, and whether the loop filters leave it alone.
type Pcm = ([u32; 2], [u32; 2], bool);

/// What a stream is made of: the fields its parameter sets send, and choices its pictures
/// share.
#[derive(Debug, Clone)]
pub(super) struct Mix {
    pub(super) size: [usize; 2],
    pub(super) bit_depth: u32,
    pub(super) min_cb_log2: u32,
    pub(super) ctb_log2: u32,
    pub(super) min_tb_log2: u32,
    pub(super) max_tb_log2: u32,
    /// `max_transform_hierarchy_depth_inter` and `_intra`.
    pub(super) depths: [u64; 2],
    /// Whether scaling lists are on, sent with the sequence and sent with the picture.
    pub(super) scaling: [bool; 3],
    pub(super) amp: bool,
    pub(super) sao: bool,
    pub(super) pcm: Option<Pcm>,
    pub(super) temporal_vectors: bool,
    pub(super) strong_smoothing: bool,
    pub(super) long_term: bool,
    /// The conformance window's offsets.
    pub(super) crop: Option<[u64; 4]>,
    pub(super) dependent: bool,
    pub(super) sign_hiding: bool,
    pub(super) cabac_init: bool,
    pub(super) constrained_intra: bool,
    pub(super) transform_skip: bool,
    /// `diff_cu_qp_delta_depth`, if coding units change the quantization parameter.
    pub(super) qp_delta_depth: Option<u64>,
    pub(super) chroma_offsets: [i64; 2],
    pub(super) slice_chroma_offsets: bool,
    /// Explicit weights in P slices and in B slices.
    pub(super) weighted: [bool; 2],
    pub(super) lossless: bool,
    /// Tile column widths and row heights in coding tree blocks: one of each for no tiles.
    pub(super) tiles: [Vec<usize>; 2],
    pub(super) wavefront: bool,
    /// Whether the loop filters cross tiles, and may cross slices.
    pub(super) across: [bool; 2],
    pub(super) deblocking_override: bool,
    /// The picture parameter set's deblocking offsets, or none for no deblocking.
    pub(super) deblocking: Option<[i64; 2]>,
    pub(super) list_changes: bool,
    /// `Log2ParMrgLevel`.
    pub(super) merge_level: u32,
    /// Whether the first picture is all PCM blocks of 8x8 with the pattern that takes luma's
    /// filters furthest ([`Picker::steep`](super::picker::Picker::steep)).
    pub(super) steep: bool,
}

/// `n` coding tree blocks in up to four spans.
fn spans(r: &mut Random, n: usize) -> Vec<usize> {
    let count = 1 + r.below(n.min(4) as u64) as usize;
    let mut out = vec![1; count];
    for _ in count..n {
        out[r.below(count as u64) as usize] += 1;
    }
    out
}

/// A number from `least` to `most`.
fn between(r: &mut Random, least: u32, most: u32) -> u32 {
    least + r.below(u64::from(most - least + 1)) as u32
}

/// A number from −6 to 6, as many offsets take.
fn offset(r: &mut Random) -> i64 {
    r.below(13) as i64 - 6
}

impl Mix {
    /// A mix drawn from `r`, with pictures of up to `most` luma samples each way.
    pub(super) fn new(r: &mut Random, most: usize) -> Self {
        let ctb_log2 = between(r, 4, 6);
        let min_cb_log2 = between(r, 3, ctb_log2.min(4));
        let min_tb_log2 = between(r, 2, min_cb_log2 - 1);
        let max_tb_log2 = between(r, min_tb_log2, ctb_log2.min(5));
        let bit_depth = if r.one_in(2) { 8 } else { 10 };
        let unit = 1usize << min_cb_log2;
        let size = [0; 2].map(|_| unit * (1 + r.below((most / unit) as u64) as usize));
        // The offset filter at the corners of 16x16 blocks, and beside samples the filters
        // leave alone, is where ffmpeg departs from H.265.
        let sao = ctb_log2 != 4 && !r.one_in(3);
        let pcm = r.one_in(3).then(|| {
            let least = between(r, min_cb_log2, ctb_log2.min(5));
            let depths = [0; 2].map(|_| between(r, 1, bit_depth));
            let blocks = [least, between(r, least, ctb_log2.min(5))];
            (depths, blocks, !sao && r.one_in(2))
        });
        let scaling = r.one_in(3);
        let depth = u64::from(ctb_log2 - min_tb_log2) + 1;
        let mut mix = Self {
            size,
            bit_depth,
            min_cb_log2,
            ctb_log2,
            min_tb_log2,
            max_tb_log2,
            depths: [r.below(depth), r.below(depth)],
            scaling: [scaling, scaling && r.one_in(2), scaling && r.one_in(2)],
            amp: r.one_in(2),
            sao,
            pcm,
            temporal_vectors: !r.one_in(4),
            strong_smoothing: r.one_in(2),
            long_term: r.one_in(2),
            crop: r.one_in(4).then(|| [0; 4].map(|_| r.below(4))),
            dependent: r.one_in(2),
            sign_hiding: r.one_in(2),
            cabac_init: r.one_in(2),
            constrained_intra: r.one_in(3),
            transform_skip: r.one_in(2),
            qp_delta_depth: (!r.one_in(3)).then(|| r.below(u64::from(ctb_log2 - min_cb_log2) + 1)),
            chroma_offsets: [offset(r), offset(r)],
            slice_chroma_offsets: r.one_in(2),
            weighted: [r.one_in(3), r.one_in(3)],
            lossless: !sao && r.one_in(3),
            tiles: [vec![], vec![]],
            wavefront: false,
            across: [r.one_in(2), r.one_in(2)],
            deblocking_override: r.one_in(2),
            deblocking: (!r.one_in(5)).then(|| [offset(r), offset(r)]),
            list_changes: r.one_in(2),
            merge_level: between(r, 2, ctb_log2),
            steep: false,
        };
        let ctbs = mix.ctbs();
        mix.tiles = ctbs.map(|n| vec![n]);
        match r.below(4) {
            0 => mix.tiles = ctbs.map(|n| spans(r, n)),
            1 => mix.wavefront = true,
            _ => {}
        }
        mix
    }

    /// The pictures' size in coding tree blocks.
    pub(super) fn ctbs(&self) -> [usize; 2] {
        self.size.map(|s| s.div_ceil(1 << self.ctb_log2))
    }

    /// Whether pictures have more than one tile.
    fn tiled(&self) -> bool {
        self.tiles.iter().any(|t| t.len() > 1)
    }

    /// The video, sequence and picture parameter sets.
    fn parameter_sets(&self, r: &mut Random) -> Vec<Vec<u8>> {
        vec![
            video_parameter_set(self.bit_depth, 12),
            nal(SPS, &self.sequence(r).bytes),
            nal(PPS, &self.picture(r).bytes),
        ]
    }

    fn sequence(&self, r: &mut Random) -> Writer {
        let mut s = Writer::default();
        s.put(0, 4 + 3);
        s.flag(true);
        profile_tier_level(&mut s, self.bit_depth);
        s.ue(0);
        s.ue(1); // 4:2:0
        s.ue(self.size[0] as u64);
        s.ue(self.size[1] as u64);
        s.flag(self.crop.is_some());
        for v in self.crop.into_iter().flatten() {
            s.ue(v);
        }
        s.ue(u64::from(self.bit_depth - 8));
        s.ue(u64::from(self.bit_depth - 8));
        s.ue(4); // order counts sent in 8 bits
        s.flag(true);
        s.ue(12); // pictures buffered, less one
        s.ue(4); // reordered
        s.ue(0);
        s.ue(u64::from(self.min_cb_log2 - 3));
        s.ue(u64::from(self.ctb_log2 - self.min_cb_log2));
        s.ue(u64::from(self.min_tb_log2 - 2));
        s.ue(u64::from(self.max_tb_log2 - self.min_tb_log2));
        s.ue(self.depths[0]);
        s.ue(self.depths[1]);
        let [on, sent, _] = self.scaling;
        s.flag(on);
        if on {
            s.flag(sent);
            if sent {
                scaling_list_data(&mut s, r);
            }
        }
        s.flag(self.amp);
        s.flag(self.sao);
        s.flag(self.pcm.is_some());
        if let Some((depths, [least, most], unfiltered)) = self.pcm {
            for d in depths {
                s.put(u64::from(d - 1), 4);
            }
            s.ue(u64::from(least - 3));
            s.ue(u64::from(most - least));
            s.flag(unfiltered);
        }
        s.ue(0); // no short-term reference picture sets
        s.flag(self.long_term);
        if self.long_term {
            s.ue(0); // none in the sequence parameter set
        }
        s.flag(self.temporal_vectors);
        s.flag(self.strong_smoothing);
        s.put(0, 2); // no VUI, no extension
        s.trailing();
        s
    }

    fn picture(&self, r: &mut Random) -> Writer {
        let mut p = Writer::default();
        p.ue(0);
        p.ue(0);
        p.flag(self.dependent);
        p.flag(false);
        p.put(0, 3);
        p.flag(self.sign_hiding);
        p.flag(self.cabac_init);
        p.ue(0); // one entry in each list unless the slice says otherwise, which each does
        p.ue(0);
        p.se(0);
        p.flag(self.constrained_intra);
        p.flag(self.transform_skip);
        p.flag(self.qp_delta_depth.is_some());
        if let Some(depth) = self.qp_delta_depth {
            p.ue(depth);
        }
        p.se(self.chroma_offsets[0]);
        p.se(self.chroma_offsets[1]);
        p.flag(self.slice_chroma_offsets);
        p.flag(self.weighted[0]);
        p.flag(self.weighted[1]);
        p.flag(self.lossless);
        p.flag(self.tiled());
        p.flag(self.wavefront);
        if self.tiled() {
            for spans in &self.tiles {
                p.ue(spans.len() as u64 - 1);
            }
            p.flag(false); // not evenly spaced
            for spans in &self.tiles {
                for &n in &spans[..spans.len() - 1] {
                    p.ue(n as u64 - 1);
                }
            }
            p.flag(self.across[0]);
        }
        p.flag(self.across[1]);
        p.flag(true); // deblocking_filter_control_present_flag
        p.flag(self.deblocking_override);
        p.flag(self.deblocking.is_none());
        for v in self.deblocking.into_iter().flatten() {
            p.se(v);
        }
        p.flag(self.scaling[2]);
        if self.scaling[2] {
            scaling_list_data(&mut p, r);
        }
        p.flag(self.list_changes);
        p.ue(u64::from(self.merge_level - 2));
        p.put(0, 2); // no slice header extension, no extension
        p.trailing();
        p
    }
}

/// `scaling_list_data( )` (7.3.4): each list sent, copied from another or left at its default.
fn scaling_list_data(w: &mut Writer, r: &mut Random) {
    for size in 0..4 {
        let step = if size == 3 { 3 } else { 1 };
        for matrix in (0..6).step_by(step) {
            let sent = r.one_in(2);
            w.flag(sent);
            if !sent {
                w.ue(r.below((matrix / step) as u64 + 1));
                continue;
            }
            let mut last = 8;
            if size > 1 {
                last = 1 + r.below(90) as i64;
                w.se(last - 8);
            }
            for _ in 0..if size == 0 { 16 } else { 64 } {
                let value = 1 + r.below(90) as i64;
                w.se(value - last);
                last = value;
            }
        }
    }
}

/// The stream made from `seed`, as an Annex B byte stream, with pictures of up to `most` luma
/// samples each way, and the frames it decodes to; `set` changes the mix drawn for it first.
pub(super) fn stream(
    seed: u64,
    most: usize,
    set: impl FnOnce(&mut Mix),
) -> (Vec<u8>, Vec<Vec<u8>>) {
    let mut r = Random((seed + 1).wrapping_mul(0x9E37_79B9_7F4A_7C15));
    for _ in 0..8 {
        r.next();
    }
    let mut mix = Mix::new(&mut r, most);
    set(&mut mix);
    let mut units = mix.parameter_sets(&mut r);
    let frames = pictures::write(&mix, &mut r, &mut units);
    let mut out = Vec::new();
    for unit in units {
        out.extend_from_slice(&[0, 0, 0, 1]);
        out.extend_from_slice(&unit);
    }
    (out, frames)
}

impl Mix {
    /// One tile a picture, with or without wavefronts.
    fn untiled(&mut self, wavefront: bool) {
        self.tiles = self.ctbs().map(|n| vec![n]);
        self.wavefront = wavefront;
    }
}

/// The random streams committed for the integration tests, by file name, each for something
/// no other stream at hand holds.
pub(super) fn committed() -> Vec<(&'static str, Vec<u8>)> {
    let plain = |m: &mut Mix| (m.crop, m.constrained_intra) = (None, false);
    vec![
        (
            "random-long-term",
            stream(130, 64, |m| {
                plain(m);
                m.long_term = true;
            })
            .0,
        ),
        (
            // Four prediction blocks take a smallest coding block above 8x8.
            "random-quarters",
            stream(100, 64, |m| {
                plain(m);
                m.min_cb_log2 = 4;
                m.ctb_log2 = m.ctb_log2.max(5);
                m.size = [80, 64];
                m.untiled(false);
                (m.sao, m.lossless, m.pcm) = (true, false, None);
                (m.merge_level, m.qp_delta_depth) = (2, Some(1));
            })
            .0,
        ),
        (
            // A picture one coding tree block wide, whose wavefront rows all start afresh.
            "random-merge-level",
            stream(290, 64, |m| {
                plain(m);
                m.size = [1 << m.ctb_log2, 128];
                m.untiled(true);
                m.merge_level = m.merge_level.max(3);
            })
            .0,
        ),
        (
            // Black and white samples that half a sample's filters both ways take past 16 bits.
            "random-steep",
            stream(42, 64, |m| {
                plain(m);
                (m.size, m.bit_depth) = ([32, 32], 8);
                (m.min_cb_log2, m.ctb_log2, m.merge_level) = (3, 4, 2);
                (m.min_tb_log2, m.max_tb_log2, m.depths) = (2, 4, [1, 1]);
                (m.sao, m.lossless, m.steep) = (false, false, true);
                m.pcm = Some(([8, 8], [3, 3], true));
                m.qp_delta_depth = None;
                m.untiled(false);
            })
            .0,
        ),
        (
            // Blocks beside each other with the same indices and vectors, in slices whose lists
            // give those indices to different pictures: deblocking filters between them.
            "random-slice-lists",
            stream(7_000_515, 64, plain).0,
        ),
    ]
}

/// How many bytes `data` takes once emulation prevention bytes are in.
fn stored(data: &[u8]) -> usize {
    emulation_prevented(data).len()
}
