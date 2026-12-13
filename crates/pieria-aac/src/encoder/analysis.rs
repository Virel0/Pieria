//! One frame and channel analysed: its lines in the order the frame codes them, and each band's
//! energy and allowed noise; and a pair's mid and side made from its left and right, band by
//! band where that codes for fewer bits.

use super::mdct::{LINES, SHORT, Transform};
use super::noise;
use super::psycho::{BandSet, MAX_BANDS, Model};
use super::tns::{self, Filter, Shaping};
use crate::ics::Info;

/// A band as the frame codes it: in a short frame, one band of one group, its lines from each of
/// the group's windows one after another.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Band {
    /// Its lines in the coded order.
    pub(crate) start: usize,
    pub(crate) end: usize,
    pub(crate) energy: f32,
    /// The noise it can take unheard.
    pub(crate) allowed: f32,
    /// Its group, and its scale factor band in the group.
    pub(crate) group: u8,
    pub(crate) band: u8,
    /// Where it lies in frequency, 0 at the bottom to 1 at the Nyquist frequency.
    pub(crate) place: f32,
    /// Whether its lines may be sent as a noise band (`noise.rs`): noise-like, high enough, in
    /// a long window without TNS.
    pub(crate) noisy: bool,
    /// The energy of the channel's own lines, which a noise band carries: left's or right's
    /// where the band is coded as mid and side.
    pub(crate) own: f32,
}

impl Band {
    /// Perceptual entropy: about the bits its lines need above their allowed noise.
    pub(crate) fn entropy(&self) -> f32 {
        let ratio = if self.allowed > 0.0 {
            self.energy / self.allowed
        } else {
            0.0
        };
        0.5 * (self.end - self.start) as f32 * (1.0 + ratio).log2()
    }
}

/// A frame and channel ready to quantize.
#[derive(Debug, Clone)]
pub(crate) struct Analysed {
    /// Lines in the coded order.
    pub(crate) xr: [f32; LINES],
    /// The bands below the bandwidth, by group, then band.
    pub(crate) bands: Vec<Band>,
    /// The window sequence and groups (max_sfb is set when it is coded).
    pub(crate) info: Info,
    /// The temporal noise shaping filters whose residual `xr` holds.
    pub(crate) tns: Shaping,
}

impl Analysed {
    /// Transforms one channel's `span` (2048 samples) with the window information `info`, keeps
    /// `top` bands (those below the bandwidth, `cut` lines of a long window), and finds what
    /// noise each band can take.
    #[cfg(test)]
    pub(crate) fn new(
        model: &Model,
        transform: &mut Transform,
        span: &[f32],
        info: Info,
        top: (usize, usize),
        cut: usize,
    ) -> Self {
        Self::weighted(model, transform, span, info, top, cut, 1.0)
    }

    /// As [`Analysed::new`], each band's mask scaled by its weight to the power `power`
    /// (`psycho.rs`).
    pub(crate) fn weighted(
        model: &Model,
        transform: &mut Transform,
        span: &[f32],
        info: Info,
        top: (usize, usize),
        cut: usize,
        power: f32,
    ) -> Self {
        let mut lines = [0.0f32; LINES];
        let mut out = Self {
            xr: [0.0; LINES],
            bands: Vec::with_capacity(MAX_BANDS),
            info,
            tns: Shaping::default(),
        };
        if info.sequence != SHORT {
            transform.long(span, info.sequence, &mut lines);
            if let Some(rest) = lines.get_mut(cut..) {
                rest.fill(0.0);
            }
            let (mut energy, mut allowed) = ([0.0f32; MAX_BANDS], [0.0f32; MAX_BANDS]);
            let mut tonal = [0.0f32; MAX_BANDS];
            model
                .long
                .measure(&lines, &mut energy, &mut allowed, &mut tonal, power);
            let reach = (model.rate, model.tns_reach.0, top.0);
            let parts = (&mut energy[..], &mut allowed[..]);
            out.tns.filters[0] = shaped(&model.long, reach, &mut lines, parts, false);
            let plain = out.tns.filters[0].is_none();
            let lowest = noise::lowest_line(model.rate);
            for (b, &(lo, hi)) in model.long.ranges.iter().enumerate().take(top.0) {
                let energy = energy.get(b).copied().unwrap_or(0.0);
                let tonal = tonal.get(b).copied().unwrap_or(1.0);
                out.bands.push(Band {
                    start: lo,
                    end: hi,
                    energy,
                    allowed: allowed.get(b).copied().unwrap_or(0.0),
                    group: 0,
                    band: b as u8,
                    place: lo as f32 / LINES as f32,
                    noisy: plain && lo >= lowest && noise::noise_like(tonal),
                    own: energy,
                });
            }
            out.xr = lines;
            return out;
        }
        transform.short(span, &mut lines);
        let short_cut = cut.div_ceil(8);
        for window in lines.chunks_mut(128) {
            if let Some(rest) = window.get_mut(short_cut..) {
                rest.fill(0.0);
            }
        }
        out.short_bands(model, &mut lines, top.1, power);
        out
    }

