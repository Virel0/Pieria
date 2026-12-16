//! One subframe of an X96 channel set (ETSI TS 102 114, tables 6-9 and 6-10): its side
//! information, then its subband samples in up to four subsubframes, as many as the core's
//! subframe it goes with has.

use pieria_core::Error;

use super::Set;
use crate::bits::Bits;
use crate::filter64::BANDS;
use crate::header::{CHANNELS, Header};
use crate::huffman;
use crate::sample::{Sample, Step};
use crate::subframe::{PER_SUBSUBFRAME, SLOTS, codes};
use crate::tables::{ADPCM, HIGH_FREQUENCY, JOINT, RMS_6};

/// Each channel's residual subband samples over a frame, by slot and subband: whole numbers,
/// dequantized and predicted in the fixed-point core's arithmetic, which is how ffmpeg's decoder
/// gives them (`docs/observations/dts-extensions.md`), held as `f32` for the filter bank.
pub(crate) type Bands = [[[f32; BANDS]; SLOTS]; CHANNELS];
/// Each channel's last four samples of each subband in the frame before, oldest first.
pub(crate) type History = [[[f32; 4]; BANDS]; CHANNELS];

/// What one channel's side information says.
#[derive(Debug, Clone, Copy)]
struct Side {
    pvq: [Option<u16>; BANDS],
    abits: [u8; BANDS],
    scales: [u32; BANDS],
    joint: [f32; BANDS],
}

impl Default for Side {
    fn default() -> Self {
        Self {
            pvq: [None; BANDS],
            abits: [0; BANDS],
            scales: [0; BANDS],
            joint: [0.0; BANDS],
        }
    }
}

/// Decodes the subframe `r` is at, of `set`, into `out` from slot `at`, `subsubframes` of
/// them; ADPCM prediction takes the frame's first slots from `before`.
pub(crate) fn decode(
    r: &mut Bits<'_>,
    set: &Set,
    core: &Header,
    at: usize,
    subsubframes: usize,
    out: &mut Bands,
    before: &History,
) -> Result<(), Error> {
    let slots = subsubframes * PER_SUBSUBFRAME;
    if at + slots > core.blocks {
        return Err(r.invalid("DTS X96 subframes with more samples than the frame"));
    }
    let side = side(r, set, core)?;
    vectors(r, set, &side, at, slots, out)?;
    for sub in 0..subsubframes {
        let t = at + sub * PER_SUBSUBFRAME;
        for (ch, s) in side.iter().enumerate().take(set.channels) {
            audio(r, set, ch, s, t, out)?;
        }
        if (sub + 1 == subsubframes || core.sync_each) && r.read(16)? != 0xffff {
            return Err(r.invalid("a DTS X96 subsubframe without its DSYNC word"));
        }
    }
    for (ch, s) in side.iter().enumerate().take(set.channels) {
        let (Some(bands), Some(before)) = (out.get_mut(ch), before.get(ch)) else {
            continue;
        };
        for n in set.start..set.end.get(ch).copied().unwrap_or(0) {
            if let Some(index) = s.pvq.get(n).copied().flatten() {
                predict(bands, before, n, at, slots, index);
            }
        }
    }
    joint(set, &side, at..at + slots, out);
    Ok(())
}

/// The coded subbands of channel `ch`.
fn coded(set: &Set, ch: usize) -> std::ops::Range<usize> {
    set.start..set.end.get(ch).copied().unwrap_or(0).max(set.start)
}

