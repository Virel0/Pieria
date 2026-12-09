//! Parametric stereo's two channels, as `docs/observations/aac-ps-mix.md` measured them: each
//! hybrid band and whole subband of each channel is a mix of the mono signal and the
//! decorrelated one, set per parameter band by its IID and ICC values and turned by its IPD
//! and OPD. The mixes move linearly from slot to slot, from the last envelope's to each
//! envelope's, which they reach at its last slot; at the stream's start they move from
//! silence.
//!
//! [`Stereo`] carries what ffmpeg carries from frame to frame: the low subbands' last slots for
//! the hybrid filters, the decorrelator, each envelope row's mixes, the last mixes, and the
//! phases' history. A change between the 20- and 34-band grids restarts the decorrelator and
//! the history and carries the last mixes over.

use crate::ps::decorrelate::Decorrelator;
use crate::ps::hybrid::{Hybrid, MAX_HYBRID, MAX_SPLIT, REACH, Split, hybrid_band, subband_band};
use crate::ps::{Frame, MAX_BANDS, MAX_ENVELOPES, Phases, Refusal};
use crate::sbr::qmf::{Complex, SLOTS, SUBBANDS};
use crate::tables::{PS_MIX_CONJUGATE_20, PS_MIX_CONJUGATE_34};

mod lanes;
mod maps;
mod steps;

use lanes::Ramp;
pub(crate) use lanes::mix_twin;
use maps::{Values, carry, grid, phase_bands, values};
use steps::{apply, conj, envelopes, matrix, scale, smooth};

/// One channel's shares of the mono and decorrelated signals.
type Row = [Complex; 2];
/// A band's mix: the left channel's row, then the right's.
type Mix = [Row; 2];
/// Slots of subbands.
pub type Slots = [[Complex; SUBBANDS]; SLOTS];

const ZERO: Complex = Complex { re: 0.0, im: 0.0 };
const ONE: Complex = Complex { re: 1.0, im: 0.0 };
const ZERO_MIX: Mix = [[ZERO; 2]; 2];

/// Two channels from the mono SBR output, frame by frame.
#[derive(Debug, Clone)]
pub struct Stereo {
    split: Split,
    hybrid: Hybrid,
    decorrelator: Decorrelator,
    /// The split subbands' last slots before the next frame.
    lookback: [[Complex; MAX_SPLIT]; REACH],
    /// Each envelope row's last mixes; their imaginary parts stay where IPD and OPD don't
    /// write them.
    targets: [[Mix; MAX_BANDS]; MAX_ENVELOPES],
    /// The last envelope's mixes, where the next one starts.
    previous: [Mix; MAX_BANDS],
    /// Each band's last two IPD and OPD phasors.
    history: [[[Complex; 2]; 2]; MAX_BANDS],
    phases: bool,
    /// The last frame mixed, which a frame without data mixes again; None after a refused one.
    last: Option<Frame>,
    /// The envelopes the last frame read held, a refused one's coded envelopes included.
    held: usize,
    /// The envelopes the frame read before that held: each frame mixed starts from that
    /// envelope row's last mixes.
    held_before: usize,
    /// The mixes the last frame started from: where a frame starts when the frame read
    /// before the last one held no envelope row, as at the stream's start.
    begun: [Mix; MAX_BANDS],
    /// The grid of the last frame read whole, mixed or not: 34 or 20.
    read_grid: usize,
    /// The grid of the frame read whole before it. The two differing is a move between the
    /// grids, which a frame mixed again after it makes again.
    grid_before: usize,
    /// The working buffers, kept from frame to frame; None until the first frame mixes.
    work: Option<Box<Work>>,
}

/// The working buffers of one frame: the split subbands with 6 slots either side, the hybrid
/// bands, their decorrelated signal, and the decorrelated subbands.
#[derive(Debug, Clone)]
struct Work {
    low: [[Complex; MAX_SPLIT]; SLOTS + 2 * REACH],
    bands: [[Complex; MAX_HYBRID]; SLOTS],
    decorrelated: [[Complex; MAX_HYBRID]; SLOTS],
    subbands: Slots,
}

