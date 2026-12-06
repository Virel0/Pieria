//! Coding a frame, in three steps. [`prepare`] takes its granules' analysis: mid/side or
//! left/right, and each granule and channel's needs, and its perceptual entropy. A [`Planner`]
//! then gives each frame of a batch its bits, in order, from the reservoir the batch starts with
//! and how hard each frame is against the ones before. [`quantize`] searches one noise offset for
//! all a frame's granules and channels that fits its bits, and finds the scale factors the
//! second granule shares with the first. The first and last steps depend on the frame alone, so
//! frames go through them on several threads; [`Output`] writes the frames in order.

use pieria_core::Error;

use super::analysis::{Analysed, mid_side};
use super::granule::Coded;
use super::packer::Packer;
use super::quantize::{HIGHEST, Input, LOWEST, Quantizer};
use super::scalefac;
use super::settings::{Rate, Settings, Stereo};
use super::syntax::{self, Frame, header, side_info, switched};
use super::writer::Writer;
use crate::tables::scale::{LONG_EDGES, SCFSI_BANDS};

/// The most bits a granule and channel holds: `part2_3_length` has 12 bits.
const GRANULE_BITS: u32 = 4095;

/// How strongly a frame's bits follow its perceptual entropy against the average.
const FOLLOW: f32 = 0.5;

/// A frame ready to be given its bits.
#[derive(Debug, Clone)]
pub(crate) struct Prepared {
    /// By granule, then channel.
    quantizers: Vec<Quantizer>,
    mid_side: bool,
    pub(crate) entropy: f32,
}

/// Chooses mid/side or left/right for a frame's granules (by granule, then channel) and finds
/// each one's needs.
pub(crate) fn prepare(settings: &Settings, mut granules: Vec<[Analysed; 2]>) -> Prepared {
    let channels = usize::from(settings.channels);
    let mut mid_side_on = false;
    if channels == 2 && settings.stereo == Stereo::Joint {
        mid_side_on = choose_mid_side(&granules);
        if mid_side_on {
            for g in &mut granules {
                let [l, r] = &*g;
                *g = mid_side(l, r);
            }
        }
    }
    let edges = LONG_EDGES
        .get(settings.rate_table())
        .unwrap_or(&LONG_EDGES[0]);
    let mut entropy = 0.0;
    let mut quantizers = Vec::with_capacity(granules.len() * channels);
    for g in granules {
        for a in g.into_iter().take(channels) {
            entropy += a.entropy();
            let block_type = a.bands.block_type;
            quantizers.push(Quantizer::new(Input {
                xr: a.xr,
                bands: a.bands,
                lsf: settings.lsf(),
                edges,
                switched: switched(settings, block_type),
            }));
        }
    }
    Prepared {
        quantizers,
        mid_side: mid_side_on,
        entropy,
    }
}

/// The bits a frame is given: its bit rate index and padding, what its granules should take,
/// and the most they can.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Budget {
    pub(crate) index: u8,
    padded: bool,
    pub(crate) target: u32,
    pub(crate) cap: u32,
}

/// Gives frames their bits in order.
#[derive(Debug)]
pub(crate) struct Planner {
    settings: Settings,
    /// The frames' average perceptual entropy so far.
    average: f32,
    /// Frames planned.
    index: u64,
}

impl Planner {
    pub(crate) fn new(settings: Settings) -> Self {
        Self {
            settings,
            average: 0.0,
            index: 0,
        }
    }

    /// The budgets of the next frames, of perceptual entropy `entropy` each, the first able to
    /// reach back `available` bytes of the reservoir. Each later frame is planned as if the one
    /// before took its target, so whatever a frame leaves unused only adds to the reservoir.
    pub(crate) fn plan(&mut self, entropy: &[f32], available: usize) -> Vec<Budget> {
        let s = self.settings;
        let fixed = 8 * (4 + s.side_bytes()) as u32;
        let reach = 8 * s.reach() as u32;
        let mut reservoir = 8 * available.min(s.reach()) as u32;
        let mut out = Vec::with_capacity(entropy.len());
        for &e in entropy {
            let budget = match s.rate {
                Rate::Constant(bits) => {
                    let index = s.bitrate_index(bits).unwrap_or(1);
                    let padded = s.padded(index, self.index);
                    let own = 8 * (s.frame_bytes(index) + usize::from(padded)) as u32 - fixed;
                    self.average = if self.index == 0 {
                        e
                    } else {
                        0.9 * self.average + 0.1 * e
                    };
                    let ratio = if self.average > 0.0 {
                        (e / self.average).powf(FOLLOW).clamp(0.5, 2.0)
                    } else {
                        1.0
                    };
                    let most = own + reservoir;
                    // Bits the reservoir can't keep are spent rather than lost.
                    let least = most.saturating_sub(reach);
                    let target = ((own as f32 * ratio) as u32).clamp(least, most);
                    // Whole bytes: a frame's main data ends at a byte.
                    reservoir = ((most - target) / 8 * 8).min(reach);
                    Budget {
                        index,
                        padded,
                        target,
                        cap: most,
                    }
                }
                Rate::Quality(_) => {
                    // The largest frame's room, from no reservoir: the bit rate is chosen once
                    // the bits are known, and whatever reservoir there is then lowers it.
                    let own = 8 * s.frame_bytes(14) as u32 - fixed;
                    Budget {
                        index: 14,
                        padded: false,
                        target: own,
                        cap: own,
                    }
                }
            };
            out.push(budget);
            self.index += 1;
        }
        out
    }
}