    /// A short frame's bands from its windows' `lines` (window w at 128 w), each window shaped by
    /// its own TNS filter where one pays, grouped as its window information says, the lines put
    /// in the coded order.
    fn short_bands(&mut self, model: &Model, lines: &mut [f32; LINES], top: usize, power: f32) {
        let mut energy = [[0.0f32; MAX_BANDS]; 8];
        let mut allowed = [[0.0f32; MAX_BANDS]; 8];
        let windows = lines.chunks_mut(128).zip(&mut energy).zip(&mut allowed);
        for (((window, e), a), filter) in windows.zip(&mut self.tns.filters) {
            let mut tonal = [0.0f32; MAX_BANDS];
            model.short.measure(window, e, a, &mut tonal, power);
            let reach = (model.rate, model.tns_reach.1, top);
            *filter = shaped(&model.short, reach, window, (e, a), true);
        }
        let mut first = 0usize;
        let mut at = 0usize;
        let groups = self.info.groups;
        for (g, &size) in groups.iter().enumerate().take(self.info.group_count) {
            let size = usize::from(size);
            for (b, &(lo, hi)) in model.short.ranges.iter().enumerate() {
                let start = at;
                for w in first..first + size {
                    let from = lines.get(128 * w + lo..128 * w + hi).unwrap_or_default();
                    let to = self.xr.get_mut(at..at + from.len()).unwrap_or_default();
                    to.copy_from_slice(from);
                    at += hi - lo;
                }
                if b >= top {
                    continue;
                }
                let windows = first..first + size;
                let e = windows.clone().filter_map(|w| energy.get(w)?.get(b)).sum();
                let least = windows
                    .filter_map(|w| allowed.get(w)?.get(b).copied())
                    .fold(f32::MAX, f32::min);
                self.bands.push(Band {
                    start,
                    end: at,
                    energy: e,
                    allowed: least * size as f32,
                    group: g as u8,
                    band: b as u8,
                    place: lo as f32 / 128.0,
                    noisy: false,
                    own: e,
                });
            }
            first += size;
        }
    }

    /// Perceptual entropy of the whole frame and channel.
    pub(crate) fn entropy(&self) -> f32 {
        self.bands.iter().map(Band::entropy).sum()
    }
}

/// Runs a TNS filter over one window's `lines` (of band set `set`) where one pays, given the
/// sample rate, the bands a filter can reach and the bands kept: the covered bands' energies
/// become what the filter leaves, and their allowed noise is scaled with them, so each band keeps
/// its ratio of signal to allowed noise.
fn shaped(
    set: &BandSet,
    (rate, reach, top): (f64, usize, usize),
    lines: &mut [f32],
    (energy, allowed): (&mut [f32], &mut [f32]),
    short: bool,
) -> Option<Filter> {
    let (first, end, length) = tns::reach(&set.ranges, rate, lines.len(), reach, top)?;
    let lo = set.ranges.get(first)?.0;
    let hi = set.ranges.get(end - 1)?.1;
    let start = u8::try_from(first).ok()?;
    let filter = tns::shape(lines.get_mut(lo..hi)?, (start, length), short)?;
    let bands = set
        .ranges
        .iter()
        .zip(energy.iter_mut().zip(allowed.iter_mut()));
    for (&(l, h), (e, a)) in bands.take(end).skip(first) {
        let now: f32 = lines
            .get(l..h)
            .unwrap_or_default()
            .iter()
            .map(|v| v * v)
            .sum();
        if *e > 0.0 {
            *a *= now / *e;
        }
        *e = now;
    }
    Some(filter)
}

