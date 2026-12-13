//! Bit allocation (RFC 6716, 4.3.3): how the bits of a frame are shared between the bands'
//! fine energy and their shapes, from the allocation vectors, the trim, the boosts, and the
//! skip, intensity and dual stereo flags the frame codes along the way.

use super::tables::{ALLOCATION, CACHE_BITS, CACHE_CAPS, CACHE_INDEX, EBANDS, LOG_N, LOG2_FRAC};
use super::{BANDS, MAX_FINE_BITS};
use crate::range::BITRES;

mod choices;

pub(super) use choices::Choices;

/// Allocation vectors in [`ALLOCATION`].
const VECTORS: usize = 11;
/// Steps of the search between two allocation vectors.
const ALLOC_STEPS: u32 = 6;
/// Fine energy bits are offset by this against a band's fair share (in eighths of a bit).
const FINE_OFFSET: i32 = 21;

/// What the allocation gives each band, and what it decoded on the way.
#[derive(Debug, Clone)]
pub(super) struct Allocation {
    /// Bits for each band's shape, in eighths.
    pub pulses: [i32; BANDS],
    /// Fine energy bits per channel for each band.
    pub fine: [i32; BANDS],
    /// Whether each band is first in line for the bits left at the end.
    pub priority: [bool; BANDS],
    /// Bands from here up are coded with intensity stereo.
    pub intensity: usize,
    /// Whether the channels are coded separately below `intensity`.
    pub dual_stereo: bool,
    /// Bits over the bands' caps, for the shapes to share out.
    pub balance: i32,
    /// Bands up to here are coded; those after are skipped.
    pub coded: usize,
}

/// The width of band `band` in bins of the shortest transform.
pub(super) fn width(band: usize) -> i32 {
    let at = |i: usize| i32::from(EBANDS.get(i).copied().unwrap_or(0));
    at(band + 1) - at(band)
}

/// The first bin of band `band`, in bins of the shortest transform.
pub(super) fn start_bin(band: usize) -> i32 {
    i32::from(EBANDS.get(band).copied().unwrap_or(0))
}

/// The most bits each band's shape can use, in eighths (`init_caps`).
pub(super) fn caps(lm: usize, channels: usize) -> [i32; BANDS] {
    let mut cap = [0; BANDS];
    for (band, cap) in cap.iter_mut().enumerate() {
        let n = width(band) << lm;
        let row = BANDS * (2 * lm + channels - 1) + band;
        let c = i32::from(CACHE_CAPS.get(row).copied().unwrap_or(0));
        *cap = ((c + 64) * channels as i32 * n) >> 2;
    }
    cap
}

/// The pulse cache of band `band` for transforms of `lm`, as `(index, bits)` slices.
fn cache(band: usize, lm: i32) -> &'static [u8] {
    let row = usize::try_from(lm + 1).unwrap_or(0) * BANDS + band;
    let at = CACHE_INDEX.get(row).copied().unwrap_or(0);
    usize::try_from(at)
        .ok()
        .and_then(|at| CACHE_BITS.get(at..))
        .unwrap_or_default()
}

/// The most bits the cache of band `band` at `lm` holds: the cost of its most pulses.
pub(super) fn cache_max(band: usize, lm: i32) -> i32 {
    let c = cache(band, lm);
    let top = usize::from(c.first().copied().unwrap_or(0));
    i32::from(c.get(top).copied().unwrap_or(0))
}

/// The number of pseudo-pulses whose cost is closest to `bits` (`bits2pulses`).
pub(super) fn bits_to_pulses(band: usize, lm: i32, bits: i32) -> i32 {
    let c = cache(band, lm);
    let at = |i: i32| i32::from(c.get(usize::try_from(i).unwrap_or(0)).copied().unwrap_or(0));
    let mut lo = 0;
    let mut hi = at(0);
    let bits = bits - 1;
    for _ in 0..6 {
        let mid = (lo + hi + 1) >> 1;
        if at(mid) >= bits {
            hi = mid;
        } else {
            lo = mid;
        }
    }
    let below = if lo == 0 { -1 } else { at(lo) };
    if bits - below <= at(hi) - bits {
        lo
    } else {
        hi
    }
}

/// What `pulses` pseudo-pulses cost in band `band` at `lm`, in eighths (`pulses2bits`).
pub(super) fn pulses_to_bits(band: usize, lm: i32, pulses: i32) -> i32 {
    if pulses == 0 {
        return 0;
    }
    let c = cache(band, lm);
    i32::from(
        c.get(usize::try_from(pulses).unwrap_or(0))
            .copied()
            .unwrap_or(0),
    ) + 1
}

