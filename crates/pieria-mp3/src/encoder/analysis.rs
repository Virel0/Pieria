//! One granule and channel analysed: its transform lines in the stored order, each band's
//! energy and allowed noise, and its perceptual entropy; and joint stereo's mid and side made
//! from a granule's left and right.

use super::granule::{Band, Bands, short_place};
use super::psycho::{LONG, Model, SHORT};
use super::transform::{Slots, mdct};

/// A granule and channel ready to quantize.
#[derive(Debug, Clone)]
pub(crate) struct Analysed {
    /// Lines in the stored order.
    pub(crate) xr: [f32; 576],
    pub(crate) bands: Bands,
}

impl Analysed {
    /// A silent long granule with no bands, for a channel the stream doesn't have.
    pub(crate) fn empty() -> Self {
        Self {
            xr: [0.0; 576],
            bands: Bands {
                list: Vec::new(),
                block_type: 0,
            },
        }
    }

    /// Transforms one channel's granule of `block_type` from the slots before it and its own,
    /// keeps the lines below `bandwidth` (a share of the Nyquist frequency), and finds what
    /// noise each band can take.
    pub(crate) fn new(
        model: &Model,
        rate_table: usize,
        before: &Slots,
        now: &Slots,
        block_type: u8,
        bandwidth: f64,
    ) -> Self {
        let mut lines = [0.0f32; 576];
        mdct(before, now, block_type, &mut lines);
        // Nothing above the bandwidth: a long block's line l is at (l + 1/2) / 576 of the
        // Nyquist frequency, a short window's frequency f at (f + 1/2) / 192.
        let cut = |count: f64| (bandwidth * count).ceil() as usize;
        if block_type == 2 {
            let top = cut(192.0);
            for (i, v) in lines.iter_mut().enumerate() {
                if 6 * (i / 18) + i % 6 >= top {
                    *v = 0.0;
                }
            }
        } else if let Some(rest) = lines.get_mut(cut(576.0)..) {
            rest.fill(0.0);
        }
        let mut list = Vec::with_capacity(39);
        if block_type != 2 {
            let (mut energy, mut allowed) = ([0.0f32; LONG], [0.0f32; LONG]);
            model.long.thresholds(
                |l| lines.get(l).copied().unwrap_or(0.0),
                &mut energy,
                &mut allowed,
            );
            let bands = Bands::long(block_type, &model.long.ranges, &energy, &allowed, &mut list);
            return Self { xr: lines, bands };
        }
        // Short: each window's lines are each subband's six of that window.
        let (mut energy, mut allowed) = ([[0.0f32; SHORT]; 3], [[0.0f32; SHORT]; 3]);
        for (w, (e, a)) in energy.iter_mut().zip(allowed.iter_mut()).enumerate() {
            let line = |f: usize| {
                lines
                    .get(18 * (f / 6) + 6 * w + f % 6)
                    .copied()
                    .unwrap_or(0.0)
            };
            model.short.thresholds(line, e, a);
        }
        let mut xr = [0.0f32; 576];
        for w in 0..3 {
            for f in 0..192 {
                let from = lines
                    .get(18 * (f / 6) + 6 * w + f % 6)
                    .copied()
                    .unwrap_or(0.0);
                if let Some(to) = xr.get_mut(short_place(rate_table, w, f)) {
                    *to = from;
                }
            }
        }
        let bands = Bands::short(&model.short.ranges, &energy, &allowed, &mut list);
        Self { xr, bands }
    }

    /// Perceptual entropy: about the bits the lines need above their allowed noise.
    pub(crate) fn entropy(&self) -> f32 {
        self.bands
            .list
            .iter()
            .map(|b| {
                let ratio = if b.allowed > 0.0 {
                    b.energy / b.allowed
                } else {
                    0.0
                };
                0.5 * (b.end - b.start) as f32 * (1.0 + ratio).log2()
            })
            .sum()
    }
}

/// Mid and side from a granule's left and right (both of the same block type): their lines
/// (sum and difference over the square root of 2, which the decoder's mid/side undoes), each
/// band's energy, and as allowed noise the lesser of the two channels', which keeps the noise
/// each channel gets back under its own.
pub(crate) fn mid_side(left: &Analysed, right: &Analysed) -> [Analysed; 2] {
    let k = std::f32::consts::FRAC_1_SQRT_2;
    let mut mid = left.clone();
    let mut side = right.clone();
    for ((m, s), (&l, &r)) in mid
        .xr
        .iter_mut()
        .zip(side.xr.iter_mut())
        .zip(left.xr.iter().zip(&right.xr))
    {
        *m = (l + r) * k;
        *s = (l - r) * k;
    }
    for m in [&mut mid, &mut side] {
        let lines = m.xr;
        for (band, (lb, rb)) in m
            .bands
            .list
            .iter_mut()
            .zip(left.bands.list.iter().zip(&right.bands.list))
        {
            band.allowed = lb.allowed.min(rb.allowed);
            band.energy = energy(&lines, band);
        }
    }
    [mid, side]
}

fn energy(lines: &[f32; 576], band: &Band) -> f32 {
    lines
        .get(band.start..band.end)
        .unwrap_or_default()
        .iter()
        .map(|v| v * v)
        .sum()
}
