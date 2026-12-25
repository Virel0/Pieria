//! Decoding frames: the bit reservoir, each granule and channel's scale factors and spectrum,
//! joint stereo, and the synthesis into PCM.

use pieria_core::Error;
use pieria_core::audio::FloatBlock;

use crate::bits::Bits;
use crate::header::Header;
use crate::hybrid::{Hybrid, alias};
use crate::layers::{self, Slots};
use crate::polyphase::Polyphase;
use crate::scalefactors::{self, ScaleFactors};
use crate::side::{Granule, SideInfo};
use crate::spectrum::{self, Bands};
use crate::stereo;

/// The most main data bytes a frame can reach back for (`main_data_begin` has 9 bits).
const RESERVOIR: usize = 511;

/// Decodes a stream's frames in order, keeping the bit reservoir and each channel's overlap
/// and filter bank history between them.
///
/// Each frame gives its 1152 (MPEG-1) or 576 samples per channel, planar `f32`, full scale at
/// 1, left then right for stereo; a Layer II frame 1152, a Layer I frame 384. A frame whose main data starts in bytes the decoder never
/// saw (the first frames after a cut) gives silence.
#[derive(Debug, Clone, Default)]
pub struct Decoder {
    reservoir: Vec<u8>,
    /// The frame being decoded's main data, kept to reuse its memory.
    main: Vec<u8>,
    channels: [Channel; 2],
    /// None until the first Layer III frame.
    work: Option<Box<Work>>,
    out: Vec<f32>,
}

#[derive(Debug, Clone, Default)]
struct Channel {
    hybrid: Hybrid,
    polyphase: Polyphase,
}

/// One granule's work space, kept from one to the next to reuse its memory: nothing in it is read
/// before the granule at hand has written it.
#[derive(Debug, Clone)]
struct Work {
    values: [i32; 576],
    lines: [[f32; 576]; 2],
    tops: [usize; 2],
    factors: [ScaleFactors; 2],
    slots: [[f32; 32]; 18],
}

impl Default for Work {
    fn default() -> Self {
        Self {
            values: [0; 576],
            lines: [[0.0; 576]; 2],
            tops: [0; 2],
            factors: [ScaleFactors::default(); 2],
            slots: [[0.0; 32]; 18],
        }
    }
}

impl Decoder {
    /// A decoder at the start of a stream.
    pub fn new() -> Self {
        Self::default()
    }

    /// Forgets the reservoir and the overlap, as after a seek.
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    /// Decodes the frame `data` starts with, and gives its samples and the bytes it took.
    pub fn decode(&mut self, data: &[u8]) -> Result<(FloatBlock<'_>, usize), Error> {
        let header = Header::parse(data)?;
        let length = header.frame_length();
        let frame = data.get(..length).ok_or(Error::Truncated {
            at: data.len() as u64,
        })?;
        if header.layer != 3 {
            return self.layers(&header, frame, length);
        }
        let side_at = header.side_start();
        let side = SideInfo::parse(&header, frame.get(side_at..).unwrap_or_default())?;
        let area = frame
            .get(side_at + header.side_length()..)
            .unwrap_or_default();
        let begin = usize::from(side.main_data_begin);
        // The main data: the reservoir's last `begin` bytes, then this frame's.
        let mut main = std::mem::take(&mut self.main);
        main.clear();
        let earlier = self
            .reservoir
            .len()
            .checked_sub(begin)
            .and_then(|start| self.reservoir.get(start..));
        let whole = earlier.is_some();
        if let Some(earlier) = earlier {
            main.extend_from_slice(earlier);
            main.extend_from_slice(area);
        }
        // The reservoir for the next frame: the last bytes of the main data areas so far.
        self.reservoir.extend_from_slice(area);
        let excess = self.reservoir.len().saturating_sub(RESERVOIR);
        self.reservoir.drain(..excess);
        let channels = header.channels();
        let samples = header.samples();
        self.out.resize(channels * samples, 0.0);
        let decoded = if whole {
            // Writes every sample, unless it fails.
            let mut work = self.work.take().unwrap_or_default();
            let decoded = self.granules(&header, &side, &main, &mut work);
            self.work = Some(work);
            decoded
        } else {
            self.out.fill(0.0);
            Ok(())
        };
        self.main = main;
        decoded?;
        let block = FloatBlock {
            sample_rate: header.sample_rate(),
            channels: channels as u8,
            len: samples,
            samples: &self.out,
        };
        Ok((block, length))
    }