/// The number of pulses a number of pseudo-pulses stands for (`get_pulses`).
pub(super) fn pulses(q: i32) -> i32 {
    if q < 8 {
        q
    } else {
        (8 + (q & 7)) << ((q >> 3) - 1)
    }
}

/// The inputs of [`compute`].
pub(super) struct Request<'a> {
    pub start: usize,
    pub end: usize,
    /// Each band's boost, in eighths.
    pub offsets: &'a [i32; BANDS],
    pub caps: &'a [i32; BANDS],
    pub trim: i32,
    /// The bits to share, in eighths.
    pub total: i32,
    pub channels: usize,
    pub lm: usize,
}

/// Shares out the frame's bits (`compute_allocation`, 4.3.3).
#[expect(
    clippy::indexing_slicing,
    reason = "bands run over start..end, clamped here to the arrays' length"
)]
pub(super) fn compute(rd: &mut impl Choices, req: &Request<'_>) -> Allocation {
    let end = req.end.clamp(1, BANDS);
    let req = &Request {
        start: req.start.min(end - 1),
        end,
        ..*req
    };
    let (start, end, c, lm) = (req.start, req.end, req.channels as i32, req.lm);
    let mut total = req.total.max(0);
    let mut skip_start = start;
    let skip_rsv = if total >= 1 << BITRES { 1 << BITRES } else { 0 };
    total -= skip_rsv;
    let mut intensity_rsv = 0;
    let mut dual_stereo_rsv = 0;
    if c == 2 {
        intensity_rsv = i32::from(LOG2_FRAC.get(end - start).copied().unwrap_or(0));
        if intensity_rsv > total {
            intensity_rsv = 0;
        } else {
            total -= intensity_rsv;
            dual_stereo_rsv = if total >= 1 << BITRES { 1 << BITRES } else { 0 };
            total -= dual_stereo_rsv;
        }
    }
    let (thresh, trim_offset) = thresholds(req);
    let vector = |v: usize, j: usize| {
        let a = i32::from(ALLOCATION.get(v * BANDS + j).copied().unwrap_or(0));
        (c * width(j) * a) << lm >> 2
    };
    let mut lo = 1;
    let mut hi = VECTORS - 1;
    while lo <= hi {
        let mid = (lo + hi) >> 1;
        let mut done = false;
        let mut psum = 0;
        for j in (start..end).rev() {
            let mut bits = vector(mid, j);
            if bits > 0 {
                bits = (bits + trim_offset[j]).max(0);
            }
            bits += req.offsets[j];
            if bits >= thresh[j] || done {
                done = true;
                psum += bits.min(req.caps[j]);
            } else if bits >= c << BITRES {
                psum += c << BITRES;
            }
        }
        if psum > total {
            hi = mid - 1;
        } else {
            lo = mid + 1;
        }
    }
    let hi = lo;
    let lo = lo - 1;
    let mut bits1 = [0; BANDS];
    let mut bits2 = [0; BANDS];
    for j in start..end {
        let mut b1 = vector(lo, j);
        let mut b2 = if hi >= VECTORS {
            req.caps[j]
        } else {
            vector(hi, j)
        };
        if b1 > 0 {
            b1 = (b1 + trim_offset[j]).max(0);
        }
        if b2 > 0 {
            b2 = (b2 + trim_offset[j]).max(0);
        }
        if lo > 0 {
            b1 += req.offsets[j];
        }
        b2 += req.offsets[j];
        if req.offsets[j] > 0 {
            skip_start = j;
        }
        bits1[j] = b1;
        bits2[j] = (b2 - b1).max(0);
    }
    let curve = Curve {
        bits1: &bits1,
        bits2: &bits2,
        thresh: &thresh,
        skip_start,
        skip_rsv,
        intensity_rsv,
        dual_stereo_rsv,
    };
    interpolate(rd, req, &curve, total)
}

