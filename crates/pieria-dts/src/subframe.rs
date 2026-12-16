//! One subframe (ETSI TS 102 114, 5.5 and 5.6): its side information, the vector-quantized
//! subbands, the LFE channel's decimated samples, then up to four subsubframes of eight samples
//! for every other subband, ADPCM-predicted where the side information says.

use pieria_core::Error;

use crate::bits::Bits;
use crate::header::{BANDS, CHANNELS, Header};
use crate::huffman;
use crate::sample::Sample;
use crate::tables::{JOINT, RMS_6, RMS_7, STEP};

pub(crate) use prediction::{History, keep};

/// Subband samples per subband in a frame at most: 128 blocks of 32 PCM samples.
pub(crate) const SLOTS: usize = 128;
/// The LFE channel's decimated samples in a frame at most: 4 per subsubframe at `LFF` 2, and at
/// most 16 subsubframes in a frame's 128 slots.
pub(crate) const LFE_SAMPLES: usize = 64;
/// Subband samples per subsubframe.
pub(crate) const PER_SUBSUBFRAME: usize = 8;

/// Each primary channel's subband samples over a frame, by channel, slot and subband: a slot's
/// 32 together, as the filter bank takes them.
pub(crate) type Subbands<S = f32> = [[[S; BANDS]; SLOTS]; CHANNELS];

/// What a subframe's side information says (table 5-28).
#[derive(Debug, Clone)]
struct Side {
    /// Subsubframes, `SSC` + 1.
    subsubframes: usize,
    /// Each subband's ADPCM code book index, `PVQ`, where it is predicted (`PMODE` 1).
    pvq: [[Option<u16>; BANDS]; CHANNELS],
    /// Each subband's quantizer, `ABITS`.
    abits: [[u8; BANDS]; CHANNELS],
    /// Each subband's transient mode, `TMODE`: the subsubframe its second scale factor starts.
    tmode: Transients,
    /// Each subband's scale factors, before and after a transient: levels of D.1.
    scales: [[[u32; 2]; BANDS]; CHANNELS],
    /// Each subband's scale factor for joint intensity coding.
    joint: [[f32; BANDS]; CHANNELS],
}

/// What a decoded subframe adds to the frame.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Decoded {
    /// Subband samples per subband it held.
    pub(crate) slots: usize,
    /// Its dynamic range coefficient's index (D.4), if the frame carries them.
    pub(crate) range: Option<u8>,
    /// Whether ADPCM prediction took samples from the frame before.
    pub(crate) history: bool,
    /// Each channel's transient modes, `TMODE`, by subband, which XBR takes (6.3.7).
    pub(crate) tmode: Transients,
}

/// Each channel's transient modes by subband.
pub(crate) type Transients = [[u8; BANDS]; CHANNELS];

/// Decodes the subframe `r` is at into `out` from slot `at`, and its LFE samples onto `lfe`;
/// ADPCM prediction takes the frame's first slots from `before`. A core subframe says how many
/// subsubframes it has; an extension's (XCH, XXCH: tables 6-19 and 6-24) has as many as the
/// core's subframe it goes with, `subsubframes`, and starts at its prediction modes.
pub(crate) fn decode<S: Sample>(
    r: &mut Bits<'_>,
    h: &Header,
    at: usize,
    out: &mut Subbands<S>,
    before: &History<S>,
    lfe: &mut Vec<S>,
    subsubframes: Option<usize>,
) -> Result<Decoded, Error> {
    let side = side(r, h, subsubframes)?;
    let range = if h.dynamic_range {
        Some(r.read(8)? as u8)
    } else {
        None
    };
    if h.crc_present {
        r.skip(16)?; // SICRC, which 5.5.1 says not to test
    }
    let slots = side.subsubframes * PER_SUBSUBFRAME;
    if at + slots > h.blocks {
        return Err(r.invalid("DTS subframes with more samples than the frame"));
    }
    vectors(r, h, &side, at..at + slots, out)?;
    if h.lff > 0 {
        read_lfe(r, h, side.subsubframes, lfe)?;
    }
    for sub in 0..side.subsubframes {
        audio(r, h, &side, sub, at + sub * PER_SUBSUBFRAME, out, before)?;
        if (sub + 1 == side.subsubframes || h.sync_each) && r.read(16)? != 0xffff {
            return Err(r.invalid("a DTS subsubframe without its DSYNC word"));
        }
    }
    joint(h, &side, at..at + slots, out);
    // Only a frame's first slots are predicted from the frame before.
    let history = at < 4
        && (0..h.channels).any(|ch| {
            let predicted = side.pvq.get(ch).into_iter().flatten().take(coded(h, ch));
            predicted.into_iter().any(Option::is_some)
        });
    Ok(Decoded {
        slots,
        range,
        history,
        tmode: side.tmode,
    })
}