#[cfg(test)]
thread_local! {
    /// How many working buffers this thread made, for the test that they're kept.
    static MADE: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

impl Default for Work {
    fn default() -> Self {
        #[cfg(test)]
        MADE.with(|m| m.set(m.get() + 1));
        Self {
            low: [[ZERO; MAX_SPLIT]; SLOTS + 2 * REACH],
            bands: [[ZERO; MAX_HYBRID]; SLOTS],
            decorrelated: [[ZERO; MAX_HYBRID]; SLOTS],
            subbands: [[ZERO; SUBBANDS]; SLOTS],
        }
    }
}

impl Default for Stereo {
    fn default() -> Self {
        Self {
            split: Split::Twenty,
            hybrid: Hybrid::new(Split::Twenty),
            decorrelator: Decorrelator::new(Split::Twenty),
            lookback: [[ZERO; MAX_SPLIT]; REACH],
            targets: [[ZERO_MIX; MAX_BANDS]; MAX_ENVELOPES],
            previous: [ZERO_MIX; MAX_BANDS],
            history: [[[ONE; 2]; 2]; MAX_BANDS],
            phases: false,
            last: None,
            held: 0,
            held_before: 0,
            begun: [ZERO_MIX; MAX_BANDS],
            read_grid: maps::TWENTY,
            grid_before: maps::TWENTY,
            work: None,
        }
    }
}

impl Stereo {
    /// Silence before the first frame.
    pub fn new() -> Self {
        Self::default()
    }

    /// Mixes one frame: `frame` its parametric stereo data as [`crate::ps::Reader`] read it;
    /// `mono` the mono SBR output's slots; `lookahead` the split subbands' next 6 slots, the
    /// next frame's first.
    pub fn frame(
        &mut self,
        frame: &Frame,
        mono: &Slots,
        lookahead: &[[Complex; MAX_SPLIT]; REACH],
        left: &mut Slots,
        right: &mut Slots,
    ) {
        self.frame_on::<false>(frame, mono, lookahead, left, right);
    }

    /// [`Stereo::frame`] inlined into its caller; where `WIDE`, a caller compiled for AVX2
    /// (`crate::simd`), each envelope mixes its bands and subbands side by side in lanes
    /// (`mix/lanes.rs`), with the same bits.
    #[inline(always)]
    pub(crate) fn frame_on<const WIDE: bool>(
        &mut self,
        frame: &Frame,
        mono: &Slots,
        lookahead: &[[Complex; MAX_SPLIT]; REACH],
        left: &mut Slots,
        right: &mut Slots,
    ) {
        self.held_before = self.held;
        self.held = frame.held();
        self.start();
        self.note_read(&frame.header);
        let grid = self.read_grid;
        self.set_split(Split::for_bands(grid), grid);
        self.begun = self.previous;
        match frame.phases {
            Phases::Read => self.phases = true,
            Phases::Off => self.phases = false,
            Phases::Kept => {}
        }
        self.last = Some(*frame);
        self.mix::<WIDE>(frame, grid, mono, lookahead, [left, right]);
    }

    /// Mixes a frame whose SBR data carries no parametric stereo data, as ffmpeg does: the
    /// last frame's envelopes and values again, IPD and OPD smoothed on, but starting from the
    /// mixes of the envelope row the frame before it ended on. Before any frame mixed it
    /// does nothing and says so: false, and the mono signal passes, as [`Stereo::bypass`].
    pub fn repeat(
        &mut self,
        mono: &Slots,
        lookahead: &[[Complex; MAX_SPLIT]; REACH],
        left: &mut Slots,
        right: &mut Slots,
    ) -> bool {
        self.repeat_on::<false>(mono, lookahead, left, right)
    }

    /// [`Stereo::repeat`] inlined into its caller, mixing as [`Stereo::frame_on`] does.
    #[inline(always)]
    pub(crate) fn repeat_on<const WIDE: bool>(
        &mut self,
        mono: &Slots,
        lookahead: &[[Complex; MAX_SPLIT]; REACH],
        left: &mut Slots,
        right: &mut Slots,
    ) -> bool {
        let Some(frame) = self.last else {
            return false;
        };
        self.start();
        let grid = self.read_grid;
        if self.grid_before != self.read_grid {
            self.previous = carry(&self.previous, grid);
            self.begun = self.previous;
            self.restart(self.split);
        }
        self.mix::<WIDE>(&frame, grid, mono, lookahead, [left, right]);
        true
    }

    /// Mixes a frame's slots into `out`, left then right.
    #[inline(always)]
    fn mix<const WIDE: bool>(
        &mut self,
        frame: &Frame,
        grid: usize,
        mono: &Slots,
        lookahead: &[[Complex; MAX_SPLIT]; REACH],
        out: [&mut Slots; 2],
    ) {
        // Taken out for the frame and put back: allocated once, at the first frame.
        let mut work = self.work.take().unwrap_or_default();
        for (i, slot) in work.low.iter_mut().enumerate() {
            let source = if i < REACH {
                self.lookback.get(i).copied()
            } else if let Some(s) = mono.get(i - REACH) {
                s.first_chunk::<MAX_SPLIT>().copied()
            } else {
                lookahead.get(i - REACH - SLOTS).copied()
            };
            *slot = source.unwrap_or([ZERO; MAX_SPLIT]);
        }
        self.hybrid.analysis(&work.low, &mut work.bands);
        let Work {
            bands,
            decorrelated,
            subbands,
            ..
        } = &mut *work;
        if WIDE {
            crate::simd::decorrelate(&mut self.decorrelator, bands, mono, decorrelated, subbands);
        } else {
            self.decorrelator.slots(bands, mono, decorrelated, subbands);
        }
        let signals = Signals {
            mono,
            bands,
            decorrelated,
            subbands,
            hybrid_bands: std::array::from_fn(|j| hybrid_band(grid, j) as u8),
            subband_bands: std::array::from_fn(|k| subband_band(grid, k) as u8),
            conjugated: {
                let conjugate: &[u8] = match self.split {
                    Split::ThirtyFour => &PS_MIX_CONJUGATE_34,
                    _ => &PS_MIX_CONJUGATE_20,
                };
                std::array::from_fn(|j| conjugate.contains(&(j as u8)))
            },
        };
        let [left, right] = out;
        let (spans, count) = envelopes(frame);
        for (e, &(first, last)) in spans.iter().take(count).enumerate() {
            let target = self.target(e, &values(frame, e, grid), frame, grid);
            let ramp = WIDE.then(|| {
                let hybrid = self.hybrid.split().hybrid_bands();
                Ramp::new(&self.previous, &target, &signals, hybrid, !self.phases)
            });
            for slot in first..=last {
                let t = (slot - first + 1) as f32 / (last - first + 1) as f32;
                match &ramp {
                    Some(ramp) => self.mix_slot_lanes(slot, t, ramp, &signals, left, right),
                    None => self.mix_slot(slot, t, &target, &signals, left, right),
                }
            }
            self.previous = target;
        }
        for (keep, slot) in self
            .lookback
            .iter_mut()
            .zip(mono.iter().skip(SLOTS - REACH))
        {
            *keep = slot.first_chunk::<MAX_SPLIT>().copied().unwrap_or_default();
        }
        self.work = Some(work);
    }

    /// Passes the mono signal to both channels and leaves every state as it was, as ffmpeg
    /// does for a frame whose parametric stereo data it refuses, and for frames before any
    /// header; [`Stereo::refused`] notes what such a frame leaves for the frames after it.
    pub fn bypass(&mut self, mono: &Slots, left: &mut Slots, right: &mut Slots) {
        *left = *mono;
        *right = *mono;
    }

    /// Notes a frame the reader refused, which passes the mono signal ([`Stereo::bypass`]):
    /// frames without data after it pass it too, until a frame mixes. What it leaves, as
    /// ffmpeg keeps it: the envelopes it counts for where later frames start, and IPD and OPD
    /// turned on or off.
    pub fn refused(&mut self, refusal: Refusal) {
        self.last = None;
        if let Some(header) = refusal.header {
            self.note_read(&header);
        }
        if let Some(n) = refusal.envelopes {
            self.held_before = self.held;
            self.held = n;
        }
        match refusal.phases {
            Phases::Read => self.phases = true,
            Phases::Off => self.phases = false,
            Phases::Kept => {}
        }
    }

    /// Starts a frame from the last mixes of the envelope row the frame read before the last
    /// one ended on: the last frame's last envelope, unless the last frame was mixed again or
    /// refused.
    fn start(&mut self) {
        if let Some(row) = self
            .held_before
            .checked_sub(1)
            .and_then(|e| self.targets.get(e))
        {
            self.begun = *row;
        }
        self.previous = self.begun;
    }

    /// Notes the grid of a frame read whole: 34 bands when its IID or ICC, coded, has 34, else
    /// 20; with neither coded, the grid stays.
    fn note_read(&mut self, header: &crate::ps::Header) {
        self.grid_before = self.read_grid;
        if header.iid.is_some() || header.icc.is_some() {
            self.read_grid = grid(header);
        }
    }

    /// Moves to `split` on `grid` when the frames read moved between the grids: the
    /// decorrelator and the phases' history start again, and the last mixes move to the new
    /// grid. When they didn't but the grid isn't the one last mixed (the move came in frames
    /// read but not mixed), the split changes with every state kept as it is.
    fn set_split(&mut self, split: Split, grid: usize) {
        if self.grid_before != self.read_grid {
            self.previous = carry(&self.previous, grid);
            self.restart(split);
        } else if self.split != split {
            self.split = split;
            self.hybrid = Hybrid::new(split);
            self.decorrelator.resplit(split);
        }
    }

    /// Starts the decorrelator and the phases' history again for `split`.
    fn restart(&mut self, split: Split) {
        self.split = split;
        self.hybrid = Hybrid::new(split);
        self.decorrelator = Decorrelator::new(split);
        self.history = [[[ONE; 2]; 2]; MAX_BANDS];
    }

    /// Envelope row `e`'s mixes for `values`: each band's IID and ICC mix, turned by its
    /// smoothed IPD and OPD while they are on; while off only the real parts are written.
    fn target(
        &mut self,
        e: usize,
        values: &Values,
        frame: &Frame,
        grid: usize,
    ) -> [Mix; MAX_BANDS] {
        let fine = frame.header.iid.is_some_and(|m| m >= 3);
        let family = usize::from(frame.header.icc.is_some_and(|m| m >= 3));
        let turned = if self.phases { phase_bands(grid) } else { 0 };
        let mut rows = self
            .targets
            .get(e)
            .copied()
            .unwrap_or([ZERO_MIX; MAX_BANDS]);
        let bands = rows
            .iter_mut()
            .zip(&mut self.history)
            .enumerate()
            .take(grid);
        for (b, (mix, history)) in bands {
            let at = |v: &[i32; MAX_BANDS]| v.get(b).copied().unwrap_or(0);
            let h = matrix(fine, family, at(&values.iid), at(&values.icc));
            if b < turned {
                let [l, r] = smooth(history, at(&values.ipd), at(&values.opd));
                let [lm, ld, rm, rd] = h;
                *mix = [[scale(l, lm), scale(l, ld)], [scale(r, rm), scale(r, rd)]];
            } else {
                for (c, &h) in mix.iter_mut().flatten().zip(&h) {
                    c.re = h;
                }
            }
        }
        if let Some(t) = self.targets.get_mut(e) {
            *t = rows;
        }
        rows
    }

    /// Mixes one slot, `t` of the way from the last mixes to `target`.
    #[allow(clippy::too_many_arguments)]
    fn mix_slot(
        &self,
        slot: usize,
        t: f32,
        target: &[Mix; MAX_BANDS],
        s: &Signals<'_>,
        left: &mut Slots,
        right: &mut Slots,
    ) {
        let real = !self.phases;
        let step = |from: &Mix, to: &Mix| -> Mix {
            let mut m = ZERO_MIX;
            for ((o, f), g) in m
                .iter_mut()
                .flatten()
                .zip(from.iter().flatten())
                .zip(to.iter().flatten())
            {
                o.re = f.re + (g.re - f.re) * t;
                o.im = if real { 0.0 } else { f.im + (g.im - f.im) * t };
            }
            m
        };
        // Every band's at once, in one loop the compiler can run on vectors; those past the
        // grid's aren't read.
        let mut now = [ZERO_MIX; MAX_BANDS];
        let values = now.as_flattened_mut().as_flattened_mut().iter_mut();
        let ends = self.previous.as_flattened().as_flattened().iter();
        let ends = ends.zip(target.as_flattened().as_flattened());
        for (o, (f, g)) in values.zip(ends) {
            o.re = f.re + (g.re - f.re) * t;
            o.im = if real { 0.0 } else { f.im + (g.im - f.im) * t };
        }
        let (Some(l), Some(r)) = (left.get_mut(slot), right.get_mut(slot)) else {
            return;
        };
        let mut joined = [[ZERO; MAX_HYBRID]; 2];
        let hybrid = s.bands.get(slot).zip(s.decorrelated.get(slot));
        if let Some((h, d)) = hybrid {
            for (j, (m, dv)) in h
                .iter()
                .zip(d)
                .enumerate()
                .take(self.hybrid.split().hybrid_bands())
            {
                let b = usize::from(s.hybrid_bands.get(j).copied().unwrap_or(0));
                let mix = if s.conjugated.get(j).copied().unwrap_or(false) {
                    let from = self.previous.get(b).copied().unwrap_or(ZERO_MIX);
                    let to = target.get(b).copied().unwrap_or(ZERO_MIX);
                    step(&from.map(|r| r.map(conj)), &to)
                } else {
                    now.get(b).copied().unwrap_or(ZERO_MIX)
                };
                for (out, row) in joined.iter_mut().zip(&mix) {
                    if let Some(o) = out.get_mut(j) {
                        *o = apply(row, *m, *dv);
                    }
                }
            }
        }
        let split = self.hybrid.split().subbands();
        let [jl, jr] = joined.map(|h| self.hybrid.synthesis(&h));
        for ((lo, ro), (jl, jr)) in l
            .iter_mut()
            .zip(r.iter_mut())
            .zip(jl.iter().zip(&jr))
            .take(split)
        {
            (*lo, *ro) = (*jl, *jr);
        }
        let (Some(mono), Some(decorrelated)) = (s.mono.get(slot), s.subbands.get(slot)) else {
            return;
        };
        let signals = mono.iter().zip(decorrelated).zip(&s.subband_bands);
        let outputs = l.iter_mut().zip(r.iter_mut());
        for ((lo, ro), ((&m, &d), &b)) in outputs.zip(signals).skip(split) {
            let [ml, mr] = now.get(usize::from(b)).copied().unwrap_or(ZERO_MIX);
            *lo = apply(&ml, m, d);
            *ro = apply(&mr, m, d);
        }
    }
}

/// The signals of one frame the mixing reads.
struct Signals<'a> {
    mono: &'a Slots,
    bands: &'a [[Complex; MAX_HYBRID]],
    decorrelated: &'a [[Complex; MAX_HYBRID]],
    subbands: &'a Slots,
    /// The parameter band of each hybrid band and of each subband, on the frame's grid.
    hybrid_bands: [u8; MAX_HYBRID],
    subband_bands: [u8; SUBBANDS],
    /// Whether each hybrid band takes the conjugate of the last envelope's mix as its start.
    conjugated: [bool; MAX_HYBRID],
}

#[cfg(test)]
mod tests;
