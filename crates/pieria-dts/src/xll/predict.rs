//! Rebuilding a channel set's samples from its residuals (ETSI TS 102 114, 8.5.3 to 8.5.5 and
//! 8.6.1): inverse fixed and adaptive prediction, inverse pairwise channel decorrelation and the
//! original channel order, then the MSB and LSB parts put together.

use pieria_core::Error;

use super::header::{Band, ChannelSet, SET_CHANNELS};

/// The reflection coefficients of 8.5.4's `TABLE{}`: the quantized log-area ratios' indexes
/// mapped to reflection coefficients, times 2^16.
const REFLECTION: [i32; 128] = [
    0, 3070, 5110, 7140, 9156, 11154, 13132, 15085, 17010, 18904, 20764, 22588, 24373, 26117,
    27818, 29474, 31085, 32648, 34164, 35631, 37049, 38418, 39738, 41008, 42230, 43404, 44530,
    45609, 46642, 47630, 48575, 49477, 50337, 51157, 51937, 52681, 53387, 54059, 54697, 55302,
    55876, 56421, 56937, 57426, 57888, 58326, 58741, 59132, 59502, 59852, 60182, 60494, 60789,
    61066, 61328, 61576, 61809, 62029, 62236, 62431, 62615, 62788, 62951, 63105, 63250, 63386,
    63514, 63635, 63749, 63855, 63956, 64051, 64140, 64224, 64302, 64376, 64446, 64512, 64573,
    64631, 64686, 64737, 64785, 64830, 64873, 64913, 64950, 64986, 65019, 65050, 65079, 65107,
    65133, 65157, 65180, 65202, 65222, 65241, 65259, 65275, 65291, 65306, 65320, 65333, 65345,
    65357, 65368, 65378, 65387, 65396, 65405, 65413, 65420, 65427, 65434, 65440, 65446, 65451,
    65456, 65461, 65466, 65470, 65474, 65478, 65481, 65485, 65488, 65491,
];

/// `x * c` rounded and scaled down by 2^`shift`, as the specification's fixed-point products
/// are: adding half and shifting right.
fn scaled(x: i64, c: i64, shift: u32) -> i64 {
    (x * c + (1 << (shift - 1))) >> shift
}

/// The linear prediction coefficients, times 2^16, from a channel's reflection coefficient
/// indexes (8.5.4): `LP[k]` predicts from the sample `k + 1` back. They are held in 32 bits as
/// the specification's code holds them; the encoder keeps valid streams from overflowing them.
fn coefficients(indexes: &[i8], out: &mut [i64; 15]) -> Result<(), Error> {
    let mut c = [0i32; 15];
    for (order, &index) in indexes.iter().enumerate() {
        let entry = REFLECTION
            .get(usize::from(index.unsigned_abs()))
            .ok_or(Error::Invalid {
                at: 0,
                what: "a DTS-HD lossless reflection coefficient past its table",
            })?;
        let rc = if index < 0 { -entry } else { *entry };
        let before = c;
        for (m, slot) in c.iter_mut().enumerate().take(order) {
            let mirror = before.get(order - 1 - m).copied().unwrap_or(0);
            let product = scaled(i64::from(rc), i64::from(mirror), 16) as i32;
            *slot = before.get(m).copied().unwrap_or(0).wrapping_add(product);
        }
        if let Some(slot) = c.get_mut(order) {
            *slot = rc;
        }
    }
    *out = c.map(i64::from);
    Ok(())
}

/// Undoes a channel's adaptive prediction of `order` (8.5.4): from its `order`-th sample on,
/// each sample is the residual less the prediction from the samples before, the prediction
/// held to 24 bits.
fn adaptive(samples: &mut [i32], indexes: &[i8]) -> Result<(), Error> {
    let order = indexes.len();
    let mut lp = [0i64; 15];
    coefficients(indexes, &mut lp)?;
    // The coefficients oldest sample first, so that they line up with the history.
    let mut reversed = [0i64; 15];
    for (to, from) in reversed
        .iter_mut()
        .zip(lp.get(..order).unwrap_or_default().iter().rev())
    {
        *to = *from;
    }
    let reversed = reversed.get(..order).unwrap_or_default();
    for n in order..samples.len() {
        let (past, now) = samples.split_at_mut(n);
        let history = past.get(n - order..).unwrap_or_default();
        // A hostile stream can make the sum overflow; it wraps, as no valid stream reaches it.
        let sum = history.iter().zip(reversed).fold(0i64, |a, (&s, &c)| {
            a.wrapping_add(i64::from(s).wrapping_mul(c))
        });
        let prediction = (sum.wrapping_add(1 << 15) >> 16).clamp(-(1 << 23), (1 << 23) - 1);
        if let Some(x) = now.first_mut() {
            *x = x.wrapping_sub(prediction as i32);
        }
    }
    Ok(())
}

