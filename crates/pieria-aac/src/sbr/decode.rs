//! Decoding SBR frame by frame for one single channel or channel pair, as
//! `docs/observations/aac-sbr-decode.md` measured it: each frame's data read and turned into
//! levels, the core split into subbands, whitened and copied up (`aac-sbr-invf.md`), scaled to
//! the envelopes with noise and sinusoids added, and joined into output at twice the core's
//! rate.

use super::grid::{self, Borders};
use super::levels::{Levels, Previous, Values, coupled, own};
use super::qmf::{Analysis, Complex, LOW, MAX_SLOTS, SLOTS, SUBBANDS, Synthesis};
use super::syntax::{PARAMETRIC_STEREO, extension, read_modes};
use super::whiten::{self, Chirps, HISTORY};
use super::{
    Adjuster, Channel, Envelope, MAX_BANDS, MAX_ENVELOPES, MAX_FILL, Patches, Payload, Setup, read,
};

/// Core samples a frame gives per channel.
const CORE: usize = 1024;
/// Output samples a frame gives per channel.
pub const OUTPUT: usize = 2 * CORE;
/// The most slots a frame's last envelope reaches past its 32.
const CARRIED: usize = MAX_SLOTS - SLOTS;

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
    /// The sinusoid flags the last frame's last envelope held.
    sinusoids: [bool; MAX_BANDS],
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
            sinusoids: [false; MAX_BANDS],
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