/// Mid and side from a pair's left and right (of the same window information): their lines,
/// (L + R) / 2 and (L - R) / 2, which the decoder's L = M + S and R = M - S undo, and each band's
/// energy. Each channel gets back the noise of both, so each may take half the lesser of the two
/// channels' allowed noise.
pub(crate) fn mid_side(left: &Analysed, right: &Analysed) -> [Analysed; 2] {
    let mut mid = left.clone();
    let mut side = right.clone();
    for ((m, s), (&l, &r)) in mid
        .xr
        .iter_mut()
        .zip(side.xr.iter_mut())
        .zip(left.xr.iter().zip(&right.xr))
    {
        *m = 0.5 * (l + r);
        *s = 0.5 * (l - r);
    }
    let energy = |lines: &[f32; LINES], band: &Band| -> f32 {
        let part = lines.get(band.start..band.end).unwrap_or_default();
        part.iter().map(|v| v * v).sum()
    };
    let bands = mid.bands.iter_mut().zip(side.bands.iter_mut());
    for ((m, s), (l, r)) in bands.zip(left.bands.iter().zip(&right.bands)) {
        let least = l.allowed.min(r.allowed);
        (m.energy, s.energy) = (energy(&mid.xr, m), energy(&side.xr, s));
        (m.allowed, s.allowed) = (0.5 * least, 0.5 * least);
        // A noise band coded as mid and side is noise in both channels, at left's and right's
        // energies (`noise.rs`).
        (m.noisy, s.noisy) = (l.noisy && r.noisy, l.noisy && r.noisy);
    }
    [mid, side]
}

/// Bits of perceptual entropy within which mid and side count as no more than left and right:
/// float rounding apart, equal channels' bands then all go with mid and side.
const TIE: f32 = 0.01;

/// How much more perceptual entropy than left and right mid and side may have and still be
/// taken: entropy only estimates the bits, and a side channel near silence costs fewer than its
/// estimate says. Measured against 1.0 and 1.25 (`docs/decisions/aac-encoder.md`).
const MID_SIDE_MARGIN: f32 = 1.1;

/// Codes a pair as mid and side where that needs no more bits, band by band, by perceptual
/// entropy within [`MID_SIDE_MARGIN`] (bands needing none either way go with mid and side, so
/// that a pair whose channels are equal flags them all): gives the pair to code (each band from
/// left and right or from mid and side) and which bands are mid and side, in the bands' order.
pub(crate) fn joint(left: Analysed, right: Analysed) -> ([Analysed; 2], Vec<bool>) {
    let [mid, side] = mid_side(&left, &right);
    let flags: Vec<bool> = left
        .bands
        .iter()
        .zip(&right.bands)
        .zip(mid.bands.iter().zip(&side.bands))
        .map(|((l, r), (m, s))| {
            m.entropy() + s.entropy() <= MID_SIDE_MARGIN * (l.entropy() + r.entropy()) + TIE
        })
        .collect();
    let mut pair = [left, right];
    for (a, from) in pair.iter_mut().zip([&mid, &side]) {
        for ((band, &flag), source) in a.bands.iter_mut().zip(&flags).zip(&from.bands) {
            if !flag {
                continue;
            }
            *band = Band {
                own: band.own,
                ..*source
            };
            let (Some(to), Some(lines)) = (
                a.xr.get_mut(band.start..band.end),
                from.xr.get(band.start..band.end),
            ) else {
                continue;
            };
            to.copy_from_slice(lines);
        }
    }
    (pair, flags)
}