/// Reads a subframe's side information up to the dynamic range coefficient; an extension's
/// subframe has `known` subsubframes.
fn side(r: &mut Bits<'_>, h: &Header, known: Option<usize>) -> Result<Side, Error> {
    let subsubframes = match known {
        Some(n) => n,
        None => {
            let n = r.read(2)? as usize + 1;
            if r.read(3)? != 0 {
                return Err(r.unsupported("a DTS termination frame with a partial subsubframe"));
            }
            n
        }
    };
    let mut side = Side {
        subsubframes,
        pvq: [[None; BANDS]; CHANNELS],
        abits: [[0; BANDS]; CHANNELS],
        tmode: [[0; BANDS]; CHANNELS],
        scales: [[[0; 2]; BANDS]; CHANNELS],
        joint: [[0.0; BANDS]; CHANNELS],
    };
    predictors(r, h, &mut side)?;
    for ch in 0..h.channels {
        allocation(r, h, ch, &mut side)?;
    }
    if subsubframes > 1 {
        for ch in 0..h.channels {
            transients(r, h, ch, &mut side)?;
        }
    }
    for ch in 0..h.channels {
        scale_factors(r, h, ch, &mut side)?;
    }
    joint_scales(r, h, &mut side)?;
    Ok(side)
}

/// Reads which subbands are predicted, `PMODE`, then the code book index of each, `PVQ`.
fn predictors(r: &mut Bits<'_>, h: &Header, side: &mut Side) -> Result<(), Error> {
    for (pvq, &bands) in side.pvq.iter_mut().zip(&h.subbands).take(h.channels) {
        for p in pvq.iter_mut().take(bands) {
            // A placeholder until PVQ is read.
            *p = r.flag()?.then_some(0);
        }
    }
    for p in side.pvq.iter_mut().take(h.channels).flatten() {
        if p.is_some() {
            *p = Some(r.read(12)? as u16);
        }
    }
    Ok(())
}

/// The coded subbands of channel `ch`: those below its first vector-quantized one.
fn coded(h: &Header, ch: usize) -> usize {
    h.vq_start.get(ch).copied().unwrap_or(0).min(BANDS)
}

/// Reads channel `ch`'s bit allocation indexes, `ABITS`.
fn allocation(r: &mut Bits<'_>, h: &Header, ch: usize, side: &mut Side) -> Result<(), Error> {
    let bhuff = h.bhuff.get(ch).copied().unwrap_or(0);
    let book = huffman::abits(bhuff);
    for a in side
        .abits
        .get_mut(ch)
        .into_iter()
        .flatten()
        .take(coded(h, ch))
    {
        let index = match book {
            // The books code `ABITS` 1 to 12 (D.5.6).
            Some(book) => book.index(r)? + 1,
            None => r.read(if bhuff == 5 { 4 } else { 5 })?,
        };
        if index as usize >= STEP.len() {
            return Err(r.invalid("a DTS bit allocation index past 26"));
        }
        *a = index as u8;
    }
    Ok(())
}

/// Reads channel `ch`'s transient modes, `TMODE`, of subbands with bits.
fn transients(r: &mut Bits<'_>, h: &Header, ch: usize, side: &mut Side) -> Result<(), Error> {
    let Some(book) = h.thuff.get(ch).and_then(|&t| huffman::tmode(t)) else {
        return Ok(());
    };
    let (Some(abits), Some(tmode)) = (side.abits.get(ch), side.tmode.get_mut(ch)) else {
        return Ok(());
    };
    for (t, _) in tmode
        .iter_mut()
        .zip(abits)
        .take(coded(h, ch))
        .filter(|(_, a)| **a > 0)
    {
        *t = book.index(r)? as u8;
    }
    Ok(())
}

/// Reads one scale factor index by `shuff` (table 5-24): a Huffman-coded difference from `sum`
/// or a 6- or 7-bit index; gives the new index.
fn scale_index(r: &mut Bits<'_>, shuff: u8, sum: i32) -> Result<i32, Error> {
    Ok(match huffman::scales(shuff) {
        Some(book) => sum + book.signed(r)?,
        None => r.read(if shuff == 6 { 7 } else { 6 })? as i32,
    })
}