/// Whether ffmpeg takes a frame's values: envelope levels from 0 to 127 and noise floors from
/// 0 to 30; in a coupled pair's second channel, balances from 0 to 63 and noise floor
/// balances from 0 to 15.
fn valid(values: &[Values; 2], count: usize, coupled: bool) -> bool {
    values.iter().take(count).enumerate().all(|(c, v)| {
        let (envelope, noise) = if coupled && c == 1 {
            (63, 15)
        } else {
            (127, 30)
        };
        v.envelopes
            .iter()
            .flatten()
            .all(|&x| (0..=envelope).contains(&x))
            && v.noise.iter().flatten().all(|&x| (0..=noise).contains(&x))
    })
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
    /// Whether a single channel's data has carried parametric stereo.
    parametric_stereo: bool,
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
            parametric_stereo: false,
        }
    }

    /// Whether a single channel's SBR data has carried parametric stereo (HE-AACv2), which
    /// this decoder doesn't decode: its output is then the mono SBR decode alone.
    pub fn parametric_stereo(&self) -> bool {
        self.parametric_stereo
    }

    /// Decodes one frame: `fill` the bytes of the frame's fill element holding SBR data, from
    /// the extension type on, if it has one; `core` the core's 1024 samples per channel,
    /// planar; `out` [`OUTPUT`] samples per channel, planar. A frame without SBR data, one
    /// whose data is refused (bytes that aren't SBR data included), and the frames after
    /// either until the next header give the core alone at twice its rate.
    pub fn frame(&mut self, fill: Option<&[u8]>, core: &[f32], out: &mut [f32]) {
        let was_on = self.setup.is_some();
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
            state.analysis.frame(core, &mut state.low);
            match (&decoded, &active) {
                (Some(d), Some(a)) => sbr(state, d, c, a),
                (None, Some(a)) if refused_now => refused(state, a),
                _ => plain(state),
            }
            state.synthesis.frame(&state.joined, out);
            whiten::keep(&mut state.history, &state.low, state.last_first);
        }
    }

    /// Reads a frame's SBR data and decodes its values. A payload `read` refuses (a fill
    /// element of another extension type included), a grid [`Borders`] refuses, or values
    /// ffmpeg refuses, give None and clear the setup, and leave the rest as it was, but for
    /// the inverse filtering modes of data that reaches them.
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
        if !self.pair && extension(fill, &payload) == Some(PARAMETRIC_STEREO) {
            self.parametric_stereo = true;
        }
        let setup = self.setup?;
        self.modes(&payload, &setup);
        let mut previous = [Previous::default(); 2];
        let mut values = [Values::default(); 2];
        for (c, state) in self.states.iter().enumerate().take(payload.count) {
            if let (Some(p), Some(v), Some(channel)) = (
                previous.get_mut(c),
                values.get_mut(c),
                payload.channels.get(c),
            ) {
                *p = state.previous;
                *v = p.decode(channel, &setup.bands);
            }
        }
        let grids = payload
            .channels
            .iter()
            .take(payload.count)
            .all(|c| Borders::new(&c.grid).is_some());
        if !grids || !valid(&values, payload.count, payload.coupled) {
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
                    // The sinusoids keep turning from where they were.
                    let phase = state.adjuster.as_ref().map_or(0, Adjuster::phase);
                    let mut adjuster = Adjuster::new(&setup.bands, &patches, setup.header.adjust);
                    adjuster.set_phase(phase);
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
/// envelopes reached, and nothing in the rest.
fn lookahead(state: &mut State) {
    let reached = state.previous_end.saturating_sub(SLOTS);
    for (l, slot) in state.low.iter_mut().enumerate().take(CARRIED) {
        let high = state.carried.get(l).filter(|_| l < reached);
        for (k, x) in slot.iter_mut().enumerate().skip(state.last_first) {
            *x = high.and_then(|h| h.get(k)).copied().unwrap_or_default();
        }
    }
}

/// A frame without SBR: the core's 32 subbands alone. Where the last frame with SBR ended is
/// kept, and the slots past this frame hold the core's subbands, for the frame SBR comes back
/// in.
fn plain(state: &mut State) {
    state.last_first = LOW;
    state.refused_end = None;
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
fn sbr(state: &mut State, decoded: &Decoded, c: usize, active: &Active) {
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
    lookahead(state);
    state.last_first = kx;
    // Two buffers take turns: slots a frame doesn't make keep what the frame before last made.
    std::mem::swap(&mut state.high, &mut state.older);
    let borders = Borders::new(&channel.grid);
    let carried = state.previous_end.saturating_sub(SLOTS);
    let (start, end) = borders.map_or((SLOTS, SLOTS), |b| (b.start(), b.end()));
    if let (Some(b), Some(adjuster)) = (&borders, &mut state.adjuster) {
        state.chirps.update();
        whiten::copies(
            &mut state.high,
            start..end,
            (&state.history, &state.low),
            (bands, &active.patches),
            &state.chirps,
        );
        let sinusoids = sinusoids(&mut state.sinusoids, channel, b);
        envelopes(
            state.transient_next,
            b,
            channel,
            &levels,
            &sinusoids,
            // The noise table and the sinusoids count the slots the frame works out, from
            // its first: the Adjuster moves them on slot by slot.
            |envelopes| {
                adjuster.frame(state.high.get_mut(..end).unwrap_or_default(), envelopes);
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
        *to = high.copied().unwrap_or([Complex::default(); SUBBANDS]);
        for (x, y) in to.iter_mut().zip(low).take(kx) {
            *x = *y;
        }
        if l >= carried {
            // Past the slots the last frame reached, nothing above the range's end plays,
            // whatever a gap's buffer held from a wider range.
            for x in to.iter_mut().skip(k2) {
                *x = Complex::default();
            }
        }
    }
    for (to, from) in state.carried.iter_mut().zip(state.high.iter().skip(SLOTS)) {
        *to = *from;
    }
    state.previous_end = end;
}

/// The frame's sinusoid flags before and from its transient: a band flagged now starts at the
/// transient unless the last frame's last envelope held it too. Keeps what this frame's last
/// envelope holds in `last`.
fn sinusoids(
    last: &mut [bool; MAX_BANDS],
    channel: &Channel,
    borders: &Borders,
) -> [[bool; MAX_BANDS]; 2] {
    let now = if channel.has_sinusoids {
        channel.sinusoids
    } else {
        [false; MAX_BANDS]
    };
    let mut kept = now;
    for (k, &before) in kept.iter_mut().zip(last.iter()) {
        *k &= before;
    }
    let first = borders.transient.unwrap_or(0);
    *last = if first < channel.grid.envelopes {
        now
    } else {
        kept
    };
    [kept, now]
}

/// Builds the frame's envelopes and hands them to `run`.
fn envelopes(
    transient_first: bool,
    borders: &Borders,
    channel: &Channel,
    levels: &Levels,
    sinusoids: &[[bool; MAX_BANDS]; 2],
    run: impl FnOnce(&[Envelope<'_>]),
) {
    let n = channel.grid.envelopes.min(MAX_ENVELOPES);
    let noise = borders.noise();
    let [kept, now] = sinusoids;
    // A newly flagged sinusoid starts at the frame's transient, if it has one.
    let first = borders.transient.unwrap_or(0);
    let mut list: [Envelope<'_>; MAX_ENVELOPES] = std::array::from_fn(|_| Envelope::default());
    for (e, slot) in list.iter_mut().enumerate().take(n) {
        let (Some(&from), Some(&to)) = (borders.envelopes().get(e), borders.envelopes().get(e + 1))
        else {
            continue;
        };
        let q = usize::from(noise.len() > 2 && noise.get(1).is_some_and(|&m| from >= m));
        let transient = borders.transient == Some(e) || (e == 0 && transient_first);
        *slot = Envelope {
            slots: from..to,
            high_resolution: channel
                .grid
                .high_resolution
                .get(e)
                .copied()
                .unwrap_or(false),
            energies: levels.energies.get(e).map_or(&[][..], |v| &v[..]),
            noise: levels.ratios.get(q).map_or(&[][..], |v| &v[..]),
            sinusoids: if e >= first { &now[..] } else { &kept[..] },
            transient,
        };
    }
    run(list.get(..n).unwrap_or_default());
}

#[cfg(test)]
mod tests;