    /// Decodes a layer I or II frame: its subband samples through each channel's filter bank.
    fn layers(
        &mut self,
        header: &Header,
        frame: &[u8],
        length: usize,
    ) -> Result<(FloatBlock<'_>, usize), Error> {
        let mut slots: Slots = [[[0.0; 32]; 36]; 2];
        let data = frame.get(header.side_start()..).unwrap_or_default();
        let count = layers::decode(header, data, &mut slots)?;
        let channels = header.channels();
        let samples = header.samples();
        self.out.clear();
        self.out.resize(channels * samples, 0.0);
        let outs = self.out.chunks_mut(samples.max(1));
        for ((state, slots), out) in self.channels.iter_mut().zip(&slots).zip(outs) {
            state
                .polyphase
                .granule(slots.get(..count).unwrap_or_default(), out);
        }
        let block = FloatBlock {
            sample_rate: header.sample_rate(),
            channels: channels as u8,
            len: samples,
            samples: &self.out,
        };
        Ok((block, length))
    }

    fn granules(
        &mut self,
        header: &Header,
        side: &SideInfo,
        main: &[u8],
        work: &mut Work,
    ) -> Result<(), Error> {
        let bands = Bands::of(header.rate_table());
        let channels = header.channels();
        let samples = header.samples();
        let intensity = header.mode == 1 && header.mode_extension & 1 == 1;
        let mut first = [ScaleFactors::default(); 2];
        let mut pos = 0usize;
        for (gr, granule) in side.granules.iter().enumerate().take(header.granules()) {
            let channel_work = work
                .lines
                .iter_mut()
                .zip(work.tops.iter_mut())
                .zip(work.factors.iter_mut())
                .zip(first.iter_mut());
            for (ch, (g, (((lines, top), factors), first))) in
                granule.iter().zip(channel_work).enumerate().take(channels)
            {
                let end = pos + usize::from(g.part2_3_length);
                let mut bits = Bits::new(main, pos);
                let sf = if header.lsf() {
                    scalefactors::lsf(&mut bits, g, intensity && ch == 1, bands.mixed_long())
                } else {
                    // scfsi only covers long blocks' bands (mp3-scale.md).
                    let scfsi = side
                        .scfsi
                        .get(ch)
                        .copied()
                        .filter(|_| gr == 1 && g.block_type != 2);
                    scalefactors::mpeg1(&mut bits, g, scfsi, first)
                };
                if gr == 0 {
                    *first = sf;
                }
                *top = spectrum::huffman(&mut bits, end, g, &bands, &mut work.values)?;
                spectrum::dequantize(&work.values, *top, g, &sf, &bands, lines);
                *factors = sf;
                pos = end;
            }
            if header.mode == 1 && channels == 2 {
                let [_, right] = granule;
                let [_, factors] = &work.factors;
                stereo::joint(header, right, factors, &bands, &mut work.lines)?;
            }
            for (ch, g) in granule.iter().enumerate().take(channels) {
                self.synthesize(g, &bands, work, ch, gr * 576 + ch * samples);
            }
        }
        Ok(())
    }

    fn synthesize(&mut self, g: &Granule, bands: &Bands, work: &mut Work, ch: usize, at: usize) {
        let Some(lines) = work.lines.get_mut(ch) else {
            return;
        };
        let long_subbands = match (g.block_type, g.mixed) {
            (2, false) => 0,
            (2, true) => 2,
            _ => 32,
        };
        if g.block_type == 2 {
            spectrum::reorder(lines, bands, if g.mixed { 36 } else { 0 });
        }
        alias(lines, long_subbands);
        let Some(state) = self.channels.get_mut(ch) else {
            return;
        };
        state
            .hybrid
            .granule(lines, g.block_type, long_subbands, &mut work.slots);
        let Some(out) = self.out.get_mut(at..at + 576) else {
            return;
        };
        state.polyphase.granule(&work.slots, out);
    }
}

#[cfg(test)]
mod tests;
