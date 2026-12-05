//! One Opus frame through the layers its mode names (RFC 6716, 4): SILK, CELT or both, with
//! the redundant CELT frames and the cross-fades that smooth a switch between modes (4.5), as
//! the reference decoder's `opus_decode_frame` does.

use pieria_core::Error;

use super::{Decoder, end_band};
use crate::celt::OVERLAP;
use crate::packet::{Bandwidth, Mode, Toc};
use crate::range::RangeDecoder;
use crate::silk;

/// 2.5, 5, 10 and 20 ms at 48 kHz.
const F2_5: usize = 120;
const F5: usize = 240;
const F20: usize = 960;
/// The most samples SILK gives for one frame: 60 ms.
const SILK_MAX: usize = 2880;

/// Buffers a frame's decoding reuses.
#[derive(Debug, Clone)]
pub(super) struct Scratch {
    silk: [Vec<i16>; 2],
    transition: Vec<f32>,
    redundant: Vec<f32>,
}

impl Default for Scratch {
    /// Empty buffers, which a frame sizes as it first needs them: taking the scratch out of
    /// the decoder for a frame then costs nothing.
    fn default() -> Self {
        Self {
            silk: [Vec::new(), Vec::new()],
            transition: Vec::new(),
            redundant: Vec::new(),
        }
    }
}

impl Scratch {
    fn size(&mut self) {
        self.silk.iter_mut().for_each(|s| s.resize(SILK_MAX, 0));
        self.transition.resize(2 * F5, 0.0);
        self.redundant.resize(2 * F5, 0.0);
    }
}

