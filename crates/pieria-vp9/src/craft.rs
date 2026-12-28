//! A writer of test streams: frames whose headers a test plans and whose symbols are chosen
//! at random by the reader's own code ([`Crafter`]), so that streams can hold what no encoder
//! at hand writes: intra-only frames, reference frames of another size, every reset of the
//! frame contexts, segments with every feature, frames shown again.
//!
//! The crafter decodes as it writes, from the symbols it chooses, so each frame comes with
//! its reconstruction: a decoder given the bytes must find the same.

pub(crate) mod bits;
pub(crate) mod chooser;
pub(crate) mod header;
mod tests;

use std::sync::Arc;

use chooser::{Chooser, Rng, Taste};
use pieria_core::{Error, Limits};
use pieria_headers::vp9::{
    ColorConfig, Frame as Parsed, FrameHeader, LoopFilter, Quantization, RefFrame, Segmentation,
    Stream,
};

use crate::decoder::frame::Source;
use crate::decoder::{Decoder, Stored};
use crate::output;

/// The symbols of a frame being written: each compressed header and tile is chosen, and its
/// bytes kept.
struct Chosen {
    rng: Rng,
    taste: Taste,
    compressed: Option<Vec<u8>>,
    tiles: Vec<Vec<u8>>,
}

impl Source for Chosen {
    type Bits = Chooser;

    fn compressed(&mut self) -> Result<Self::Bits, Error> {
        Ok(self.fresh(None))
    }

    fn tile(&mut self, _last: bool, empty: bool) -> Result<Option<Self::Bits>, Error> {
        // A tile without blocks is its marker bit and padding alone.
        self.tiles.push(vec![0]);
        Ok((!empty).then(|| self.fresh(Some(self.tiles.len() - 1))))
    }

    fn finish(&mut self, bits: Self::Bits) {
        match bits.tile {
            Some(tile) => self.tiles[tile] = bits.enc.finish(),
            None => self.compressed = Some(bits.enc.finish()),
        }
    }
}

impl Chosen {
    /// What chooses the symbols of tile `tile`, or of the compressed header.
    fn fresh(&mut self, tile: Option<usize>) -> Chooser {
        let seed = u64::from(self.rng.below(u32::MAX)) << 20 | 0x9E37;
        Chooser::new(Rng(seed), self.taste, tile)
    }
}

/// A stream being written, frame by frame.
pub(crate) struct Crafter {
    /// Decodes each frame from the symbols chosen for it.
    decoder: Decoder,
    /// Reads each frame written, as a decoder given the stream will.
    stream: Stream,
    /// The frame in each reference slot.
    refs: [Option<Arc<Stored>>; 8],
    pub(crate) rng: Rng,
    pub(crate) taste: Taste,
    /// The stream so far, a chunk for each frame.
    pub(crate) chunks: Vec<Vec<u8>>,
    /// The frames shown so far, as a decoder hands them on.
    pub(crate) shown: Vec<Vec<u8>>,
}

/// A key frame's header of `size` at `bit_depth`, shown, with every tool at rest: what the
/// tests change fields of.
pub(crate) fn plan(size: [u32; 2], bit_depth: u8) -> FrameHeader {
    FrameHeader {
        profile: if bit_depth > 8 { 2 } else { 0 },
        key_frame: true,
        show_frame: true,
        error_resilient_mode: false,
        intra_only: false,
        reset_frame_context: 0,
        color: ColorConfig {
            bit_depth,
            color_space: 2,
            color_range: false,
            subsampling: [true, true],
        },
        refresh_frame_flags: 0xFF,
        ref_frame_idx: [0, 1, 2],
        ref_frame_sign_bias: [false; 4],
        size,
        render_size: size,
        allow_high_precision_mv: false,
        interpolation_filter: 0,
        refresh_frame_context: true,
        frame_parallel_decoding_mode: false,
        frame_context_idx: 0,
        coded_frame_context_idx: 0,
        loop_filter: LoopFilter {
            level: 12,
            sharpness: 0,
            delta_enabled: false,
            delta_update: false,
            ref_deltas: [1, 0, -1, -1],
            mode_deltas: [0; 2],
        },
        quantization: Quantization {
            base_q_idx: 40,
            delta_q_y_dc: 0,
            delta_q_uv_dc: 0,
            delta_q_uv_ac: 0,
        },
        segmentation: Segmentation::default(),
        tile_cols_log2: 0,
        tile_rows_log2: 0,
        uncompressed_size: 0,
        compressed_size: 0,
        tx_mode: 0,
        reference_mode: 0,
    }
}

