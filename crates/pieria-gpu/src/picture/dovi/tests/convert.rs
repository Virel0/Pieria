//! `dovi5.comp`'s converting stage done again in pairs of 32-bit floats, step for step, from the
//! packed parameters, against the CPU reference's 64-bit floats.

use pieria_core::Limits;
use pieria_dolby_vision::{compose, luma_at_chroma, to_hdr10};

use super::{Rng, fixture, narrow_noise, word};
use crate::picture::dovi::params;

type D = (f32, f32);

fn two_sum(a: f32, b: f32) -> D {
    let s = a + b;
    let bb = s - a;
    (s, (a - (s - bb)) + (b - bb))
}

fn quick_sum(a: f32, b: f32) -> D {
    let s = a + b;
    (s, b - (s - a))
}

fn halves(a: f32) -> D {
    let t = 4097.0 * a;
    let hi = t - (t - a);
    (hi, a - hi)
}

fn two_product(a: f32, b: f32) -> D {
    let p = a * b;
    let (x, y) = (halves(a), halves(b));
    (p, ((x.0 * y.0 - p) + x.0 * y.1 + x.1 * y.0) + x.1 * y.1)
}

fn dadd(x: D, y: D) -> D {
    let s = two_sum(x.0, y.0);
    let t = two_sum(x.1, y.1);
    let s = quick_sum(s.0, s.1 + t.0);
    quick_sum(s.0, s.1 + t.1)
}

fn dmul(x: D, y: D) -> D {
    let p = two_product(x.0, y.0);
    quick_sum(p.0, p.1 + (x.0 * y.1 + x.1 * y.0))
}

fn ddiv(x: D, y: D) -> D {
    let q1 = x.0 / y.0;
    let r = dadd(x, dmul((-q1, 0.0), y));
    let q2 = r.0 / y.0;
    let r = dadd(r, dmul((-q2, 0.0), y));
    dadd(quick_sum(q1, q2), (r.0 / y.0, 0.0))
}

/// A constant as the shader's pair.
fn pair(v: f64) -> D {
    let hi = v as f32;
    (hi, (v - f64::from(hi)) as f32)
}

fn dexp2(t: D) -> D {
    let n = (t.0 + 0.5).floor();
    let r = dmul(dadd(t, (-n, 0.0)), pair(std::f64::consts::LN_2));
    let mut s = (1.0, 0.0);
    for k in (1..=12).rev() {
        s = dadd((1.0, 0.0), dmul(r, dmul(s, pair(1.0 / f64::from(k)))));
    }
    let scale = 2f32.powi(n as i32);
    (s.0 * scale, s.1 * scale)
}

fn dlog2(x: D) -> D {
    let l0 = x.0.log2();
    let e = dadd(dmul(x, dexp2((-l0, 0.0))), (-1.0, 0.0));
    let t = dmul(e, dadd((1.0, 0.0), dmul(e, (-0.5, 0.0))));
    dadd((l0, 0.0), dmul(t, pair(std::f64::consts::LOG2_E)))
}

fn dpow(x: D, k: D) -> D {
    if x.0 <= 0.0 {
        return (0.0, 0.0);
    }
    dexp2(dmul(dlog2(x), k))
}

fn unit(x: D) -> D {
    if x.0 < 0.0 {
        (0.0, 0.0)
    } else if x.0 >= 1.0 {
        (1.0, 0.0)
    } else {
        x
    }
}

const M1: f32 = 2610.0 / 16384.0;
const M2: f32 = 2523.0 / 4096.0 * 128.0;
const C1: f32 = 3424.0 / 4096.0;
const C2: f32 = 2413.0 / 4096.0 * 32.0;
const C3: f32 = 2392.0 / 4096.0 * 32.0;

fn pq_eotf(e: D) -> D {
    let p = dpow(unit(e), pair(1.0 / f64::from(M2)));
    let num = dadd(p, (-C1, 0.0));
    if num.0 <= 0.0 {
        return (0.0, 0.0);
    }
    let den = dadd((C2, 0.0), dmul((-C3, 0.0), p));
    dpow(ddiv(num, den), pair(1.0 / f64::from(M1)))
}

fn pq_inverse(y: D) -> D {
    let p = dpow(unit(y), (M1, 0.0));
    let b = ddiv(
        dadd((C1, 0.0), dmul((C2, 0.0), p)),
        dadd((1.0, 0.0), dmul((C3, 0.0), p)),
    );
    dpow(b, (M2, 0.0))
}

