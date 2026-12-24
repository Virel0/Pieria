//! Streams crafted for the tests: frames whose every syntax element is chosen at random by
//! the decoder's own parsing, run over a writer instead of a reader (`chooser.rs`). No
//! encoder at hand reaches every coding tool, and these do; what the frames show is noise,
//! which is all a decoder needs. The crafting decoder reconstructs each frame as it chooses
//! it, so a crafted stream comes with the frames it must decode to.

use pieria_core::Limits;
use pieria_headers::av1::{self as headers, kind};

use crate::decoder::{Decoder, End, TileSource};
use crate::output::Frame;

mod bits;
mod chooser;
mod filters_out;
mod frame_out;
mod headers_out;
mod plan;
mod plan_filters;

#[cfg(test)]
mod tests;

use bits::{Writer, obu, obu_in_layer};
pub(crate) use chooser::{Chooser, Rng, Taste};
pub(crate) use filters_out::{FilterSpec, GrainSpec};
pub(crate) use frame_out::{Features, FrameSpec, InterSpec, skip_mode_allowed};
pub(crate) use headers_out::Sequence;

/// What a crafted stream is made with.
#[derive(Debug, Clone)]
pub(crate) struct Config {
    /// What its random choices start from.
    pub(crate) seed: u64,
    pub(crate) seq: Sequence,
    /// How many temporal units it has.
    pub(crate) units: usize,
    pub(crate) taste: Taste,
    /// The largest `base_q_idx` a frame takes, and whether a frame may be lossless.
    pub(crate) max_q: u8,
    pub(crate) lossless: bool,
    /// Whether frames may use quantizer matrices, segments, and deltas of the quantizer index
    /// and of the loop filter level.
    pub(crate) qmatrix: bool,
    pub(crate) segments: bool,
    pub(crate) deltas: bool,
    /// The most tiles to ask for each way, as a base 2 logarithm.
    pub(crate) tiles_log2: u32,
    /// Whether frames may be smaller than the sequence's size.
    pub(crate) sizes: bool,
    /// Whether the stream has inter frames, and whether intra frames may copy blocks.
    pub(crate) inter: bool,
    pub(crate) intrabc: bool,
}

impl Config {
    /// A stream of `size` whose other settings follow from `seed`.
    pub(crate) fn random(seed: u64, size: [usize; 2]) -> Self {
        let mut rng = Rng::new(seed ^ 0xC0FFEE);
        let mut flag = |n: u64| rng.one_in(n);
        let reduced = flag(12);
        let mono = flag(6);
        let mut config = Self {
            seed,
            seq: Sequence {
                size,
                bit_depth: if flag(3) { 10 } else { 8 },
                mono,
                reduced_still_picture: reduced,
                sb128: flag(3),
                filter_intra: flag(2),
                edge_filter: flag(2),
                screen_content: if flag(2) { 2 } else { u8::from(flag(2)) },
                order_hint_bits: if reduced || flag(8) { 0 } else { 5 },
                superres: flag(3),
                cdef: flag(2),
                restoration: flag(2),
                separate_uv_delta_q: !mono && flag(2),
                film_grain: flag(3),
                interintra: flag(2),
                masked_compound: flag(2),
                warped_motion: flag(2),
                dual_filter: flag(2),
                jnt_comp: flag(2),
                ref_frame_mvs: flag(2),
                frame_ids: None,
                layers: false,
            },
            units: if reduced {
                1
            } else {
                3 + rng.below(3) as usize
            },
            taste: Taste {
                likely: [50, 75, 90, 97][rng.below(4) as usize],
                likely_residual: [100, 100, 100, 97][rng.below(4) as usize],
            },
            max_q: [40, 120, 255][rng.below(3) as usize],
            lossless: rng.one_in(6),
            qmatrix: rng.one_in(3),
            segments: rng.one_in(2),
            deltas: rng.one_in(2),
            tiles_log2: rng.below(3) as u32,
            sizes: rng.one_in(3),
            inter: !rng.one_in(4),
            intrabc: rng.one_in(3),
        };
        // Frame IDs of 5 to 11 bits, with differences of 4 to 7; and two temporal layers.
        if !reduced && rng.one_in(3) {
            config.seq.frame_ids = Some([2 + rng.below(4) as u8, rng.below(4) as u8]);
        }
        config.seq.layers = config.inter && !reduced && rng.one_in(4);
        config
    }
}

