//! A channel set's sub-header (ETSI TS 102 114, table 8-4).

use pieria_core::Error;

use super::{Band, ChannelSet, Context, RATES, SET_CHANNELS, check};
use crate::bits::Bits;

/// Columns of a primary set's downmix matrix by `nLLDownmixType` (table 8-8): the channels it
/// folds down to. A primary set's matrix has a row per channel and no row of scales, as
/// ffmpeg's decoder reads it (`docs/observations/dts-lossless.md`).
const FOLD_DOWN: [usize; 7] = [1, 2, 2, 3, 3, 4, 4];

/// The signed value a folded field codes: even codes the positive half, odd the negative, as
/// table 8-4 maps them.
pub(crate) fn unfold(code: u32) -> i32 {
    let half = (code >> 1) as i32;
    if code & 1 == 1 { -half - 1 } else { half }
}

impl ChannelSet {
    /// Reads the sub-header `data` starts with.
    pub(crate) fn read(data: &[u8], ctx: &Context<'_>) -> Result<Self, Error> {
        let mut r = Bits::new(data);
        let size = r.read(10)? as usize + 1;
        // The CRC first, so that only a sub-header that passes it is refused for what it says.
        check(data, 0, size)?;
        let channels = r.read(4)? as usize + 1;
        let original = r.read(channels as u32)? as u16;
        let resolution = r.read(5)? + 1;
        let width = r.read(5)? + 1;
        let sample_rate = RATES.get(r.read(4)? as usize).copied().unwrap_or(0);
        if r.read(2)? != 0 {
            return Err(r.unsupported("a DTS-HD lossless channel set at an interpolated rate"));
        }
        if r.read(2)? != 0 {
            return Err(r.unsupported("DTS-HD lossless replacement channel sets"));
        }
        if !ctx.one_to_one {
            return Err(r.unsupported("DTS-HD lossless channels that aren't speaker feeds"));
        }
        let primary = r.flag()?;
        let coded = r.flag()?;
        let downmix_embedded = coded && r.flag()?;
        let fold = if coded && primary {
            Some(r.read(3)? as usize)
        } else {
            None
        };
        let hierarchical = r.flag()?;
        let count = if !coded {
            0
        } else if let Some(t) = fold {
            let columns = FOLD_DOWN
                .get(t)
                .ok_or(r.invalid("a DTS-HD lossless downmix of an unused type"))?;
            channels * columns
        } else {
            // A row per channel and one of scales, a column per channel of the sets below it
            // in the hierarchy (8.3.2, DownmixCoeffs).
            let below: usize = ctx
                .before
                .iter()
                .filter(|s| s.primary || s.hierarchical)
                .map(|s| s.channels)
                .sum();
            (channels + 1) * below
        };
        let mut downmix = Vec::with_capacity(count);
        for _ in 0..count {
            downmix.push(r.read(9)? as u16);
        }
        if !r.flag()? {
            return Err(r.unsupported("DTS-HD lossless speakers placed by angles"));
        }
        let mask = r.read(ctx.common.mask_bits)?;
        if mask.count_ones() as usize != channels {
            return Err(r.invalid("a DTS-HD lossless channel mask that doesn't match its set"));
        }
        if sample_rate > 96_000 {
            return Err(r.unsupported("DTS-HD lossless audio above 96 kHz"));
        }
        if width > 24 || resolution > width {
            return Err(r.unsupported("DTS-HD lossless samples wider than 24 bits"));
        }
        let band = band(&mut r, channels, ctx)?;
        let abit_bits = match width {
            17.. => 5,
            9..=16 => 4,
            _ => 3,
        } + u32::from(ctx.common.sets > 1 && width <= 16);
        if r.position() + 16 > size * 8 {
            return Err(r.invalid("a DTS-HD lossless channel set header shorter than its fields"));
        }
        Ok(Self {
            size,
            channels,
            original,
            resolution,
            width,
            sample_rate,
            primary,
            downmix_embedded,
            hierarchical,
            downmix,
            mask,
            abit_bits,
            band,
        })
    }
}

/// Reads band 0's coding parameters.
fn band(r: &mut Bits<'_>, channels: usize, ctx: &Context<'_>) -> Result<Band, Error> {
    let mut b = Band::default();
    if r.flag()? {
        let bits = usize::BITS - (channels - 1).leading_zeros();
        let mut order = [0u8; SET_CHANNELS];
        let mut seen = 0u32;
        for slot in order.iter_mut().take(channels) {
            let to = r.read(bits)?;
            if to as usize >= channels || seen & (1 << to) != 0 {
                return Err(r.invalid("a DTS-HD lossless channel order that isn't one"));
            }
            seen |= 1 << to;
            *slot = to as u8;
        }
        b.order = Some(order);
        for c in b.pair_coefficients.iter_mut().take(channels / 2) {
            if r.flag()? {
                *c = unfold(r.read(7)?) as i8;
            }
        }
    }
    for order in b.adaptive.iter_mut().take(channels) {
        *order = r.read(4)? as u8;
    }
    for (fixed, &adaptive) in b.fixed.iter_mut().zip(&b.adaptive).take(channels) {
        if adaptive == 0 {
            *fixed = r.read(2)? as u8;
        }
    }
    for (coefficients, &order) in b.reflection.iter_mut().zip(&b.adaptive).take(channels) {
        for c in coefficients.iter_mut().take(usize::from(order)) {
            *c = unfold(r.read(8)?) as i8;
        }
    }
    if ctx.common.scalable_lsbs {
        b.lsb_size = r.read(ctx.common.size_bits)? as usize;
        for w in b.lsb_widths.iter_mut().take(channels) {
            *w = r.read(4)? as u8;
        }
        for w in b.width_adjust.iter_mut().take(channels) {
            *w = r.read(4)? as u8;
        }
    }
    Ok(b)
}
