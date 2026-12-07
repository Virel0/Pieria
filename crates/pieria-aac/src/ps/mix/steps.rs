//! The steps of mixing a frame: its envelopes' slots, a value pair's mix, the smoothed turns of
//! IPD and OPD, and complex arithmetic.

use super::{ONE, Row, ZERO};
use crate::ps::{Frame, MAX_ENVELOPES};
use crate::sbr::qmf::{Complex, SLOTS};
use crate::tables::{PS_MIX_COARSE, PS_MIX_FINE, PS_MIX_SMOOTHING};

/// Each envelope's first and last slot, the appended envelope and the one a frame of none
/// holds included. An envelope whose border equals the last one's has no slots: its mix is
/// reached at once.
pub(super) fn envelopes(frame: &Frame) -> ([(usize, usize); MAX_ENVELOPES], usize) {
    let mut out = [(0, SLOTS - 1); MAX_ENVELOPES];
    let n = frame.envelopes.min(MAX_ENVELOPES);
    if n == 0 {
        return (out, 1);
    }
    if !frame.coded_borders {
        for (e, span) in out.iter_mut().enumerate().take(n) {
            *span = (SLOTS * e / n, SLOTS * (e + 1) / n - 1);
        }
        return (out, n);
    }
    let mut first = 0;
    for (span, &b) in out.iter_mut().zip(&frame.borders).take(n) {
        let b = usize::from(b);
        *span = (first, b);
        first = b + 1;
    }
    if frame.appended
        && let Some(span) = out.get_mut(n)
    {
        *span = (first, SLOTS - 1);
        return (out, n + 1);
    }
    (out, n)
}

/// The mix of an IID and ICC value: left's shares, then right's.
pub(super) fn matrix(fine: bool, family: usize, iid: i32, icc: i32) -> [f32; 4] {
    let icc = usize::try_from(icc).unwrap_or(0);
    let row = if fine {
        usize::try_from(iid + 15)
            .ok()
            .and_then(|i| PS_MIX_FINE.get(family)?.get(i)?.get(icc))
    } else {
        usize::try_from(iid + 7)
            .ok()
            .and_then(|i| PS_MIX_COARSE.get(family)?.get(i)?.get(icc))
    };
    row.copied()
        .unwrap_or([1.0, 0.0, 1.0, 0.0])
        .map(|v| v as f32)
}

/// A band's left and right turns: IPD and OPD each smoothed with the last two envelopes', the
/// left turned by OPD, the right by OPD less IPD.
pub(super) fn smooth(history: &mut [[Complex; 2]; 2], ipd: i32, opd: i32) -> [Complex; 2] {
    let [w0, w1, w2] = PS_MIX_SMOOTHING.map(|w| w as f32);
    let now = [phasor(ipd), phasor(opd)];
    let [h0, h1] = *history;
    let mut s = [ZERO; 2];
    for (i, o) in s.iter_mut().enumerate() {
        let at = |h: &[Complex; 2]| h.get(i).copied().unwrap_or(ONE);
        let (a, b, c) = (at(&now), at(&h0), at(&h1));
        let (re, im) = (
            w0 * a.re + w1 * b.re + w2 * c.re,
            w0 * a.im + w1 * b.im + w2 * c.im,
        );
        let norm = (re * re + im * im).sqrt();
        *o = Complex {
            re: re / norm,
            im: im / norm,
        };
    }
    *history = [now, h0];
    let [ipd, opd] = s;
    [opd, mul(opd, conj(ipd))]
}

/// e^(i pi v / 4).
pub(super) fn phasor(v: i32) -> Complex {
    let (sin, cos) = (std::f64::consts::FRAC_PI_4 * f64::from(v)).sin_cos();
    Complex {
        re: cos as f32,
        im: sin as f32,
    }
}

pub(super) fn conj(c: Complex) -> Complex {
    Complex {
        re: c.re,
        im: -c.im,
    }
}

pub(super) fn mul(a: Complex, b: Complex) -> Complex {
    Complex {
        re: a.re * b.re - a.im * b.im,
        im: a.re * b.im + a.im * b.re,
    }
}

pub(super) fn scale(c: Complex, k: f32) -> Complex {
    Complex {
        re: c.re * k,
        im: c.im * k,
    }
}

/// A channel's slot: its shares of the mono and decorrelated signals.
pub(super) fn apply(row: &Row, mono: Complex, decorrelated: Complex) -> Complex {
    let [m, d] = *row;
    let (a, b) = (mul(m, mono), mul(d, decorrelated));
    Complex {
        re: a.re + b.re,
        im: a.im + b.im,
    }
}
