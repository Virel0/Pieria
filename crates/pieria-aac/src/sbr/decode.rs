//! Decoding SBR frame by frame for one single channel or channel pair, as
//! `docs/observations/aac-sbr-decode.md` measured it: each frame's data read and turned into
//! levels, the core split into subbands, whitened and copied up (`aac-sbr-invf.md`), scaled to
//! the envelopes with noise and sinusoids added, and joined into output at twice the core's
//! rate.

use super::grid::{self, Borders};
use super::levels::{Previous, Values, coupled, own, read_values};
use super::qmf::{Analysis, Complex, LOW, MAX_SLOTS, SLOTS, SUBBANDS, Synthesis};
use super::syntax::{parametric_stereo, read_modes};
use super::whiten::{self, Chirps, HISTORY};
use super::{Adjuster, MAX_FILL, Patches, Payload, Setup, read};
use crate::ps::channels::{Channels, Data};

/// Core samples a frame gives per channel.
const CORE: usize = 1024;
/// Output samples a frame gives per channel.
pub const OUTPUT: usize = 2 * CORE;
/// The most slots a frame's last envelope reaches past its 32.
const CARRIED: usize = MAX_SLOTS - SLOTS;
/// A slot of nothing.
const EMPTY: [Complex; SUBBANDS] = [Complex { re: 0.0, im: 0.0 }; SUBBANDS];

/// The header in use and the copies it sets up.
#[derive(Debug, Clone, Copy)]
struct Active {
    setup: Setup,
    patches: Patches,
}

/// One channel's state from frame to frame.
#[derive(Debug, Clone)]
struct State {
    analysis: Analysis,
    synthesis: Synthesis,
    adjuster: Option<Adjuster>,
    previous: Previous,
    /// Where the last frame with SBR's last envelope ended, in its slots.
    previous_end: usize,
    /// The high band of the last frame's slots past its 32.
    carried: [[Complex; SUBBANDS]; CARRIED],
    /// Whether the last frame's pointer marked this frame's first envelope.
    transient_next: bool,
    /// The subbands the last frame's last envelope placed sinusoids in, counted from its
    /// range's first.
    sinusoids: [bool; SUBBANDS],
    /// The first subband the last frame's SBR made; the core's top for a frame without.
    last_first: usize,
    /// Where a refused frame's grid ended, which the frame after it starts from.
    refused_end: Option<usize>,
    /// The core's subbands for this frame's slots and the next frame's first.
    low: Vec<[Complex; LOW]>,
    /// SBR's range for the same slots.
    high: Vec<[Complex; SUBBANDS]>,
    /// The other of the two buffers `high` takes turns with.
    older: Vec<[Complex; SUBBANDS]>,
    /// The slots synthesis joins.
    joined: [[Complex; SUBBANDS]; SLOTS],
    /// Each noise band's chirp factor for inverse filtering.
    chirps: Chirps,
    /// The last frame's final slots of the core's subbands, which the prediction reads.
    history: [[Complex; LOW]; HISTORY],
}

impl State {
    fn new() -> Self {
        Self {
            analysis: Analysis::new(),
            synthesis: Synthesis::new(),
            adjuster: None,
            previous: Previous::default(),
            previous_end: SLOTS,
            carried: [[Complex::default(); SUBBANDS]; CARRIED],
            transient_next: false,
            sinusoids: [false; SUBBANDS],
            last_first: LOW,
            refused_end: None,
            low: vec![[Complex::default(); LOW]; MAX_SLOTS],
            high: vec![[Complex::default(); SUBBANDS]; MAX_SLOTS],
            older: vec![[Complex::default(); SUBBANDS]; MAX_SLOTS],
            joined: [[Complex::default(); SUBBANDS]; SLOTS],
            chirps: Chirps::default(),
            history: [[Complex::default(); LOW]; HISTORY],
        }
    }
}

/// A frame's data and each channel's values.
struct Decoded {
    payload: Payload,
    values: [Values; 2],
}