/// Each band's threshold below which it gets no shape bits, and its trim offset, the tilt the
/// allocation trim gives the curve.
fn thresholds(req: &Request<'_>) -> ([i32; BANDS], [i32; BANDS]) {
    let (start, end, c, lm) = (req.start, req.end, req.channels as i32, req.lm);
    let mut thresh = [0; BANDS];
    let mut trim_offset = [0; BANDS];
    let bands = thresh.iter_mut().zip(trim_offset.iter_mut()).enumerate();
    for (j, (thresh, trim)) in bands.take(end).skip(start) {
        let n = width(j);
        *thresh = (c << BITRES).max(((3 * n) << lm << BITRES) >> 4);
        *trim = (c
            * n
            * (req.trim - 5 - lm as i32)
            * (end - j - 1) as i32
            * (1 << (lm as u32 + BITRES)))
            >> 6;
        if n << lm == 1 {
            *trim -= c << BITRES;
        }
    }
    (thresh, trim_offset)
}

/// The allocation curve between the two vectors [`compute`] settled on.
struct Curve<'a> {
    bits1: &'a [i32; BANDS],
    bits2: &'a [i32; BANDS],
    thresh: &'a [i32; BANDS],
    skip_start: usize,
    skip_rsv: i32,
    intensity_rsv: i32,
    dual_stereo_rsv: i32,
}

/// Finds the point on the curve that spends the bits, then decodes which bands are skipped and
/// the stereo parameters (`interp_bits2pulses`).
fn interpolate(
    rd: &mut impl Choices,
    req: &Request<'_>,
    curve: &Curve<'_>,
    total: i32,
) -> Allocation {
    let start = req.start;
    let (bits, psum) = search(req, curve, total);
    let Skipped {
        mut bits,
        psum,
        mut total,
        coded,
        intensity_rsv,
    } = skip(
        rd,
        req,
        curve,
        Skipped {
            bits,
            psum,
            total,
            coded: req.end,
            intensity_rsv: curve.intensity_rsv,
        },
    );
    let mut intensity = 0;
    let mut dual_stereo_rsv = curve.dual_stereo_rsv;
    if intensity_rsv > 0 {
        intensity = rd.intensity(start, coded);
    }
    if intensity <= start {
        total += dual_stereo_rsv;
        dual_stereo_rsv = 0;
    }
    let dual_stereo = dual_stereo_rsv > 0 && rd.dual_stereo();
    let span = start_bin(coded) - start_bin(start);
    let mut left = total - psum;
    let percoeff = left / span;
    left -= span * percoeff;
    for (j, b) in bits.iter_mut().enumerate().take(coded).skip(start) {
        *b += percoeff * width(j);
    }
    for (j, b) in bits.iter_mut().enumerate().take(coded).skip(start) {
        let tmp = left.min(width(j));
        *b += tmp;
        left -= tmp;
    }
    let mut out = Allocation {
        pulses: bits,
        fine: [0; BANDS],
        priority: [false; BANDS],
        intensity,
        dual_stereo,
        balance: 0,
        coded,
    };
    fine_bits(&mut out, req, start, coded, req.end);
    out
}

/// The bisection between the two vectors: each band's bits at the point that spends the
/// most without going over `total`, and their sum.
#[expect(
    clippy::indexing_slicing,
    reason = "bands run over start..end, which compute clamps to the arrays' length"
)]
fn search(req: &Request<'_>, curve: &Curve<'_>, total: i32) -> ([i32; BANDS], i32) {
    let (start, end) = (req.start, req.end);
    let alloc_floor = (req.channels as i32) << BITRES;
    let mut lo = 0;
    let mut hi = 1 << ALLOC_STEPS;
    for _ in 0..ALLOC_STEPS {
        let mid = (lo + hi) >> 1;
        let mut psum = 0;
        let mut done = false;
        for j in (start..end).rev() {
            let tmp = curve.bits1[j] + ((mid * curve.bits2[j]) >> ALLOC_STEPS);
            if tmp >= curve.thresh[j] || done {
                done = true;
                psum += tmp.min(req.caps[j]);
            } else if tmp >= alloc_floor {
                psum += alloc_floor;
            }
        }
        if psum > total {
            hi = mid;
        } else {
            lo = mid;
        }
    }
    let mut bits = [0; BANDS];
    let mut psum = 0;
    let mut done = false;
    for j in (start..end).rev() {
        let mut tmp = curve.bits1[j] + ((lo * curve.bits2[j]) >> ALLOC_STEPS);
        if tmp < curve.thresh[j] && !done {
            tmp = if tmp >= alloc_floor { alloc_floor } else { 0 };
        } else {
            done = true;
        }
        tmp = tmp.min(req.caps[j]);
        bits[j] = tmp;
        psum += tmp;
    }
    (bits, psum)
}

