//! Streams crafted for the tests: frames whose every syntax element is chosen at random by
//! the decoder's own parsing, run over a writer instead of a reader (`chooser.rs`). No
//! encoder at hand reaches every coding tool, and these do; what the frames show is noise,
//! which is all a decoder needs. The crafting decoder reconstructs each frame as it chooses
//! it, so a crafted stream comes with the frames it must decode to.

use pieria_core::Limits;
use pieria_headers::av1::{self as headers, kind};

use crate::decoder::{Decoder, End, TileSource};
use crate::output::Frame;
use crate::transform::OUT_OF_RANGE;

mod bits;
mod chooser;
mod headers_out;

#[cfg(test)]
mod tests;

use bits::{Writer, obu};
pub(crate) use chooser::{Chooser, Rng, Taste};
pub(crate) use headers_out::{Features, FrameSpec, Sequence};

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
}

impl Config {
    /// A stream of `size` whose other settings follow from `seed`.
    pub(crate) fn random(seed: u64, size: [usize; 2]) -> Self {
        let mut rng = Rng::new(seed ^ 0xC0FFEE);
        let mut flag = |n: u64| rng.one_in(n);
        let reduced = flag(12);
        let mono = flag(6);
        Self {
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
                superres: flag(4),
                cdef: flag(2),
                restoration: flag(3),
                separate_uv_delta_q: !mono && flag(2),
                film_grain: flag(4),
            },
            units: if reduced { 1 } else { 3 },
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
        }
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

/// A frame OBU: `header`'s bits, then the tile group holding `tiles`.
fn frame_obu(header: &Writer, tiles: &[Vec<u8>]) -> Vec<u8> {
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
    obu(kind::FRAME, w.bytes())
}

/// The settings of the stream's next frame to decode: a key frame for the first, and for
/// `hidden` one not shown.
fn frame_spec(
    config: &Config,
    rng: &mut Rng,
    first: bool,
    hidden: bool,
    hints: [u8; 8],
) -> FrameSpec {
    let seq = &config.seq;
    let key = first || hidden || rng.one_in(2);
    let lossless = config.lossless && rng.one_in(2);
    let base_q_idx = if lossless {
        0
    } else {
        1 + rng.below(u64::from(config.max_q)) as u8
    };
    let small = |rng: &mut Rng, n: u64| rng.below(2 * n + 1) as i8 - n as i8;
    let mut delta_q = [0i8; 5];
    if !lossless && rng.one_in(2) {
        delta_q = [0; 5].map(|_| small(rng, 20));
        if seq.mono {
            delta_q[1..].fill(0);
        } else if !seq.separate_uv_delta_q {
            delta_q.copy_within(1..3, 3);
        }
    }
    let segments = (config.segments && rng.one_in(2)).then(|| {
        [(); 8].map(|()| {
            let mut features: Features = [None; 8];
            if rng.one_in(2) {
                features[0] = Some(i16::from(small(rng, 60)));
            }
            for (j, max) in [(5usize, 8u64), (6, 1), (7, 1)] {
                if rng.one_in(8) {
                    features[j] = Some(rng.below(max) as i16);
                }
            }
            features
        })
    });
    let size = (config.sizes && !seq.reduced_still_picture && rng.one_in(2))
        .then(|| seq.size.map(|s| 1 + rng.below(s as u64) as usize));
    let deltas = config.deltas && rng.one_in(2);
    FrameSpec {
        show_existing: None,
        frame_type: if key { 0 } else { 2 },
        show_frame: !hidden,
        showable_frame: hidden,
        error_resilient_mode: rng.one_in(2),
        disable_cdf_update: rng.one_in(4),
        allow_screen_content_tools: rng.one_in(2),
        order_hint: 0,
        refresh_frame_flags: if key && rng.one_in(2) {
            0xFF
        } else {
            rng.below(255) as u8
        },
        ref_order_hints: hints,
        size,
        render_size: rng
            .one_in(4)
            .then(|| [1 + rng.below(300) as usize, 1 + rng.below(300) as usize]),
        disable_frame_end_update_cdf: rng.one_in(3),
        tiles_log2: [rng.below(u64::from(config.tiles_log2) + 1) as u32; 2],
        context_tile: rng.below(256) as u32,
        base_q_idx,
        delta_q,
        qmatrix: (config.qmatrix && rng.one_in(2)).then(|| [(); 3].map(|()| rng.below(16) as u8)),
        segments,
        delta_q_res: deltas.then(|| rng.below(4) as u8),
        delta_lf: (deltas && rng.one_in(2)).then(|| (rng.below(4) as u8, rng.one_in(2))),
        cdef_bits: rng.below(4) as u8,
        tx_mode_select: !rng.one_in(4),
        reduced_tx_set: rng.one_in(4),
    }
}

/// Crafts the stream `config` describes.
pub(crate) fn craft(config: &Config) -> Crafted {
    let mut rng = Rng::new(config.seed);
    OUT_OF_RANGE.with(|flag| flag.set(false));
    let mut decoder = Decoder::new(&Limits::default());
    let mut crafted = Crafted::default();
    let seq = &config.seq;
    let mut frames = Vec::new();
    let mut order_hint = 0u32;
    for number in 0..config.units {
        let mut unit = obu(kind::TEMPORAL_DELIMITER, &[]);
        if number == 0 || rng.one_in(3) {
            unit.extend(obu(kind::SEQUENCE_HEADER, &seq.write()));
        }
        // One unit in four holds a key frame that isn't shown, then shows it.
        let hidden = number > 0 && !seq.reduced_still_picture && rng.one_in(4);
        let mut spec = frame_spec(
            config,
            &mut rng,
            number == 0,
            hidden,
            decoder.ref_order_hints(),
        );
        spec.order_hint = order_hint & ((1 << seq.order_hint_bits) - 1);
        order_hint += 1 + rng.below(3) as u32;
        let mut header = Writer::default();
        let tiles = spec.write(seq, &mut header);
        let mut source = Crafting {
            seed: rng.next(),
            taste: config.taste,
            tiles: Vec::new(),
        };
        let mut sink = |f: &Frame<'_>| {
            frames.push((f.size, f.data.to_vec()));
            Ok(())
        };
        // The headers are read from a unit whose tiles are placeholders; the tiles are then
        // chosen under those headers, and the unit written again around them.
        let mut tail = Vec::new();
        if hidden {
            let slot = (0..8)
                .find(|i| (spec.refresh_frame_flags >> i) & 1 == 1)
                .unwrap_or(0);
            spec.refresh_frame_flags |= 1 << slot;
            header = Writer::default();
            spec.write(seq, &mut header);
            let mut show = Writer::default();
            show.flag(true).f(slot, 3).trailing();
            tail = obu(kind::FRAME_HEADER, show.bytes());
        }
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
    }
    assert_eq!(
        decoder.last_dropped, None,
        "a crafted unit was unreadable: {config:?}"
    );
    crafted.frames = frames;
    crafted.conformant = !OUT_OF_RANGE.with(|flag| flag.get());
    crafted
}
