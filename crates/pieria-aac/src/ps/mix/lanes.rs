//! One envelope's mixing with every hybrid band and subband side by side: each lane's mix
//! moves from where the last envelope left it to the envelope's, lane by lane, and each lane
//! mixes its own signals. Each lane's values take the arithmetic a band's mix took, in the
//! same order, so the compiler can run the lanes on vectors and the output is the same bits.

use super::{Mix, Signals, Slots, Stereo, ZERO, conj};
use crate::ps::MAX_BANDS;
use crate::ps::hybrid::MAX_HYBRID;
use crate::sbr::qmf::{Complex, SUBBANDS};

/// The values of a mix, flattened: the left channel's shares of the mono and decorrelated
/// signals, each its real part then its imaginary part, then the right channel's.
const VALUES: usize = 8;

/// A slot's two channels in `N` lanes: the left's real parts and imaginary parts, then the
/// right's.
pub(super) type Mixed<const N: usize> = [[[f32; N]; 2]; 2];

/// One envelope's mixes in `N` lanes: where each lane starts, and how far it moves.
#[derive(Debug, Clone)]
pub(super) struct Lanes<const N: usize> {
    from: [[f32; N]; VALUES],
    span: [[f32; N]; VALUES],
}

/// One envelope's mixes: the hybrid bands' lanes and the subbands'.
#[derive(Debug, Clone)]
pub(super) struct Ramp {
    pub(super) hybrid: Lanes<MAX_HYBRID>,
    pub(super) whole: Lanes<SUBBANDS>,
}

impl Ramp {
    /// The mixes from `previous` to `target`: each of the first `hybrid` hybrid bands' and
    /// each subband's from its parameter band's, a conjugated hybrid band's start conjugated;
    /// with `real`, the imaginary parts stay zero.
    pub(super) fn new(
        previous: &[Mix; MAX_BANDS],
        target: &[Mix; MAX_BANDS],
        s: &Signals<'_>,
        hybrid: usize,
        real: bool,
    ) -> Self {
        let band = |b: u8| {
            let b = usize::from(b);
            let from = previous.get(b).copied().unwrap_or_default();
            (from, target.get(b).copied().unwrap_or_default())
        };
        let hybrids = s.hybrid_bands.iter().zip(&s.conjugated).take(hybrid);
        let hybrids = hybrids.map(|(&b, &conjugated)| {
            let (from, to) = band(b);
            (
                if conjugated {
                    from.map(|r| r.map(conj))
                } else {
                    from
                },
                to,
            )
        });
        Self {
            hybrid: Lanes::new(hybrids, real),
            whole: Lanes::new(s.subband_bands.iter().map(|&b| band(b)), real),
        }
    }
}

impl<const N: usize> Lanes<N> {
    /// Lanes from each lane's start and end mixes, in order; lanes past them stay zero.
    fn new(mixes: impl Iterator<Item = (Mix, Mix)>, real: bool) -> Self {
        let mut lanes = Self {
            from: [[0.0; N]; VALUES],
            span: [[0.0; N]; VALUES],
        };
        for (lane, (from, to)) in mixes.enumerate() {
            let ends = from.as_flattened().iter().zip(to.as_flattened());
            let values = ends.flat_map(|(f, g)| [(f.re, g.re, false), (f.im, g.im, real)]);
            let rows = lanes.from.iter_mut().zip(&mut lanes.span);
            for ((from, span), (f, g, zero)) in rows.zip(values) {
                if let (Some(from), Some(span), false) =
                    (from.get_mut(lane), span.get_mut(lane), zero)
                {
                    (*from, *span) = (f, g - f);
                }
            }
        }
        lanes
    }

    /// Where each lane's eight mix values start, and how far they move.
    pub(super) fn parts(&self) -> (&[[f32; N]; VALUES], &[[f32; N]; VALUES]) {
        (&self.from, &self.span)
    }