/// Reads channel `ch`'s scale factors, `SCALES`, of subbands with bits: one, or two where a
/// transient splits the subframe.
fn scale_factors(r: &mut Bits<'_>, h: &Header, ch: usize, side: &mut Side) -> Result<(), Error> {
    let shuff = h.shuff.get(ch).copied().unwrap_or(0);
    let table: &[u32] = if shuff == 6 { &RMS_7 } else { &RMS_6 };
    let (Some(abits), Some(tmode), Some(scales)) = (
        side.abits.get(ch),
        side.tmode.get(ch),
        side.scales.get_mut(ch),
    ) else {
        return Ok(());
    };
    let Some((low, high)) = scales.split_at_mut_checked(coded(h, ch)) else {
        return Ok(());
    };
    let coded_bands = abits
        .iter()
        .zip(tmode)
        .zip(low)
        .filter(|((a, _), _)| **a > 0)
        .flat_map(|((_, &t), pair)| pair.iter_mut().take(if t > 0 { 2 } else { 1 }));
    // Then one for each vector-quantized subband, the sum running on.
    let active = h.subbands.get(ch).copied().unwrap_or(0);
    let vq_bands = high
        .iter_mut()
        .take(active.saturating_sub(coded(h, ch)))
        .filter_map(|pair| pair.first_mut());
    let mut sum = 0;
    for scale in coded_bands.chain(vq_bands) {
        sum = scale_index(r, shuff, sum)?;
        let level = usize::try_from(sum).ok().and_then(|s| table.get(s));
        *scale = *level.ok_or(r.invalid("a DTS scale factor index past its table"))?;
    }
    Ok(())
}

/// Reads the scale factors of joint intensity coding, `JOIN_SCALES`, for the subbands each
/// channel takes from its source: from its own active subbands up to the source's.
fn joint_scales(r: &mut Bits<'_>, h: &Header, side: &mut Side) -> Result<(), Error> {
    let mut books = [0u8; CHANNELS];
    for (ch, book) in books.iter_mut().enumerate().take(h.channels) {
        if h.joint.get(ch).copied().flatten().is_some() {
            *book = r.read(3)? as u8;
            if *book == 7 {
                return Err(r.invalid("a DTS code book selector the specification calls invalid"));
            }
        }
    }
    for ch in 0..h.channels {
        let Some(source) = h.joint.get(ch).copied().flatten() else {
            continue;
        };
        let from = h.subbands.get(ch).copied().unwrap_or(0);
        let to = h.subbands.get(source).copied().unwrap_or(0);
        let shuff = books.get(ch).copied().unwrap_or(0);
        for scale in side
            .joint
            .get_mut(ch)
            .into_iter()
            .flatten()
            .take(to)
            .skip(from)
        {
            let index = usize::try_from(scale_index(r, shuff, 0)? + 64).ok();
            let joint = index.and_then(|i| JOINT.get(i));
            *scale = *joint.ok_or(r.invalid("a DTS joint scale factor index past its table"))?;
        }
    }
    Ok(())
}

/// Reads a subframe's decimated LFE samples and their scale factor onto `lfe`.
fn read_lfe<S: Sample>(
    r: &mut Bits<'_>,
    h: &Header,
    subsubframes: usize,
    lfe: &mut Vec<S>,
) -> Result<(), Error> {
    let count = 2 * usize::from(h.lff) * subsubframes;
    let mut codes = [0i32; 2 * 2 * 4];
    for code in codes.iter_mut().take(count) {
        *code = r.signed(8)?;
    }
    let index = r.read(8)? as usize;
    let scale = *RMS_7
        .get(index)
        .ok_or(r.invalid("a DTS LFE scale factor index past its table"))?;
    lfe.extend(codes.iter().take(count).map(|&c| S::lfe(c, scale)));
    Ok(())
}

/// Block codes by `ABITS` 1 to 7: levels, and bits for four samples (D.6).
const BLOCK_CODES: [(u32, u32); 7] = [
    (3, 7),
    (5, 10),
    (7, 12),
    (9, 13),
    (13, 15),
    (17, 17),
    (25, 19),
];

/// Reads one subsubframe's eight samples of every coded subband of every channel into slot `at`
/// on, scaled by their quantizers' steps and their scale factors (table 5-29), then undoes ADPCM
/// where it was used, the frame's first slots predicted from `before`.
fn audio<S: Sample>(
    r: &mut Bits<'_>,
    h: &Header,
    side: &Side,
    sub: usize,
    at: usize,
    out: &mut Subbands<S>,
    before: &History<S>,
) -> Result<(), Error> {
    for ch in 0..h.channels {
        let (Some(abits), Some(tmode), Some(scales), Some(pvq), Some(bands), Some(before)) = (
            side.abits.get(ch),
            side.tmode.get(ch),
            side.scales.get(ch),
            side.pvq.get(ch),
            out.get_mut(ch),
            before.get(ch),
        ) else {
            continue;
        };
        let active = h.subbands.get(ch).copied().unwrap_or(0);
        for n in 0..coded(h, ch) {
            let a = abits.get(n).copied().unwrap_or(0);
            let mut q = [0i32; PER_SUBSUBFRAME];
            // Subbands past the active ones are zero (5.4.3), whatever they code.
            let mut scale = None;
            if a > 0 {
                let adjust = samples(r, h, ch, a, &mut q)?;
                let t = usize::from(tmode.get(n).copied().unwrap_or(0));
                let which = usize::from(t > 0 && sub >= t);
                let factor = scales.get(n).and_then(|p| p.get(which)).copied();
                scale = factor.filter(|_| n < active).map(|f| (f, adjust));
            }
            let slots = bands
                .get_mut(at..at + PER_SUBSUBFRAME)
                .into_iter()
                .flatten();
            for (x, &q) in slots.filter_map(|slot| slot.get_mut(n)).zip(&q) {
                *x = scale.map_or(S::default(), |(f, adjust)| S::dequantize(q, a, f, adjust));
            }
            // Predicted even with no bits: the residual is then zero (5.6).
            if let Some(index) = pvq.get(n).copied().flatten() {
                let c = prediction::coefficients(index);
                prediction::inverse(bands, before, n, at, PER_SUBSUBFRAME, c);
            }
        }
    }
    Ok(())
}