/// Decodes SBR for one single channel or channel pair, frame after frame.
#[derive(Debug, Clone)]
pub struct Element {
    rate: usize,
    pair: bool,
    /// The setup `read` carries: None while SBR is off.
    setup: Option<Setup>,
    /// The last header taken.
    active: Option<Active>,
    states: Vec<State>,
    /// Parametric stereo, for a single channel given as two.
    stereo: Option<Box<Channels>>,
    /// Where parametric stereo's data lies in the frame's SBR data, as
    /// [`parametric_stereo`] finds it.
    ps_data: Option<(usize, usize)>,
}

impl Element {
    /// A decoder for a single channel, or a pair with `pair`, at core sample rate index
    /// `rate`.
    pub fn new(rate: usize, pair: bool) -> Self {
        let count = if pair { 2 } else { 1 };
        Self {
            rate,
            pair,
            setup: None,
            active: None,
            states: (0..count).map(|_| State::new()).collect(),
            stereo: None,
            ps_data: None,
        }
    }

    /// A decoder for a single channel given as two, with parametric stereo (HE-AACv2) where
    /// its data carries it and the same signal in both where not, at core sample rate index
    /// `rate`.
    pub fn new_stereo(rate: usize) -> Self {
        Self {
            stereo: Some(Box::default()),
            ..Self::new(rate, false)
        }
    }

    /// Decodes one frame: `fill` the bytes of the frame's fill element holding SBR data, from
    /// the extension type on, if it has one; `core` the core's 1024 samples per channel,
    /// planar; `out` [`OUTPUT`] samples per channel, planar, two for [`Element::new_stereo`].
    /// A frame without SBR data, one whose data is refused (bytes that aren't SBR data
    /// included), and the frames after either until the next header give the core alone at
    /// twice its rate; with [`Element::new_stereo`], parametric stereo mixes the last frame
    /// again on the core's subbands, nothing above them (`docs/observations/aac-ps-decode.md`).
    /// With AVX2 where the processor has it (`crate::simd`), the same bits either way.
    pub fn frame(&mut self, fill: Option<&[u8]>, core: &[f32], out: &mut [f32]) {
        crate::simd::sbr_frame(self, fill, core, out);
    }

    /// [`Element::frame`] inlined into its caller, with the filter banks, the copies, the
    /// adjustment and parametric stereo, so that a caller compiled for wider instructions
    /// compiles all of it for them: `crate::simd`'s twin.
    #[inline(always)]
    pub(crate) fn frame_inlined<const WIDE: bool>(
        &mut self,
        fill: Option<&[u8]>,
        core: &[f32],
        out: &mut [f32],
    ) {
        let was_on = self.setup.is_some();
        self.ps_data = None;
        let decoded = match fill {
            Some(d) => self.decode(d),
            None => {
                // A frame without SBR data turns SBR off until the next header.
                self.setup = None;
                None
            }
        };
        let refused_now = was_on && fill.is_some() && decoded.is_none();
        let active = self.active;
        for (c, ((state, core), out)) in self
            .states
            .iter_mut()
            .zip(core.chunks(CORE))
            .zip(out.chunks_mut(OUTPUT))
            .enumerate()
        {
            state.analysis.frame_on::<WIDE>(core, &mut state.low);
            match (&decoded, &active) {
                (Some(d), Some(a)) => sbr::<WIDE>(state, d, c, a),
                (None, Some(a)) if refused_now => refused(state, a),
                _ => plain(state),
            }
            if self.stereo.is_none() {
                state.synthesis.frame_on::<WIDE>(&state.joined, out);
            }
            whiten::keep(&mut state.history, &state.low, state.last_first);
        }
        if let (Some(stereo), Some(state)) = (&mut self.stereo, self.states.first_mut()) {
            // ffmpeg reads parametric stereo data past its extension as it reads SBR data
            // past the element's end.
            let padded = fill.map(past_end);
            let data = match (self.ps_data, fill, &padded) {
                (Some((start, len)), Some(fill), Some((padded, n))) => Data::Coded {
                    bytes: padded.get(..*n).filter(|_| *n > 0).unwrap_or(fill),
                    start,
                    len,
                },
                _ => Data::Missing,
            };
            let top = match (&decoded, &active) {
                (Some(_), Some(a)) => usize::from(a.setup.bands.end()),
                _ => LOW,
            };
            let (low, joined) = (&state.low, &state.joined);
            stereo.frame_on::<WIDE>(data, joined, low, top, &mut state.synthesis, out);
        }
    }