/// Reads the side information of every channel (table 6-9).
fn side(r: &mut Bits<'_>, set: &Set, core: &Header) -> Result<[Side; CHANNELS], Error> {
    let mut side = [Side::default(); CHANNELS];
    for (ch, s) in side.iter_mut().enumerate().take(set.channels) {
        for p in s.pvq.get_mut(coded(set, ch)).unwrap_or_default() {
            *p = r.flag()?.then_some(0);
        }
    }
    for s in side.iter_mut().take(set.channels) {
        for p in s.pvq.iter_mut().filter(|p| p.is_some()) {
            *p = Some(r.read(12)? as u16);
        }
    }
    let top = if set.highres { 15 } else { 7 };
    for (ch, s) in side.iter_mut().enumerate().take(set.channels) {
        let bhuff = set.bhuff.get(ch).copied().unwrap_or(7);
        let book = (bhuff < 7)
            .then(|| huffman::abits96(bhuff, set.highres))
            .flatten();
        let mut sum = 0i32;
        for a in s.abits.get_mut(coded(set, ch)).unwrap_or_default() {
            sum = match book {
                Some(book) => sum + book.signed(r)?,
                None => r.read(if set.highres { 4 } else { 3 })? as i32,
            };
            if !(0..=top).contains(&sum) {
                return Err(r.invalid("a DTS X96 bit allocation index past its quantizers"));
            }
            // 6.2.4.6 fills a subband with no bits with random samples, which ffmpeg's decoder
            // does too, so no decoder gives the same samples twice.
            if sum == 0 {
                return Err(r.unsupported("DTS X96 subbands filled with random samples"));
            }
            *a = sum as u8;
        }
    }
    for (ch, s) in side.iter_mut().enumerate().take(set.channels) {
        let shuff = set.shuff.get(ch).copied().unwrap_or(5);
        let mut sum = 0i32;
        for scale in s.scales.get_mut(coded(set, ch)).unwrap_or_default() {
            sum = match huffman::scales(shuff) {
                Some(book) => sum + book.signed(r)?,
                None => r.read(6)? as i32,
            };
            let level = usize::try_from(sum).ok().and_then(|i| RMS_6.get(i));
            *scale = *level.ok_or(r.invalid("a DTS X96 scale factor index past its table"))?;
        }
    }
    joint_scales(r, set, &mut side)?;
    if core.crc_present {
        r.skip(16)?; // SICRC96
    }
    Ok(side)
}

/// Reads the joint intensity code book selectors and scale factors, `JOIN_SHUFF96` and
/// `JOIN_SCALES96`: for each channel with a source, from its own end up to the source's.
fn joint_scales(r: &mut Bits<'_>, set: &Set, side: &mut [Side; CHANNELS]) -> Result<(), Error> {
    let mut books = [0u8; CHANNELS];
    for (ch, book) in books.iter_mut().enumerate().take(set.channels) {
        if set.joint.get(ch).copied().flatten().is_some() {
            *book = r.read(3)? as u8;
            if *book > 5 {
                return Err(r.invalid("a DTS X96 joint scale code book selector past 5"));
            }
        }
    }
    for (ch, s) in side.iter_mut().enumerate().take(set.channels) {
        let Some(source) = set.joint.get(ch).copied().flatten() else {
            continue;
        };
        let from = set.end.get(ch).copied().unwrap_or(0);
        let to = set.end.get(source).copied().unwrap_or(0);
        let book = books.get(ch).copied().unwrap_or(0);
        for scale in s.joint.iter_mut().take(to).skip(from) {
            let index = match huffman::scales(book) {
                Some(b) => b.signed(r)?,
                None => r.read(6)? as i32,
            } + 64;
            let value = usize::try_from(index).ok().and_then(|i| JOINT.get(i));
            *scale =
                *value.ok_or(r.invalid("a DTS X96 joint scale factor index past its table"))?;
        }
    }
    Ok(())
}

/// Reads the vector-quantized subbands' samples (`ABITS96` 1): a 10-bit index for each 16
/// samples, the first 16 elements of the core's high-frequency vector, times the scale factor.
fn vectors(
    r: &mut Bits<'_>,
    set: &Set,
    side: &[Side; CHANNELS],
    at: usize,
    slots: usize,
    out: &mut Bands,
) -> Result<(), Error> {
    for (ch, s) in side.iter().enumerate().take(set.channels) {
        let Some(bands) = out.get_mut(ch) else {
            continue;
        };
        for n in coded(set, ch) {
            if s.abits.get(n) != Some(&1) {
                continue;
            }
            let scale = s.scales.get(n).copied().unwrap_or(0);
            for first in (0..slots).step_by(16) {
                let index = r.read(10)? as usize;
                let elements = HIGH_FREQUENCY.get(index).map_or(&[][..], |v| &v[..16]);
                let slots = bands
                    .iter_mut()
                    .skip(at + first)
                    .take((slots - first).min(16));
                for (slot, &e) in slots.zip(elements) {
                    if let Some(x) = slot.get_mut(n) {
                        *x = i32::vector(e, scale) as f32;
                    }
                }
            }
        }
    }
    Ok(())
}