/// Undoes a fixed prediction of `order` (8.5.3): the residuals summed `order` times.
fn fixed(samples: &mut [i32], order: u8) {
    for _ in 0..order {
        let mut sum = 0i32;
        for x in samples.iter_mut() {
            sum = sum.wrapping_add(*x);
            *x = sum;
        }
    }
}

/// Rebuilds the samples of a channel set's channels, `samples[..set.channels]`, each `len`
/// long, from their residuals, and adds their LSB parts.
pub(crate) fn rebuild(
    set: &ChannelSet,
    fixed_lsb_width: u32,
    samples: &mut [Vec<i32>],
    lsbs: &[Vec<i32>],
    len: usize,
) -> Result<(), Error> {
    let b = &set.band;
    for (ch, s) in samples.iter_mut().enumerate().take(set.channels) {
        let s = s.get_mut(..len).unwrap_or_default();
        let order = b.adaptive.get(ch).copied().unwrap_or(0);
        if order > 0 {
            let indexes = b.reflection.get(ch).map_or(&[][..], |r| &r[..]);
            adaptive(s, indexes.get(..usize::from(order)).unwrap_or_default())?;
        } else {
            fixed(s, b.fixed.get(ch).copied().unwrap_or(0));
        }
    }
    decorrelate(b, samples, set.channels, len);
    assemble(b, fixed_lsb_width, samples, lsbs, set.channels, len);
    Ok(())
}

/// Undoes pairwise channel decorrelation (8.5.5): each pair's second channel gains its first
/// times the pair's coefficient over 8, then the channels go back to their original order.
fn decorrelate(b: &Band, samples: &mut [Vec<i32>], channels: usize, len: usize) {
    let Some(order) = b.order else { return };
    for (pair, &c) in b.pair_coefficients.iter().enumerate().take(channels / 2) {
        if c == 0 {
            continue;
        }
        if let Some([basis, other]) = samples.get_mut(2 * pair..2 * pair + 2) {
            for (x, &base) in other.iter_mut().zip(basis.iter()).take(len) {
                *x = x.wrapping_add(scaled(i64::from(base), i64::from(c), 3) as i32);
            }
        }
    }
    let mut moved: [Vec<i32>; SET_CHANNELS] = Default::default();
    for (ch, s) in samples.iter_mut().enumerate().take(channels) {
        if let Some(slot) = order.get(ch).and_then(|&to| moved.get_mut(usize::from(to))) {
            *slot = std::mem::take(s);
        }
    }
    for (s, m) in samples.iter_mut().zip(moved).take(channels) {
        *s = m;
    }
}

/// How far channel `ch`'s MSB part is shifted up over its LSB part (8.6.1).
pub(crate) fn lsb_shift(b: &Band, fixed_lsb_width: u32, ch: usize) -> u32 {
    let adjust = u32::from(b.width_adjust.get(ch).copied().unwrap_or(0));
    let width = u32::from(b.lsb_widths.get(ch).copied().unwrap_or(0));
    if fixed_lsb_width > 0 {
        fixed_lsb_width
    } else if adjust > 0 && width > 0 {
        width - 1 + adjust
    } else {
        width + adjust
    }
}

/// Puts each channel's MSB and LSB parts together (8.6.1).
fn assemble(
    b: &Band,
    fixed_lsb_width: u32,
    samples: &mut [Vec<i32>],
    lsbs: &[Vec<i32>],
    channels: usize,
    len: usize,
) {
    for ch in 0..channels {
        let adjust = u32::from(b.width_adjust.get(ch).copied().unwrap_or(0));
        let shift = lsb_shift(b, fixed_lsb_width, ch);
        if shift == 0 {
            continue;
        }
        let (Some(s), Some(l)) = (samples.get_mut(ch), lsbs.get(ch)) else {
            continue;
        };
        for (x, &lsb) in s.iter_mut().zip(l).take(len) {
            *x = x.wrapping_shl(shift).wrapping_add(lsb.wrapping_shl(adjust));
        }
    }
}