impl Decoder {
    /// Decodes one frame of `size` samples into `out`, whose channels are `stride` apart, or
    /// conceals it when `data` is `None` or a byte or less.
    #[expect(
        clippy::too_many_lines,
        reason = "the reference's sequence of steps, kept as one"
    )]
    pub(super) fn decode_frame(
        &mut self,
        data: Option<&[u8]>,
        toc: Toc,
        out: &mut [f32],
        stride: usize,
        size: usize,
    ) -> Result<(), Error> {
        let data = data.filter(|d| d.len() > 1);
        let (mode, audiosize) = match (data, self.prev_mode) {
            (Some(_), _) => (toc.mode(), toc.frame_samples()),
            (None, Some(mode)) => (mode, size),
            (None, None) => {
                self.final_range = 0;
                return Ok(());
            }
        };
        if data.is_some() {
            self.toc = Some(toc);
        }
        let channels = self.channels;
        let mut rd = RangeDecoder::new(data.unwrap_or_default());
        let mut transition = data.is_some()
            && self.prev_mode.is_some_and(|prev| {
                (mode == Mode::Celt && prev != Mode::Celt && !self.prev_redundancy)
                    || (mode != Mode::Celt && prev == Mode::Celt)
            });
        let mut scratch = std::mem::take(&mut self.scratch);
        scratch.size();
        if transition && mode == Mode::Celt {
            self.conceal_into(&mut scratch.transition, audiosize.min(F5));
        }
        if mode != Mode::Celt {
            self.decode_silk(&mut rd, toc, data.is_none(), audiosize, &mut scratch.silk)?;
        }
        let mut redundancy = false;
        let mut celt_to_silk = false;
        let mut redundant_bytes = 0;
        let len = rd.storage();
        if mode != Mode::Celt
            && data.is_some()
            && rd.tell() + 17 + 20 * i32::from(mode == Mode::Hybrid) <= 8 * len as i32
        {
            redundancy = mode != Mode::Hybrid || rd.bit_logp(12);
            if redundancy {
                celt_to_silk = rd.bit_logp(1);
                redundant_bytes = if mode == Mode::Hybrid {
                    rd.uint(256) as usize + 2
                } else {
                    len.saturating_sub(((rd.tell() + 7) >> 3) as usize)
                };
                // A packet too short for what it says is broken, not an error to stop on.
                if redundant_bytes > len || (len - redundant_bytes) * 8 < rd.tell() as usize {
                    redundancy = false;
                    redundant_bytes = 0;
                }
                rd.shrink(redundant_bytes);
            }
        }
        let main_len = len - redundant_bytes;
        let redundant_data = data
            .and_then(|d| d.get(main_len..main_len + redundant_bytes))
            .unwrap_or_default();
        let start_band = if mode == Mode::Celt { 0 } else { 17 };
        self.celt.end = end_band(self.toc.map_or(Bandwidth::Full, Toc::bandwidth));
        self.celt
            .set_stream_channels(if self.toc.is_some_and(|t| t.stereo) {
                2
            } else {
                1
            });
        if redundancy {
            transition = false;
        }
        if transition && mode != Mode::Celt {
            self.conceal_into(&mut scratch.transition, audiosize.min(F5));
        }
        let mut redundant_rng = 0;
        if redundancy && celt_to_silk {
            self.celt.start = 0;
            let mut r = RangeDecoder::new(redundant_data);
            self.celt.decode(&mut r, F5, &mut scratch.redundant, F5);
            redundant_rng = self.celt.rng;
        }
        self.celt.start = start_band;
        if mode != Mode::Silk {
            let n = audiosize.min(F20);
            if self.prev_mode.is_some_and(|p| p != mode) && !self.prev_redundancy {
                self.celt.reset();
            }
            if data.is_some() {
                self.celt.decode(&mut rd, n, out, stride);
            } else {
                self.celt
                    .decode(&mut RangeDecoder::new(&[]), n, out, stride);
            }
        } else {
            for c in 0..channels {
                out.get_mut(c * stride..c * stride + audiosize)
                    .unwrap_or_default()
                    .fill(0.0);
            }
            if self.prev_mode == Some(Mode::Hybrid)
                && !(redundancy && celt_to_silk && self.prev_redundancy)
            {
                // A switch from hybrid lets CELT's transform fade out with a silent frame.
                self.celt.start = 0;
                self.celt
                    .decode(&mut RangeDecoder::new(&[0xff, 0xff]), F2_5, out, stride);
            }
        }
        if mode != Mode::Celt {
            for c in 0..channels {
                let dst = out
                    .get_mut(c * stride..c * stride + audiosize)
                    .unwrap_or_default();
                for (o, &s) in dst
                    .iter_mut()
                    .zip(scratch.silk.get(c).map_or(&[][..], |v| &v[..]))
                {
                    *o += f32::from(s) * (1.0 / 32768.0);
                }
            }
        }
        let window = self.celt.window();
        if redundancy && !celt_to_silk {
            self.celt.reset();
            self.celt.start = 0;
            let mut r = RangeDecoder::new(redundant_data);
            self.celt.decode(&mut r, F5, &mut scratch.redundant, F5);
            redundant_rng = self.celt.rng;
            for c in 0..channels {
                let at = c * stride + audiosize - F2_5;
                let redundant = scratch
                    .redundant
                    .get(c * F5 + F2_5..c * F5 + F5)
                    .unwrap_or_default();
                fade_into(
                    out.get_mut(at..at + F2_5).unwrap_or_default(),
                    redundant,
                    &window,
                    false,
                );
            }
        }
        if redundancy && celt_to_silk {
            for c in 0..channels {
                let red = scratch
                    .redundant
                    .get(c * F5..c * F5 + F5)
                    .unwrap_or_default();
                let dst = out.get_mut(c * stride..c * stride + F5).unwrap_or_default();
                let (head, tail) = dst.split_at_mut(F2_5.min(dst.len()));
                head.copy_from_slice(red.get(..head.len()).unwrap_or_default());
                fade_into(tail, red.get(F2_5..).unwrap_or_default(), &window, true);
            }
        }
        if transition {
            for c in 0..channels {
                let tr = scratch
                    .transition
                    .get(c * F5..c * F5 + F5)
                    .unwrap_or_default();
                let dst = out
                    .get_mut(c * stride..c * stride + audiosize.min(F5))
                    .unwrap_or_default();
                if audiosize >= F5 {
                    let (head, tail) = dst.split_at_mut(F2_5);
                    head.copy_from_slice(tr.get(..F2_5).unwrap_or_default());
                    fade_into(tail, tr.get(F2_5..).unwrap_or_default(), &window, true);
                } else {
                    fade_into(dst, tr, &window, true);
                }
            }
        }
        self.scratch = scratch;
        self.final_range = if data.is_none() {
            0
        } else {
            rd.range() ^ redundant_rng
        };
        self.prev_mode = Some(mode);
        self.prev_redundancy = redundancy && !celt_to_silk;
        Ok(())
    }

    /// Decodes `size` samples of SILK into `out`, a 10 or 20 ms frame at a time.
    fn decode_silk(
        &mut self,
        rd: &mut RangeDecoder<'_>,
        toc: Toc,
        lost: bool,
        size: usize,
        out: &mut [Vec<i16>; 2],
    ) -> Result<(), Error> {
        if self.prev_mode == Some(Mode::Celt) {
            self.silk.reset();
        }
        let toc = self.toc.unwrap_or(toc);
        let fs_khz = match (toc.mode(), toc.bandwidth()) {
            (Mode::Silk, Bandwidth::Narrow) => 8,
            (Mode::Silk, Bandwidth::Medium) => 12,
            _ => 16,
        };
        let req = silk::Request {
            fs_khz,
            payload_ms: (size / 48).max(10),
            stream_channels: if toc.stereo { 2 } else { 1 },
            api_channels: self.channels,
        };
        let mut done = 0;
        while done < size {
            let [a, b] = out;
            let outs = [
                a.get_mut(done..).unwrap_or_default(),
                b.get_mut(done..).unwrap_or_default(),
            ];
            let n = self.silk.decode(rd, &req, done == 0, lost, outs);
            if n == 0 {
                return Err(Error::Invalid {
                    at: 0,
                    what: "a SILK frame of no samples",
                });
            }
            done += n;
        }
        Ok(())
    }

    /// Conceals `n` samples with the mode of the frame before, into `out`, whose channels are
    /// 5 ms apart: the start of a switch between modes.
    fn conceal_into(&mut self, out: &mut [f32], n: usize) {
        if let Some(toc) = self.toc {
            // Concealment reads no data, so it can't fail.
            let _ = self.decode_frame(None, toc, out, F5, n);
        }
    }
}

/// Cross-fades over `out` from what it holds to `other` with the square of CELT's window
/// (`smooth_fade`): towards `out` when `to_out`, towards `other` otherwise.
fn fade_into(out: &mut [f32], other: &[f32], window: &[f32; OVERLAP], to_out: bool) {
    for ((o, &x), &w) in out.iter_mut().zip(other).zip(window) {
        let w = w * w;
        *o = if to_out {
            w * *o + (1.0 - w) * x
        } else {
            w * x + (1.0 - w) * *o
        };
    }
}