/// The allocation as band skipping changes it.
struct Skipped {
    bits: [i32; BANDS],
    psum: i32,
    total: i32,
    /// Bands up to here are coded.
    coded: usize,
    intensity_rsv: i32,
}

/// Codes which bands at the top are skipped, from the top down, giving their bits back to
/// the bands below (4.3.3).
#[expect(
    clippy::indexing_slicing,
    reason = "j runs down from end - 1, which compute clamps to the arrays' length"
)]
fn skip(rd: &mut impl Choices, req: &Request<'_>, curve: &Curve<'_>, mut s: Skipped) -> Skipped {
    let start = req.start;
    let alloc_floor = (req.channels as i32) << BITRES;
    loop {
        let j = s.coded - 1;
        if j <= curve.skip_start {
            s.total += curve.skip_rsv;
            break;
        }
        let span = start_bin(s.coded) - start_bin(start);
        let mut left = s.total - s.psum;
        let percoeff = left / span;
        left -= span * percoeff;
        let rem = (left - (start_bin(j) - start_bin(start))).max(0);
        let band_width = start_bin(s.coded) - start_bin(j);
        let mut band_bits = s.bits[j] + percoeff * band_width + rem;
        if band_bits >= curve.thresh[j].max(alloc_floor + (1 << BITRES)) {
            if rd.keep(j, band_bits, band_width, req.lm) {
                break;
            }
            s.psum += 1 << BITRES;
            band_bits -= 1 << BITRES;
        }
        s.psum -= s.bits[j] + s.intensity_rsv;
        if s.intensity_rsv > 0 {
            s.intensity_rsv = i32::from(LOG2_FRAC.get(j - start).copied().unwrap_or(0));
        }
        s.psum += s.intensity_rsv;
        if band_bits >= alloc_floor {
            s.psum += alloc_floor;
            s.bits[j] = alloc_floor;
        } else {
            s.bits[j] = 0;
        }
        s.coded -= 1;
    }
    s
}

/// Splits each coded band's bits between fine energy and its shape, and gives skipped bands'
/// bits to fine energy.
#[expect(
    clippy::indexing_slicing,
    reason = "bands run over start..end, which compute clamps to the arrays' length"
)]
fn fine_bits(out: &mut Allocation, req: &Request<'_>, start: usize, coded: usize, end: usize) {
    let c = req.channels as i32;
    let stereo = u32::from(c > 1);
    let log_m = (req.lm as i32) << BITRES;
    let mut balance = 0;
    for j in start..coded {
        let n = width(j) << req.lm;
        let bits = &mut out.pulses[j];
        let fine = &mut out.fine[j];
        let priority = &mut out.priority[j];
        *bits += balance;
        let mut excess;
        if n > 1 {
            excess = (*bits - req.caps[j]).max(0);
            *bits -= excess;
            let den = c * n + i32::from(c == 2 && n > 2 && !out.dual_stereo && j < out.intensity);
            let nc_log_n = den * (i32::from(LOG_N.get(j).copied().unwrap_or(0)) + log_m);
            let mut offset = (nc_log_n >> 1) - den * FINE_OFFSET;
            if n == 2 {
                offset += den << BITRES >> 2;
            }
            if *bits + offset < (den * 2) << BITRES {
                offset += nc_log_n >> 2;
            } else if *bits + offset < (den * 3) << BITRES {
                offset += nc_log_n >> 3;
            }
            *fine = ((*bits + offset + (den << (BITRES - 1))) / (den << BITRES)).max(0);
            if c * *fine > *bits >> BITRES {
                *fine = *bits >> stereo >> BITRES;
            }
            *fine = (*fine).min(MAX_FINE_BITS);
            *priority = *fine * (den << BITRES) >= *bits + offset;
            *bits -= (c * *fine) << BITRES;
        } else {
            excess = (*bits - (c << BITRES)).max(0);
            *bits -= excess;
            *fine = 0;
            *priority = true;
        }
        if excess > 0 {
            let extra_fine = (excess >> (stereo + BITRES)).min(MAX_FINE_BITS - *fine);
            *fine += extra_fine;
            let extra_bits = (extra_fine * c) << BITRES;
            *priority = extra_bits >= excess - balance;
            excess -= extra_bits;
        }
        balance = excess;
    }
    out.balance = balance;
    for j in coded..end {
        out.fine[j] = out.pulses[j] >> stereo >> BITRES;
        out.pulses[j] = 0;
        out.priority[j] = out.fine[j] < 1;
    }
}
