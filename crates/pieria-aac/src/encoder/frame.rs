//! Coding a frame. [`prepare`] takes its channels' analysis by element (a pair as mid and side
//! where that saves bits, band by band) and its perceptual entropy. Given its bits, [`code`]
//! searches one noise offset for all its channels, the lowest that fits, and writes its elements.
//! Both depend on the frame alone, so frames go through them on several threads; the bits each
//! is given are planned in order (`output.rs`).

use super::analysis::{Analysed, joint};
use super::channel::{self, Coded, info_bits, max_sfb_with};
use super::mdct::SHORT;
use super::quantize::{HIGHEST, LOWEST, QUARTERS, Quantized, Quantizer};
use super::sections::Work;
use super::settings::{Rate, Settings};
use super::writer::Writer;
use crate::program::Element;

/// Bits of the end element.
const END_BITS: u32 = 3;

/// One element of a frame, ready to quantize.
#[derive(Debug, Clone)]
pub(crate) struct Part {
    kind: Element,
    tag: u8,
    /// One channel, or a pair's two.
    channels: Vec<Quantizer>,
    /// A pair's mid/side bands, in the bands' order.
    mid_side: Vec<bool>,
}

/// A frame ready to be given its bits.
#[derive(Debug, Clone)]
pub(crate) struct Prepared {
    parts: Vec<Part>,
    pub(crate) entropy: f32,
}

/// Prepares a frame from its channels' analysis, in the settings' elements' order.
pub(crate) fn prepare(settings: &Settings, analysed: Vec<Analysed>) -> Prepared {
    let mut channels = analysed.into_iter();
    let mut parts = Vec::with_capacity(settings.elements().len());
    let mut tags = [0u8; 3];
    let mut entropy = 0.0;
    for &kind in settings.elements() {
        let tag = match kind {
            Element::Single => &mut tags[0],
            Element::Pair => &mut tags[1],
            Element::Low => &mut tags[2],
        };
        let (Some(first), second) = (
            channels.next(),
            (kind == Element::Pair).then(|| channels.next()),
        ) else {
            break;
        };
        let (coded, mid_side) = match second.flatten() {
            Some(second) => {
                let ([l, r], flags) = joint(first, second);
                (vec![l, r], flags)
            }
            None => (vec![first], Vec::new()),
        };
        entropy += coded.iter().map(Analysed::entropy).sum::<f32>();
        parts.push(Part {
            kind,
            tag: *tag,
            channels: coded.into_iter().map(Quantizer::new).collect(),
            mid_side,
        });
        *tag += 1;
    }
    Prepared { parts, entropy }
}

/// The bits a frame is given: what it should take and the most it can.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Budget {
    pub(crate) target: u32,
    pub(crate) cap: u32,
}

/// A frame coded at one offset: each channel's quantized values and coding, and the bits.
#[derive(Debug, Clone, Default)]
struct Try {
    quantized: Vec<Quantized>,
    /// Each channel's noise energies, by band, where a band is sent as noise.
    noise: Vec<Vec<Option<i32>>>,
    coded: Vec<Coded>,
    /// Each pair's M/S mask field, by element.
    masks: Vec<u8>,
    bits: u32,
}

impl Try {
    fn new(prepared: &Prepared) -> Self {
        let channels: usize = prepared.parts.iter().map(|p| p.channels.len()).sum();
        Self {
            quantized: vec![
                Quantized {
                    values: [0; 1024],
                    exponents: Vec::new(),
                    most: Vec::new(),
                };
                channels
            ],
            noise: vec![Vec::new(); channels],
            coded: Vec::with_capacity(channels),
            masks: vec![0; prepared.parts.len()],
            bits: 0,
        }
    }

    /// Quantizes and codes every channel at `offset`, counting the bits.
    fn at(&mut self, prepared: &Prepared, offset: i32, work: &mut Work) {
        self.coded.clear();
        self.bits = END_BITS;
        let mut slots = self.quantized.iter_mut().zip(self.noise.iter_mut());
        for (part, mask) in prepared.parts.iter().zip(self.masks.iter_mut()) {
            let mut quantized: Vec<(&mut Quantized, &mut Vec<Option<i32>>)> = Vec::with_capacity(2);
            for q in &part.channels {
                let Some((slot, noise)) = slots.next() else {
                    return;
                };
                // A pair's second channel follows the first's noise bands where they are coded
                // as mid and side.
                let lead = quantized
                    .first()
                    .map(|(_, n)| (n.as_slice(), part.mid_side.as_slice()));
                q.at_with(offset, slot, noise, lead);
                quantized.push((slot, noise));
            }
            let top = part
                .channels
                .iter()
                .zip(&quantized)
                .map(|(c, (q, n))| max_sfb_with(&c.analysed.bands, q, n))
                .max()
                .unwrap_or(0);
            self.bits += 3 + 4;
            for (c, (q, n)) in part.channels.iter().zip(&quantized) {
                let a = &c.analysed;
                let mut coded = channel::code_with(a.info, &a.bands, q, n, top, work);
                coded.tns = a.tns.below(top);
                coded.bits += coded.tns.bits(a.info.sequence == SHORT);
                self.bits += coded.bits;
                self.coded.push(coded);
            }
            let info = part.channels.first().map(|c| c.analysed.info);
            let info_bits = info.map_or(0, |mut i| {
                i.max_sfb = top;
                info_bits(&i)
            });
            if part.kind == Element::Pair {
                let bands = part.channels.first().map_or(&[][..], |c| &c.analysed.bands);
                let coded = bands
                    .iter()
                    .zip(&part.mid_side)
                    .filter(|(b, _)| usize::from(b.band) < top);
                let (count, set) = coded.fold((0, 0), |(n, s), (_, &f)| (n + 1, s + u32::from(f)));
                *mask = match set {
                    0 => 0,
                    s if s == count => 2,
                    _ => 1,
                };
                self.bits += 1 + info_bits + 2 + if *mask == 1 { count } else { 0 };
            } else {
                self.bits += info_bits;
            }
        }
    }
}