/// The shader's `to_ycbcr`, reading `bytes` as it reads `Params`.
fn to_ycbcr(bytes: &[u8], ipt: [f32; 3]) -> [f32; 3] {
    let f = |at: usize| f32::from_bits(word(bytes, at));
    let x: Vec<D> = (0..3)
        .map(|i| {
            let code = dadd((ipt[i], 0.0), (-f(144 + 4 * i), -f(160 + 4 * i)));
            dmul(code, (f(156), f(172)))
        })
        .collect();
    let lms: Vec<D> = (0..3)
        .map(|r| {
            let sum = (0..3).fold((0.0, 0.0), |s, k| {
                dadd(s, dmul((f(16 * r + 4 * k), 0.0), x[k]))
            });
            pq_eotf(sum)
        })
        .collect();
    let e: Vec<f32> = (0..3)
        .map(|r| {
            let m = |k: usize| (f(48 + 16 * r + 4 * k), f(96 + 16 * r + 4 * k));
            let sum = (0..3).fold((0.0, 0.0), |s, k| dadd(s, dmul(m(k), lms[k])));
            let o = pq_inverse(sum);
            o.0 + o.1
        })
        .collect();
    let (kr, kb) = (0.2627f32, 0.0593f32);
    let y = kr * e[0] + (1.0 - kr - kb) * e[1] + kb * e[2];
    [
        y,
        (e[2] - y) / (2.0 * (1.0 - kb)),
        (e[0] - y) / (2.0 * (1.0 - kr)),
    ]
}

/// Random narrow-range Y'CbCr through the strong fixture with a real stream's matrices: the
/// shader's arithmetic, done here in 32-bit floats as the shader does it, is within one code of
/// the reference but for one sample in 10,000 and never more than 16 off, luma and chroma each.
/// In plain 32-bit floats the same pictures came out up to 31 codes off.
#[test]
fn double_floats_convert_as_the_reference_does() {
    let mut rng = Rng(0x5DEE_CE66_D1A4_F87D);
    let limits = Limits::default();
    let size = [96u32, 64];
    let (w, cw) = (96usize, 48usize);
    let mut seen = [(0usize, 0u16, 0usize); 3];
    for tag in 0..6 {
        let step = fixture(tag, true);
        let bytes = params(&step).unwrap();
        let ipt = compose(&step.composer, &narrow_noise(&mut rng, size), &limits).unwrap();
        let want = to_hdr10(&step.conversion, &ipt, &limits).unwrap();
        let chroma = |p: usize, x: i64, y: i64| {
            let at = y.clamp(0, 31) as usize * cw + x.clamp(0, 47) as usize;
            f32::from(ipt.planes[p][at])
        };
        for (at, want_y) in want.planes[0].iter().enumerate() {
            let (px, py) = ((at % w) as f32, (at / w) as f32);
            let (fx, fy) = (px * 0.5, (py - 0.5) * 0.5);
            let (x0, y0) = (fx.floor(), fy.floor());
            let (dx, dy) = (fx - x0, fy - y0);
            let (x0, y0) = (x0 as i64, y0 as i64);
            let bil = |p: usize| {
                let top = chroma(p, x0, y0) * (1.0 - dx) + chroma(p, x0 + 1, y0) * dx;
                let bottom = chroma(p, x0, y0 + 1) * (1.0 - dx) + chroma(p, x0 + 1, y0 + 1) * dx;
                top * (1.0 - dy) + bottom * dy
            };
            let e = to_ycbcr(&bytes, [f32::from(ipt.planes[0][at]), bil(1), bil(2)]);
            let code = (876.0 * e[0] + 64.5).floor().clamp(0.0, 1023.0) as u16;
            let d = code.abs_diff(*want_y);
            seen[0] = (
                seen[0].0 + usize::from(d > 1),
                seen[0].1.max(d),
                seen[0].2 + 1,
            );
        }
        for at in 0..cw * 32 {
            let place = [(at % cw) as u32, (at / cw) as u32];
            let i = f32::from(luma_at_chroma(&ipt.planes[0], size, place));
            let pt = [1, 2].map(|p| f32::from(ipt.planes[p][at]));
            let e = to_ycbcr(&bytes, [i, pt[0], pt[1]]);
            for (p, v) in [(1usize, e[1]), (2, e[2])] {
                let code = (896.0 * v + 512.5).floor().clamp(0.0, 1023.0) as u16;
                let d = code.abs_diff(want.planes[p][at]);
                seen[p] = (
                    seen[p].0 + usize::from(d > 1),
                    seen[p].1.max(d),
                    seen[p].2 + 1,
                );
            }
        }
    }
    for (plane, (off, worst, n)) in ["Y", "Cb", "Cr"].iter().zip(seen) {
        assert!(
            worst <= 16 && off * 10_000 <= n,
            "{plane}: {off} of {n} over one, worst {worst}"
        );
    }
}