    /// Reads a frame's SBR data and decodes its values. A payload `read` refuses (a fill
    /// element of another extension type included), a grid [`Borders`] refuses, or values
    /// ffmpeg refuses, give None and clear the setup. They leave the rest as it was, but for
    /// the inverse filtering modes of data that reaches them, where the grids read end (the
    /// next frame counts from there), and, for a frame refused for a noise floor alone, its
    /// envelopes' values and resolution, which the next frame's steps start from.
    fn decode(&mut self, fill: &[u8]) -> Option<Decoded> {
        let was_on = self.setup.is_some();
        let before = self.setup;
        let Ok(payload) = read(fill, self.pair, self.rate, &mut self.setup) else {
            // Whatever `read` refuses, other extension types too, turns SBR off.
            self.setup = None;
            // ffmpeg reads on past the element's end: its modes and grids count, and the next
            // frame starts counting from where the grids end.
            let (padded, len) = past_end(fill);
            let data = padded.get(..len).filter(|_| len > 0).unwrap_or(fill);
            if let Some(front) = read_modes(data, self.pair, self.rate, before.as_ref())
                && let Some(setup) = front.setup.or(before)
            {
                self.modes(&front, &setup);
                for (state, channel) in self.states.iter_mut().zip(&front.channels) {
                    state.refused_end = Some(grid::end(&channel.grid));
                }
            }
            return None;
        };
        let setup = self.setup?;
        self.modes(&payload, &setup);
        let grids = payload
            .channels
            .iter()
            .take(payload.count)
            .all(|c| Borders::new(&c.grid).is_some());
        let mut previous = [Previous::default(); 2];
        for (p, state) in previous.iter_mut().zip(&self.states) {
            *p = state.previous;
        }
        let (values, taken) = read_values(&mut previous, &payload, &setup.bands);
        if !grids || !taken {
            // What was read before the value refused stays for the steps across time that
            // follow, the resolution of each grid's last envelope too.
            if grids {
                for (c, (state, p)) in self.states.iter_mut().zip(previous).enumerate() {
                    state.previous = p;
                    if let Some(channel) = payload.channels.get(c) {
                        state.previous.take_resolution(channel);
                    }
                }
            }
            self.setup = None;
            // The refused frame's grid still sets where the next frame starts counting.
            for (state, channel) in self.states.iter_mut().zip(&payload.channels) {
                state.refused_end = Some(grid::end(&channel.grid));
            }
            return None;
        }
        if let Some(header) = payload.setup {
            self.take(header, !was_on);
        }
        for (state, p) in self.states.iter_mut().zip(previous) {
            state.previous = p;
        }
        if self.stereo.is_some() {
            self.ps_data = parametric_stereo(fill, &payload);
        }
        Some(Decoded { payload, values })
    }

    /// Takes each channel's inverse filtering modes, unless a grid is refused: ffmpeg keeps
    /// the modes of a frame refused for anything that comes after them, the grids before.
    fn modes(&mut self, payload: &Payload, setup: &Setup) {
        let channels = payload.channels.get(..payload.count).unwrap_or_default();
        if channels.iter().all(|c| Borders::new(&c.grid).is_some()) {
            let count = setup.bands.noise().len().saturating_sub(1);
            for (state, channel) in self.states.iter_mut().zip(channels) {
                let modes = channel.inverse_filtering.get(..count).unwrap_or_default();
                state.chirps.read(modes);
            }
        }
    }