/// Codes a prepared frame within its budget, starting the search from offset `hint`: gives its
/// elements, which the end element is still to follow, and the offset taken.
pub(crate) fn code(
    settings: &Settings,
    prepared: &Prepared,
    budget: Budget,
    hint: i32,
) -> (Writer, i32) {
    let mut work = Work::default();
    let mut now = Try::new(prepared);
    let mut best = Try::new(prepared);
    let limit = match settings.rate {
        Rate::Quality(q) => {
            let offset = quality_offset(q);
            now.at(prepared, offset, &mut work);
            if now.bits <= budget.cap {
                return (write(prepared, &now), offset);
            }
            budget.cap
        }
        Rate::Constant(_) | Rate::Average(_) => budget.target,
    };
    let (fit, offset) = search(prepared, limit, hint, &mut now, &mut best, &mut work);
    let chosen = if fit { &best } else { &now };
    (write(prepared, chosen), offset)
}

/// Searches for the lowest offset whose bits fit `limit`, from `hint`: each next try where a
/// straight line through what's known puts the limit, each step of offset (four quarters) first
/// taken to cost about a quarter of a bit for every value that isn't zero, until two tries
/// bracket the limit.
/// Gives whether any fit (then in `best`; otherwise the highest offset's try is in `now`) and the
/// offset.
fn search(
    prepared: &Prepared,
    limit: u32,
    hint: i32,
    now: &mut Try,
    best: &mut Try,
    work: &mut Work,
) -> (bool, i32) {
    let mut fit: Option<(i32, u32)> = None;
    let mut miss: Option<(i32, u32)> = None;
    let mut x = hint.clamp(LOWEST, HIGHEST);
    for _ in 0..64 {
        now.at(prepared, x, work);
        let bits = now.bits;
        let nonzero: usize = now
            .quantized
            .iter()
            .map(|q| q.values.iter().filter(|&&v| v != 0).count())
            .sum();
        let slope = (0.25 * nonzero as f32 / QUARTERS as f32).max(1.0);
        if bits <= limit {
            if fit.is_none_or(|f| x < f.0) {
                fit = Some((x, bits));
                std::mem::swap(now, best);
            }
        } else if miss.is_none_or(|m| x > m.0) {
            miss = Some((x, bits));
        }
        x = match (miss, fit) {
            (Some((m, _)), Some((f, _))) if f - m <= 1 => break,
            (None, Some((f, _))) if f == LOWEST => break,
            (Some((m, _)), None) if m == HIGHEST => break,
            (Some((m, mb)), Some((f, fb))) => {
                let span = (mb - fb).max(1) as f32;
                let guess = m + ((mb - limit) as f32 * (f - m) as f32 / span).ceil() as i32;
                guess.clamp(m + 1, f - 1)
            }
            (None, Some((f, fb))) => f - (((limit - fb) as f32 / slope) as i32).max(1),
            (Some((m, mb)), None) => m + (((mb - limit) as f32 / slope).ceil() as i32).max(1),
            (None, None) => break,
        }
        .clamp(LOWEST, HIGHEST);
    }
    match fit {
        Some((x, _)) => (true, x),
        None => (false, HIGHEST),
    }
}

/// The offset a quality codes at: quality 2 at the masking thresholds, each step 1.5 dB.
fn quality_offset(quality: u8) -> i32 {
    QUARTERS * (2 * i32::from(quality) - 4)
}

/// Writes the frame's elements as `chosen` coded them.
fn write(prepared: &Prepared, chosen: &Try) -> Writer {
    let mut w = Writer::default();
    let mut channels = chosen.coded.iter().zip(&chosen.quantized);
    for (part, &mask) in prepared.parts.iter().zip(&chosen.masks) {
        let id = match part.kind {
            Element::Single => 0,
            Element::Pair => 1,
            Element::Low => 3,
        };
        w.put(id, 3);
        w.put(u32::from(part.tag), 4);
        let pair = part.kind == Element::Pair;
        let mut first = true;
        for c in &part.channels {
            let Some((coded, q)) = channels.next() else {
                break;
            };
            if pair && first {
                w.put(1, 1);
                channel::write_info(&mut w, &coded.info);
                write_mask(&mut w, part, mask, coded.info.max_sfb);
            }
            channel::write(&mut w, coded, &c.analysed.bands, q, !pair);
            first = false;
        }
    }
    w
}

/// Writes a pair's M/S mask field, and with a mask of 1 a flag for each coded band.
fn write_mask(w: &mut Writer, part: &Part, mask: u8, max_sfb: usize) {
    w.put(u32::from(mask), 2);
    if mask != 1 {
        return;
    }
    let bands = part.channels.first().map_or(&[][..], |c| &c.analysed.bands);
    for (b, &flag) in bands.iter().zip(&part.mid_side) {
        if usize::from(b.band) < max_sfb {
            w.put(u32::from(flag), 1);
        }
    }
}