impl Crafter {
    /// A stream to write, its choices following from `seed`.
    pub(crate) fn new(seed: u64) -> Self {
        let limits = Limits::default();
        let mut stream = Stream::new();
        stream.start_at_intra_only();
        Self {
            decoder: Decoder::new(&limits),
            stream,
            refs: Default::default(),
            rng: Rng(seed.wrapping_mul(0x2545_F491_4F6C_DD1D) | 1),
            taste: Taste::default(),
            chunks: Vec::new(),
            shown: Vec::new(),
        }
    }

    /// What each reference slot keeps.
    fn kept(&self) -> [Option<RefFrame>; 8] {
        std::array::from_fn(|i| self.stream.reference(i))
    }

    /// How many tiles the frame `h` has.
    fn tiles(h: &FrameHeader) -> usize {
        1 << (h.tile_cols_log2 + h.tile_rows_log2)
    }

    /// Writes the frame `wanted` describes, its symbols chosen at random, and decodes it.
    /// Loop filter deltas and segmentation features that `wanted` doesn't update are the
    /// stream's, whatever `wanted` holds.
    pub(crate) fn frame(&mut self, wanted: &FrameHeader) {
        // The header as a decoder reads it: before a compressed header and tiles of zeros,
        // which read as no change and as the first value of everything.
        let mut draft = header::write(wanted, &self.kept(), 64);
        draft.extend([0; 64]);
        for _ in 1..Self::tiles(wanted) {
            draft.extend([0, 0, 0, 1, 0]);
        }
        draft.push(0);
        let Ok(Some(Parsed::Decode { header: h, .. })) = self.stream.clone().frame(&draft) else {
            panic!("the header written doesn't read: {wanted:?}");
        };
        let held: [Option<Arc<Stored>>; 3] =
            std::array::from_fn(|i| self.refs[usize::from(h.ref_frame_idx[i])].clone());
        let mut chosen = Chosen {
            rng: self.rng.clone(),
            taste: self.taste,
            compressed: None,
            tiles: Vec::new(),
        };
        let stored = self.decoder.decode_from(&mut chosen, &h, held).unwrap();
        self.rng.below(7);
        let compressed = chosen.compressed.unwrap();
        let mut chunk = header::write(wanted, &self.kept(), compressed.len());
        chunk.extend(&compressed);
        let last = chosen.tiles.len() - 1;
        for (i, tile) in chosen.tiles.iter().enumerate() {
            if i != last {
                chunk.extend((tile.len() as u32).to_be_bytes());
            }
            chunk.extend(tile);
        }
        let Ok(Some(Parsed::Decode { header: read, .. })) = self.stream.frame(&chunk) else {
            panic!("the frame written doesn't read");
        };
        assert_eq!(read.size, h.size);
        for (i, slot) in self.refs.iter_mut().enumerate() {
            if h.refresh_frame_flags & (1 << i) != 0 {
                *slot = Some(Arc::clone(&stored));
            }
        }
        if h.show_frame {
            self.show(&stored);
        }
        self.chunks.push(chunk);
    }

    /// Writes a frame that shows the frame in reference slot `slot` again.
    pub(crate) fn show_existing(&mut self, profile: u8, slot: u8) {
        let chunk = header::show_existing(profile, slot);
        assert!(matches!(
            self.stream.frame(&chunk),
            Ok(Some(Parsed::Show { .. }))
        ));
        let stored = self.refs[usize::from(slot)].clone().unwrap();
        self.show(&stored);
        self.chunks.push(chunk);
    }

    fn show(&mut self, stored: &Stored) {
        let mut out = Vec::new();
        match stored {
            Stored::Low(picture) => output::write(picture, &mut out),
            Stored::High(picture) => output::write(picture, &mut out),
        }
        self.shown.push(out);
    }

    /// The stream as an IVF file, for other decoders.
    pub(crate) fn ivf(&self, size: [u32; 2]) -> Vec<u8> {
        let mut out = b"DKIF\0\0\x20\0VP90".to_vec();
        out.extend((size[0] as u16).to_le_bytes());
        out.extend((size[1] as u16).to_le_bytes());
        out.extend(30u32.to_le_bytes());
        out.extend(1u32.to_le_bytes());
        out.extend((self.chunks.len() as u32).to_le_bytes());
        out.extend(0u32.to_le_bytes());
        for (i, chunk) in self.chunks.iter().enumerate() {
            out.extend((chunk.len() as u32).to_le_bytes());
            out.extend((i as u64).to_le_bytes());
            out.extend(chunk);
        }
        out
    }
}