    /// Both channels of a slot `t` of the way along, each lane mixing its own value of `x`, the
    /// mono signal, and of `y`, the decorrelated one.
    #[inline(always)]
    pub(super) fn mix(&self, t: f32, x: &[Complex; N], y: &[Complex; N]) -> Mixed<N> {
        let mut mix = [[0.0f32; N]; VALUES];
        for ((m, from), span) in mix.iter_mut().zip(&self.from).zip(&self.span) {
            for ((m, f), d) in m.iter_mut().zip(from).zip(span) {
                *m = f + d * t;
            }
        }
        let [x_re, x_im] = split(x);
        let [y_re, y_im] = split(y);
        let mut out = [[[0.0f32; N]; 2]; 2];
        for ([o_re, o_im], [m_re, m_im, d_re, d_im]) in out.iter_mut().zip(mix.as_chunks::<4>().0) {
            let outputs = o_re.iter_mut().zip(o_im.iter_mut());
            let shares = m_re
                .iter()
                .zip(m_im.iter())
                .zip(d_re.iter().zip(d_im.iter()));
            let signals = x_re
                .iter()
                .zip(x_im.iter())
                .zip(y_re.iter().zip(y_im.iter()));
            for ((o_re, o_im), (((mr, mi), (dr, di)), ((xr, xi), (yr, yi)))) in
                outputs.zip(shares.zip(signals))
            {
                // The mono share times the mono signal, plus the decorrelated share times the
                // decorrelated signal, as `steps::apply`.
                *o_re = (mr * xr - mi * xi) + (dr * yr - di * yi);
                *o_im = (mr * xi + mi * xr) + (dr * yi + di * yr);
            }
        }
        out
    }
}

/// [`Lanes::mix`] of the lanes `from` and `span`, as complex values, left then right: the twin
/// `crate::twins` compares `crate::simd::ps_mix` with.
pub(crate) fn mix_twin<const N: usize>(
    lanes: (&[[f32; N]; VALUES], &[[f32; N]; VALUES]),
    t: f32,
    (x, y): (&[Complex; N], &[Complex; N]),
) -> [[Complex; N]; 2] {
    let lanes = Lanes {
        from: *lanes.0,
        span: *lanes.1,
    };
    lanes.mix(t, x, y).map(|[re, im]| {
        let mut out = [ZERO; N];
        for (o, (&re, &im)) in out.iter_mut().zip(re.iter().zip(&im)) {
            *o = Complex { re, im };
        }
        out
    })
}

/// The real parts of `x` and their imaginary parts.
#[inline(always)]
fn split<const N: usize>(x: &[Complex; N]) -> [[f32; N]; 2] {
    let mut out = [[0.0f32; N]; 2];
    let [re, im] = &mut out;
    for ((r, i), x) in re.iter_mut().zip(im.iter_mut()).zip(x) {
        (*r, *i) = (x.re, x.im);
    }
    out
}

impl Stereo {
    /// Mixes one slot, `t` of the way along `ramp`.
    #[inline(always)]
    pub(super) fn mix_slot_lanes(
        &self,
        slot: usize,
        t: f32,
        ramp: &Ramp,
        s: &Signals<'_>,
        left: &mut Slots,
        right: &mut Slots,
    ) {
        let (Some(l), Some(r)) = (left.get_mut(slot), right.get_mut(slot)) else {
            return;
        };
        let hybrid = s.bands.get(slot).zip(s.decorrelated.get(slot));
        let whole = s.mono.get(slot).zip(s.subbands.get(slot));
        let mut bands = [[ZERO; MAX_HYBRID]; 2];
        if let Some((h, d)) = hybrid {
            let [bl, br] = &mut bands;
            if !crate::simd::ps_mix(ramp.hybrid.parts(), t, (h, d), [bl, br]) {
                for (band, [re, im]) in bands.iter_mut().zip(&ramp.hybrid.mix(t, h, d)) {
                    for (b, (&re, &im)) in band.iter_mut().zip(re.iter().zip(im)) {
                        *b = Complex { re, im };
                    }
                }
            }
            let n = self.hybrid.split().hybrid_bands();
            for b in bands.iter_mut().flat_map(|band| band.iter_mut().skip(n)) {
                *b = ZERO;
            }
        }
        let [bl, br] = &bands;
        let (jl, jr) = (self.hybrid.synthesis(bl), self.hybrid.synthesis(br));
        // The subbands from the split's first; those below come from the hybrid bands.
        if let Some((mono, decorrelated)) = whole
            && !crate::simd::ps_mix(ramp.whole.parts(), t, (mono, decorrelated), [l, r])
        {
            let high = ramp.whole.mix(t, mono, decorrelated);
            for (out, [re, im]) in [&mut *l, &mut *r].into_iter().zip(&high) {
                for (o, (&re, &im)) in out.iter_mut().zip(re.iter().zip(im)) {
                    *o = Complex { re, im };
                }
            }
        }
        let split = self.hybrid.split().subbands();
        let joined = jl.iter().zip(&jr);
        for ((lo, ro), (jl, jr)) in l.iter_mut().zip(r.iter_mut()).zip(joined).take(split) {
            (*lo, *ro) = (*jl, *jr);
        }
    }
}