    /// Takes a header: one that changes the bands, or brings SBR back after frames without it
    /// (`restart`), starts the adjustment again; one that changes only how gains are made
    /// changes it in place.
    fn take(&mut self, setup: Setup, restart: bool) {
        let Ok(patches) = Patches::new(self.rate, &setup.bands) else {
            return;
        };
        let reset = restart
            || self
                .active
                .is_none_or(|a| a.setup.header.bands != setup.header.bands);
        for state in &mut self.states {
            match (&mut state.adjuster, reset) {
                (Some(adjuster), false) => adjuster.set_settings(&patches, setup.header.adjust),
                _ => {
                    // The sinusoids keep turning from where they were, and the smoothing keeps
                    // its history.
                    let mut adjuster = Adjuster::new(&setup.bands, &patches, setup.header.adjust);
                    if let Some(old) = &state.adjuster {
                        adjuster.continue_from(old);
                    }
                    state.adjuster = Some(adjuster);
                }
            }
        }
        self.active = Some(Active { setup, patches });
    }
}

/// What ffmpeg reads past the end of a fill element that ends the frame's data: the END
/// element's three ones, then zeros (`aac-sbr-invf.md`).
const PAST_END: [u8; 32] = {
    let mut bytes = [0; 32];
    bytes[0] = 0xe0;
    bytes
};

/// `fill` followed by [`PAST_END`], and its length; a fill longer than a fill element holds
/// gets nothing (length 0), and is read as it is.
fn past_end(fill: &[u8]) -> ([u8; MAX_FILL + PAST_END.len()], usize) {
    let mut out = [0; MAX_FILL + PAST_END.len()];
    if fill.len() > MAX_FILL {
        return (out, 0);
    }
    for (to, from) in out.iter_mut().zip(fill.iter().chain(&PAST_END)) {
        *to = *from;
    }
    (out, fill.len() + PAST_END.len())
}

/// A frame whose SBR data is refused right after one with SBR: the core alone, except in the
/// first slots, which the analysis made with the last frame: those the last frame's envelopes
/// reached keep its high band, and the rest have nothing from the range's start up. The next
/// frame starts counting from where the refused frame's grid ended.
#[inline(always)]
fn refused(state: &mut State, active: &Active) {
    let kx = usize::from(active.setup.bands.first());
    let reached = state.previous_end.saturating_sub(SLOTS);
    let before = state.carried;
    let end = state.refused_end.take();
    plain(state);
    for (l, slot) in state.joined.iter_mut().enumerate().take(CARRIED) {
        let high = before.get(l).filter(|_| l < reached);
        for (k, x) in slot.iter_mut().enumerate().skip(kx) {
            *x = high.and_then(|h| h.get(k)).copied().unwrap_or_default();
        }
    }
    if let Some(end) = end {
        state.previous_end = end;
    }
}

/// The analysis' first slots were made with the last frame, which kept the core's subbands in
/// them only below where its range started: above, they hold its high band in the slots its
/// envelopes reached, and nothing in the rest. Below `kx`, where this frame's range starts,
/// they hold nothing at all.
#[inline(always)]
fn lookahead(state: &mut State, kx: usize) {
    let reached = state.previous_end.saturating_sub(SLOTS);
    for (l, slot) in state.low.iter_mut().enumerate().take(CARRIED) {
        let high = state.carried.get(l).filter(|_| l < reached);
        for (k, x) in slot.iter_mut().enumerate().skip(state.last_first) {
            *x = high
                .filter(|_| k >= kx)
                .and_then(|h| h.get(k))
                .copied()
                .unwrap_or_default();
        }
    }
}

/// A frame without SBR: the core's 32 subbands alone. Where the last frame with SBR ended is
/// kept, unless a refused frame's grid ended elsewhere, and the slots past this frame hold the
/// core's subbands, for the frame SBR comes back in.
#[inline(always)]
fn plain(state: &mut State) {
    state.last_first = LOW;
    // A refused frame's grid sets where the next frame starts counting, SBR on or off.
    if let Some(end) = state.refused_end.take() {
        state.previous_end = end;
    }
    state.transient_next = false;
    // The high band's two buffers take turns here too.
    std::mem::swap(&mut state.high, &mut state.older);
    for (to, from) in state.joined.iter_mut().zip(&state.low) {
        *to = [Complex::default(); SUBBANDS];
        if let Some(low) = to.get_mut(..LOW) {
            low.copy_from_slice(from);
        }
    }
    for (to, from) in state.carried.iter_mut().zip(state.low.iter().skip(SLOTS)) {
        *to = [Complex::default(); SUBBANDS];
        if let Some(low) = to.get_mut(..LOW) {
            low.copy_from_slice(from);
        }
    }
}