/// A crafted stream.
#[derive(Debug, Clone, Default)]
pub(crate) struct Crafted {
    /// Its temporal units, in the low overhead bitstream format.
    pub(crate) units: Vec<Vec<u8>>,
    /// The frames it shows, as the crafting decoder reconstructed them: each frame's size and
    /// its `data`.
    pub(crate) frames: Vec<([u32; 2], Vec<u8>)>,
    /// Whether every transform stayed within what the specification requires of a
    /// conformant stream: other decoders needn't agree with it on a stream that doesn't.
    pub(crate) conformant: bool,
    /// What each frame's header was written from, for whoever looks into a stream.
    pub(crate) specs: Vec<FrameSpec>,
    /// The temporal layer of each unit: each shows one frame.
    pub(crate) layers: Vec<u8>,
}

/// The tiles of a frame being crafted: their symbols chosen, their bytes kept.
struct Crafting {
    seed: u64,
    taste: Taste,
    tiles: Vec<Vec<u8>>,
}

impl TileSource for Crafting {
    type Sym = Chooser;

    fn open(&mut self, number: usize, _tile: &headers::Tile, adapting: bool) -> Chooser {
        Chooser::new(
            self.seed.wrapping_add(number as u64 * 7919),
            self.taste,
            adapting,
        )
    }

    fn close(&mut self, _number: usize, sym: Chooser) -> End {
        self.tiles.push(sym.finish());
        End::Well
    }
}

/// A frame OBU's payload: `header`'s bits, then the tile group holding `tiles`.
fn frame_payload(header: &Writer, tiles: &[Vec<u8>]) -> Vec<u8> {
    let mut w = header.clone();
    w.align();
    if tiles.len() > 1 {
        // tile_start_and_end_present_flag.
        w.flag(false).align();
    }
    for (i, tile) in tiles.iter().enumerate() {
        if i + 1 < tiles.len() {
            w.le(tile.len() as u64 - 1, 4);
        }
        w.extend(tile);
    }
    w.bytes().to_vec()
}