/// Reads each channel's vector-quantized subbands' code book indexes, `HFREQ`, and fills their
/// samples at `slots` from the vectors, scaled by their scale factors (table 5-29).
fn vectors<S: Sample>(
    r: &mut Bits<'_>,
    h: &Header,
    side: &Side,
    slots: std::ops::Range<usize>,
    out: &mut Subbands<S>,
) -> Result<(), Error> {
    for ch in 0..h.channels {
        let (Some(scales), Some(bands)) = (side.scales.get(ch), out.get_mut(ch)) else {
            continue;
        };
        let active = h.subbands.get(ch).copied().unwrap_or(0);
        for n in coded(h, ch)..active {
            let index = r.read(10)? as u16;
            let scale = scales.get(n).and_then(|p| p.first()).copied();
            let scale = scale.unwrap_or(0);
            prediction::vector(bands, n, slots.start, slots.len(), index, scale);
        }
    }
    Ok(())
}

/// Reads the eight quantization indexes of one subband with quantizer `a` of channel `ch` into
/// `q`, and gives the scale factor adjustment its code book brings.
fn samples(r: &mut Bits<'_>, h: &Header, ch: usize, a: u8, q: &mut [i32; 8]) -> Result<f32, Error> {
    let q_index = usize::from(a) - 1;
    let sel = h
        .sel
        .get(ch)
        .and_then(|s| s.get(q_index))
        .copied()
        .unwrap_or(0);
    if codes(r, a, sel, q)? {
        return Ok(h
            .adjust
            .get(ch)
            .and_then(|s| s.get(q_index))
            .copied()
            .unwrap_or(1.0));
    }
    Ok(1.0)
}

/// Reads eight quantization indexes of quantizer `a`, 1 to 26, coded as `sel` chooses (table
/// 5-26): by a Huffman code book, a block code or plain words. Says whether it was Huffman.
pub(crate) fn codes(r: &mut Bits<'_>, a: u8, sel: u8, q: &mut [i32; 8]) -> Result<bool, Error> {
    let q_index = usize::from(a).saturating_sub(1);
    if let Some(book) = huffman::audio(a, sel) {
        for x in q.iter_mut() {
            *x = book.signed(r)?;
        }
        return Ok(true);
    }
    if let Some(&(levels, bits)) = BLOCK_CODES.get(q_index) {
        let offset = (levels as i32 - 1) / 2;
        for four in q.as_chunks_mut::<4>().0 {
            let mut code = r.read(bits)?;
            for x in four.iter_mut() {
                *x = (code % levels) as i32 - offset;
                code /= levels;
            }
            if code != 0 {
                return Err(r.invalid("a DTS block code past its levels"));
            }
        }
    } else {
        // No further encoding: two's complement words of ABITS − 3 bits.
        for x in q.iter_mut() {
            *x = r.signed(u32::from(a) - 3)?;
        }
    }
    Ok(false)
}

/// Fills the subbands each channel takes from its joint intensity source, slots `range`.
fn joint<S: Sample>(h: &Header, side: &Side, range: std::ops::Range<usize>, out: &mut Subbands<S>) {
    for ch in 0..h.channels {
        let Some(source) = h.joint.get(ch).copied().flatten() else {
            continue;
        };
        let from = h.subbands.get(ch).copied().unwrap_or(0);
        let to = h.subbands.get(source).copied().unwrap_or(0).max(from);
        let scales = side
            .joint
            .get(ch)
            .and_then(|j| j.get(from..to))
            .unwrap_or_default();
        for t in range.clone() {
            let Some(&input) = out.get(source).and_then(|c| c.get(t)) else {
                continue;
            };
            let Some(slot) = out.get_mut(ch).and_then(|c| c.get_mut(t)) else {
                continue;
            };
            let bands = slot.iter_mut().zip(input).skip(from);
            for ((x, s), scale) in bands.zip(scales) {
                *x = S::scaled(s, *scale);
            }
        }
    }
}

mod prediction;

#[cfg(test)]
mod tests;