/// Reads one subsubframe's eight samples of each of channel `ch`'s quantized subbands into
/// slot `t` on, scaled by their quantizers' steps and their scale factors.
fn audio(
    r: &mut Bits<'_>,
    set: &Set,
    ch: usize,
    side: &Side,
    t: usize,
    out: &mut Bands,
) -> Result<(), Error> {
    let Some(bands) = out.get_mut(ch) else {
        return Ok(());
    };
    for n in coded(set, ch) {
        let a96 = side.abits.get(n).copied().unwrap_or(0);
        if a96 < 2 {
            continue;
        }
        // X96's quantizer k is the core's quantizer k − 1 (table 6-8).
        let a = a96 - 1;
        let sel = set
            .sel
            .get(ch)
            .and_then(|s| s.get(usize::from(a) - 1))
            .copied()
            .unwrap_or(0);
        let mut q = [0i32; PER_SUBSUBFRAME];
        codes(r, a, sel, &mut q)?;
        let step = Step::new(a, side.scales.get(n).copied().unwrap_or(0));
        let slots = bands.iter_mut().skip(t).take(PER_SUBSUBFRAME);
        for (slot, &q) in slots.zip(&q) {
            if let Some(x) = slot.get_mut(n) {
                *x = step.apply(q) as f32;
            }
        }
    }
    Ok(())
}

/// Adds to subband `n`'s samples at slots `at` to `at + len` the ADPCM prediction of each from
/// the four before it, by code book entry `index`, the frame's first slots predicted from
/// `before` (C.3.3).
fn predict(
    bands: &mut [[f32; BANDS]; SLOTS],
    before: &[[f32; 4]; BANDS],
    n: usize,
    at: usize,
    len: usize,
    index: u16,
) {
    let c = ADPCM.get(usize::from(index)).copied().unwrap_or_default();
    let history = before.get(n).copied().unwrap_or_default();
    for t in at..at + len {
        let mut earlier = [0i32; 4];
        for (j, e) in earlier.iter_mut().enumerate() {
            let x = match t.checked_sub(j + 1) {
                Some(u) => bands.get(u).and_then(|slot| slot.get(n)),
                None => history.get(t + 3 - j),
            };
            *e = x.copied().unwrap_or(0.0) as i32;
        }
        if let Some(x) = bands.get_mut(t).and_then(|slot| slot.get_mut(n)) {
            *x = i32::predict(*x as i32, c, earlier) as f32;
        }
    }
}

/// Fills the subbands each channel takes from its joint intensity source, slots `range`.
fn joint(set: &Set, side: &[Side; CHANNELS], range: std::ops::Range<usize>, out: &mut Bands) {
    for (ch, s) in side.iter().enumerate().take(set.channels) {
        let Some(source) = set.joint.get(ch).copied().flatten() else {
            continue;
        };
        let from = set.end.get(ch).copied().unwrap_or(0);
        let to = set.end.get(source).copied().unwrap_or(0).max(from);
        for t in range.clone() {
            let Some(&input) = out.get(source).and_then(|c| c.get(t)) else {
                continue;
            };
            let Some(slot) = out.get_mut(ch).and_then(|c| c.get_mut(t)) else {
                continue;
            };
            let bands = slot.iter_mut().zip(input).zip(&s.joint).take(to).skip(from);
            for ((x, source), scale) in bands {
                *x = source * scale;
            }
        }
    }
}

/// Keeps the last four slots of each channel's subbands of a frame of `blocks` slots.
pub(crate) fn keep(out: &Bands, blocks: usize, history: &mut History) {
    let from = blocks.saturating_sub(4);
    for (channel, kept) in out.iter().zip(history.iter_mut()) {
        for (j, slot) in channel.iter().skip(from).take(4).enumerate() {
            for (band, &x) in kept.iter_mut().zip(slot) {
                if let Some(h) = band.get_mut(j) {
                    *h = x;
                }
            }
        }
    }
}