/// Crafts the stream `config` describes.
pub(crate) fn craft(config: &Config) -> Crafted {
    let mut rng = Rng::new(config.seed);
    crate::conform::take();
    let mut decoder = Decoder::new(&Limits::default());
    let mut crafted = Crafted::default();
    let seq = &config.seq;
    let mut frames = Vec::new();
    let mut order_hint = 0u32;
    let mut grain_slots = [false; 8];
    let id_bits = seq.id_bits().map_or(0, |[bits, _]| bits);
    let mut frame_id = rng.below(1 << id_bits) as u32;
    let mut slot_ids = [0u32; 8];
    for number in 0..config.units {
        let mut unit = obu(kind::TEMPORAL_DELIMITER, &[]);
        if number == 0 || rng.one_in(3) {
            unit.extend(obu(kind::SEQUENCE_HEADER, &seq.write()));
        }
        // One unit in four holds a frame that isn't shown, then shows it.
        // In a stream with layers every other unit is of the upper one.
        let upper = seq.layers && number % 2 == 1;
        let hidden = number > 0 && !upper && !seq.reduced_still_picture && rng.one_in(4);
        frame_id = (frame_id + 1) & ((1 << id_bits) - 1);
        let state = plan::State {
            hints: decoder.ref_order_hints(),
            order_hint: order_hint & ((1 << seq.order_hint_bits) - 1),
            grain_slots,
            frame_id,
            slot_ids,
            upper_layer: upper,
        };
        order_hint += 1 + rng.below(3) as u32;
        let spec = plan::frame_spec(config, &mut rng, number == 0, hidden, &state);
        // Where the frame goes, its film grain goes with it: into the slots it refreshes, and
        // into every slot for a key frame, shown now or later.
        let grained = seq.film_grain && spec.filters.grain.is_some();
        let every = spec.frame_type == 3 || spec.frame_type == 0;
        for (slot, holds) in grain_slots.iter_mut().enumerate() {
            if every || (spec.refresh_frame_flags >> slot) & 1 == 1 {
                *holds = grained;
                slot_ids[slot] = frame_id;
            }
        }
        let skip_mode = skip_mode_allowed(
            spec.order_hint,
            spec.inter
                .ref_frame_idx
                .map(|slot| state.hints[usize::from(slot)]),
            seq.order_hint_bits,
        );
        // With layers every OBU of a frame says which it is of.
        let in_layer = |obu_type: u8, payload: &[u8]| {
            if seq.layers {
                obu_in_layer(obu_type, payload, u8::from(upper))
            } else {
                obu(obu_type, payload)
            }
        };
        let frame_obu = |header: &Writer, tiles: &[Vec<u8>]| {
            in_layer(kind::FRAME, &frame_payload(header, tiles))
        };
        let mut header = Writer::default();
        let tiles = spec.write(seq, skip_mode, &mut header);
        let mut source = Crafting {
            seed: rng.next(),
            taste: config.taste,
            tiles: Vec::new(),
        };
        let mut sink = |f: &Frame<'_>| {
            frames.push((f.size, f.data.to_vec()));
            Ok(())
        };
        let mut tail = Vec::new();
        if hidden {
            let slot = (0..8)
                .find(|i| (spec.refresh_frame_flags >> i) & 1 == 1)
                .unwrap_or(0);
            let mut show = Writer::default();
            show.flag(true).f(slot, 3);
            if id_bits > 0 {
                // display_frame_id.
                show.f(u64::from(frame_id), id_bits);
            }
            show.trailing();
            tail = in_layer(kind::FRAME_HEADER, show.bytes());
        }
        // The headers are read from a unit whose tiles are placeholders; the tiles are then
        // chosen under those headers, and the unit written again around them.
        let placeholder = [
            unit.clone(),
            frame_obu(&header, &vec![vec![0x80]; tiles]),
            tail.clone(),
        ]
        .concat();
        decoder
            .push_from(&placeholder, &mut source, &mut sink)
            .expect("a crafted unit the decoder takes");
        assert_eq!(
            decoder.last_dropped, None,
            "unit {number} unreadable: {spec:?}"
        );
        unit.extend(frame_obu(&header, &source.tiles));
        unit.extend(tail);
        crafted.units.push(unit);
        crafted.specs.push(spec);
        crafted.layers.push(u8::from(upper));
    }
    crafted.frames = frames;
    crafted.conformant = !crate::conform::take() && decoder.stats().missing_references == 0;
    crafted
}

/// Runs `test` with what a plain inter frame is decoded under: 64 by 64 at 8 bits, order
/// hint 4, with `LAST_FRAME` 1 frame back, `BWDREF_FRAME` 1 ahead and `ALTREF_FRAME` 3 ahead;
/// for the unit tests of what needs a frame's settings.
pub(crate) fn test_frame(test: impl FnOnce(&crate::frame::FrameCtx<'_>)) {
    test_frame_with(|_| {}, test);
}

/// As [`test_frame`], with the frame's header changed by `change` first.
pub(crate) fn test_frame_with(
    change: impl FnOnce(&mut pieria_headers::av1::FrameHeader),
    test: impl FnOnce(&crate::frame::FrameCtx<'_>),
) {
    let config = Config::random(1, [64, 64]);
    let sequence = Sequence {
        order_hint_bits: 5,
        mono: false,
        bit_depth: 8,
        sb128: false,
        reduced_still_picture: false,
        ..config.seq
    };
    let seq = pieria_headers::av1::parse_sequence(&sequence.write()).unwrap();
    let mut hdr = pieria_headers::av1::FrameHeader {
        order_hint: 4,
        order_hints: [0, 3, 3, 3, 3, 5, 6, 7],
        ..Default::default()
    };
    (hdr.size.frame_width, hdr.size.frame_height) = (64, 64);
    hdr.size.upscaled_width = 64;
    (hdr.size.mi_cols, hdr.size.mi_rows) = (16, 16);
    change(&mut hdr);
    test(&crate::decoder::frame_ctx(&seq, &hdr, None));
}