/// One channel's frame with SBR: `c` its place in the pair.
#[inline(always)]
fn sbr<const WIDE: bool>(state: &mut State, decoded: &Decoded, c: usize, active: &Active) {
    let bands = &active.setup.bands;
    let payload = &decoded.payload;
    let (Some(channel), Some(values)) = (payload.channels.get(c), decoded.values.get(c)) else {
        return plain(state);
    };
    let levels = match (
        payload.coupled,
        decoded.values.first(),
        decoded.values.get(1),
    ) {
        (true, Some(first), Some(second)) => coupled(first, second, c, channel, &active.setup),
        _ => own(values, channel, &active.setup),
    };
    let (kx, k2) = (usize::from(bands.first()), usize::from(bands.end()));
    lookahead(state, kx);
    let last_first = std::mem::replace(&mut state.last_first, kx);
    // Two buffers take turns: slots a frame doesn't make keep what the frame before last made.
    std::mem::swap(&mut state.high, &mut state.older);
    let borders = Borders::new(&channel.grid);
    let carried = state.previous_end.saturating_sub(SLOTS);
    let (start, end) = borders.map_or((SLOTS, SLOTS), |b| (b.start(), b.end()));
    if let (Some(b), Some(adjuster)) = (&borders, &mut state.adjuster) {
        state.chirps.update();
        whiten::copies::<WIDE>(
            &mut state.high,
            start..end,
            (&state.history, &state.low),
            (bands, &active.patches),
            &state.chirps,
        );
        let sinusoids = sinusoids(&mut state.sinusoids, bands.high(), channel, b);
        envelopes(
            state.transient_next,
            b,
            channel,
            &levels,
            &sinusoids,
            // The noise table and the sinusoids count the slots the frame works out, from
            // its first: the Adjuster moves them on slot by slot.
            |envelopes| {
                adjuster.frame_on::<WIDE>(state.high.get_mut(..end).unwrap_or_default(), envelopes);
            },
        );
        state.transient_next = b.transient == Some(channel.grid.envelopes);
    }
    for (l, (to, low)) in state.joined.iter_mut().zip(&state.low).enumerate() {
        let high = if l < carried {
            state.carried.get(l)
        } else {
            state.high.get(l)
        };
        // The slots the last frame reached keep its high band from its range's first up, and
        // all of it above; past them, nothing above the range's end plays, whatever a gap's
        // buffer held from a wider range. Each part is written once, in place: the core's
        // subbands, nothing where the range ended below them, the high band, then nothing.
        let (core, end) = if l < carried {
            (last_first.min(LOW), SUBBANDS)
        } else {
            (kx.min(LOW), k2.min(SUBBANDS))
        };
        let (kept, rest) = to.split_at_mut(core.min(end));
        for (x, y) in kept.iter_mut().zip(low) {
            *x = *y;
        }
        let (gone, rest) = rest.split_at_mut(core - core.min(end));
        let (copied, rest) = rest.split_at_mut(end.saturating_sub(core));
        let high = high.unwrap_or(&EMPTY);
        for (x, y) in copied.iter_mut().zip(high.iter().skip(core)) {
            *x = *y;
        }
        for x in gone.iter_mut().chain(rest) {
            *x = Complex::default();
        }
    }
    for (to, from) in state.carried.iter_mut().zip(state.high.iter().skip(SLOTS)) {
        *to = *from;
    }
    state.previous_end = end;
}

mod envelopes;

use envelopes::{envelopes, sinusoids};

#[cfg(test)]
pub(super) mod tests;