/// Quantizes a prepared frame within its budget: one offset for all its granules and channels,
/// the lowest whose bits fit the target (or, for a quality, the quality's own offset if that
/// fits), each granule and channel within 4095 bits.
pub(crate) fn quantize(
    settings: &Settings,
    prepared: &Prepared,
    budget: Budget,
    hint: i32,
) -> Frame {
    let channels = usize::from(settings.channels);
    let (offset, coded) = search(settings, &prepared.quantizers, budget, hint);
    let mut frame = Frame {
        offset,
        mid_side: prepared.mid_side,
        index: budget.index,
        padded: budget.padded,
        ..Frame::default()
    };
    frame.granules = coded
        .chunks(channels)
        .map(|c| {
            let mut pair = [Coded::default(), Coded::default()];
            for (slot, c) in pair.iter_mut().zip(c) {
                *slot = c.clone();
            }
            pair
        })
        .collect();
    if !settings.lsf() {
        share_scale_factors(&mut frame, channels);
    }
    frame
}

/// The search [`quantize`] makes from offset `hint`, its result's Huffman regions laid out at
/// their best, and the offset it took.
fn search(
    settings: &Settings,
    quantizers: &[Quantizer],
    budget: Budget,
    hint: i32,
) -> (i32, Vec<Coded>) {
    // The first try finds each long block's best cut of its Huffman regions; later tries keep
    // it, and the result is cut at its best again at the end, which never takes more bits.
    let mut cuts: Vec<Option<(u8, u8)>> = vec![None; quantizers.len()];
    // Each try fills `now`; the lowest offset that fits is kept in `best`.
    let mut now: Vec<Coded> = vec![Coded::default(); quantizers.len()];
    let mut best: Vec<Coded> = now.clone();
    let mut at = |offset: i32, out: &mut Vec<Coded>| {
        for ((q, cut), slot) in quantizers.iter().zip(cuts.iter_mut()).zip(out.iter_mut()) {
            *slot = q.at(offset, *cut);
            if cut.is_none() && slot.block_type == 0 {
                *cut = Some((slot.region0_count, slot.region1_count));
            }
            if slot.bits() > GRANULE_BITS {
                *slot = q.fit_bits(offset, GRANULE_BITS, offset, *cut).1;
            }
        }
    };
    let total = |c: &[Coded]| c.iter().map(Coded::bits).sum::<u32>();
    let limit = match settings.rate {
        Rate::Quality(q) => {
            let offset = quality_offset(q);
            at(offset, &mut now);
            if total(&now) <= budget.cap {
                return (offset, finish(quantizers, now));
            }
            budget.cap
        }
        Rate::Constant(_) => budget.target,
    };
    // From the hint, each next try where a straight line through what's known puts the
    // limit: each step of offset costs about a quarter of a bit for every value that isn't
    // zero, until two tries bracket the limit and the line through them takes over.
    let mut fit: Option<(i32, u32)> = None;
    let mut miss: Option<(i32, u32)> = None;
    let mut x = hint.clamp(LOWEST, HIGHEST);
    for _ in 0..64 {
        at(x, &mut now);
        let bits = total(&now);
        let nonzero: usize = now
            .iter()
            .map(|g| g.values.iter().filter(|&&v| v != 0).count())
            .sum();
        let slope = (0.25 * nonzero as f32).max(4.0);
        if bits <= limit {
            if fit.is_none_or(|f| x < f.0) {
                fit = Some((x, bits));
                std::mem::swap(&mut now, &mut best);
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
        Some((x, _)) => (x, finish(quantizers, best)),
        // Nothing fits even at the highest offset: its try, the last made.
        None => (HIGHEST, finish(quantizers, now)),
    }
}

/// Lays out each granule's Huffman regions at their best.
fn finish(quantizers: &[Quantizer], mut coded: Vec<Coded>) -> Vec<Coded> {
    for (q, c) in quantizers.iter().zip(&mut coded) {
        q.lay_out(c, None);
    }
    coded
}

/// The offset a quality codes at: quality 4 at the masking thresholds, each step 1.5 dB.
fn quality_offset(quality: u8) -> i32 {
    2 * (i32::from(quality) - 4) + 8
}

/// Whether mid/side costs less than left/right over the frame's granules, by perceptual
/// entropy; only where every granule's two channels have the same block type.
fn choose_mid_side(granules: &[[Analysed; 2]]) -> bool {
    let (mut lr, mut ms) = (0.0f32, 0.0f32);
    for [l, r] in granules {
        if l.bands.block_type != r.bands.block_type {
            return false;
        }
        lr += l.entropy() + r.entropy();
        let [m, s] = mid_side(l, r);
        ms += m.entropy() + s.entropy();
    }
    ms < lr
}

/// MPEG-1: marks the long bands' groups whose scale factors the second granule of a channel
/// has the same as the first (both long), and leaves them out of its bits.
fn share_scale_factors(frame: &mut Frame, channels: usize) {
    let [first, second] = frame.granules.as_mut_slice() else {
        return;
    };
    for ((a, b), scfsi) in first
        .iter()
        .zip(second.iter_mut())
        .zip(frame.scfsi.iter_mut())
        .take(channels)
    {
        if a.block_type == 2 || b.block_type == 2 {
            continue;
        }
        let mut flags = 0u8;
        for (group, pair) in SCFSI_BANDS.windows(2).enumerate() {
            let [lo, hi] = *pair else { continue };
            if a.long.get(lo..hi) == b.long.get(lo..hi) {
                flags |= 8 >> group;
            }
        }
        if flags != 0 {
            scalefac::mpeg1(b, flags);
            *scfsi = flags;
        }
    }
}

/// Writes frames in order and places them in the reservoir.
#[derive(Debug)]
pub(crate) struct Output {
    settings: Settings,
    packer: Packer,
    /// Frames written.
    frames: u64,
    /// Bytes of head and main data, reused.
    head: Vec<u8>,
    main: Vec<u8>,
}

impl Output {
    pub(crate) fn new(settings: Settings) -> Self {
        Self {
            settings,
            packer: Packer::new(settings.reach()),
            frames: 0,
            head: Vec::new(),
            main: Vec::new(),
        }
    }

    /// Frames written so far.
    pub(crate) fn frames(&self) -> u64 {
        self.frames
    }

    /// The reservoir bytes the next frame can reach back.
    pub(crate) fn available(&self) -> usize {
        self.packer.available()
    }

    /// Writes the frame's header, side information and main data, and places it in the
    /// reservoir, handing every frame it finishes to `each`.
    pub(crate) fn write(
        &mut self,
        frame: &Frame,
        each: &mut impl FnMut(&[u8]) -> Result<(), Error>,
    ) -> Result<(), Error> {
        let s = self.settings;
        let mut main = Writer::into(std::mem::take(&mut self.main));
        syntax::main_data(&mut main, &s, frame);
        let data = main.finish();
        let begin = self.packer.available();
        let room = |i: u8| begin + s.frame_bytes(i) - 4 - s.side_bytes();
        // For a quality, the lowest bit rate whose frame holds the data.
        let (index, padded) = match s.rate {
            Rate::Quality(_) => (
                (1..=14u8).find(|&i| room(i) >= data.len()).unwrap_or(14),
                false,
            ),
            Rate::Constant(_) => (frame.index, frame.padded),
        };
        let area = s.frame_bytes(index) + usize::from(padded) - 4 - s.side_bytes();
        let mut head = Writer::into(std::mem::take(&mut self.head));
        for byte in header(&s, index, padded, frame.mid_side) {
            head.put(u32::from(byte), 8);
        }
        side_info(&mut head, &s, begin, frame);
        let head = head.finish();
        let pushed = self.packer.push(&head, area, &data, each);
        self.head = head;
        self.main = data;
        self.frames += 1;
        pushed
    }

    /// Hands out the frames still in the reservoir.
    pub(crate) fn finish(
        &mut self,
        each: &mut impl FnMut(&[u8]) -> Result<(), Error>,
    ) -> Result<(), Error> {
        self.packer.finish(each)
    }
}
