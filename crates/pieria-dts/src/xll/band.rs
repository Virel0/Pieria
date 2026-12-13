//! Unpacking one channel set's data in one segment of frequency band 0 (ETSI TS 102 114,
//! 8.5.2): the coding parameters, the entropy codes of the MSB part (binary, Rice and hybrid
//! Rice), and the binary codes of the LSB part.

use pieria_core::Error;

use super::header::{ChannelSet, Common, SET_CHANNELS, crc16};
use crate::bits::Bits;

/// One channel's coding parameters, or every channel's (8.5.2.2).
#[derive(Debug, Clone, Copy, Default)]
struct Parameters {
    /// Rice codes rather than binary ones.
    rice: bool,
    /// The width of hybrid Rice's isolated samples' binary codes, 0 without hybrid Rice.
    aux: u32,
    /// The code parameter of part 1 of segment 0, and of the rest.
    abit0: u32,
    abit: u32,
}

/// The coding parameters a segment may hand on to the next (`bUseSegStateCodeParm`).
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct State {
    /// Whether one set of parameters serves every channel (`ncSegType` 1).
    common: bool,
    /// Each parameter set's.
    sets: [Parameters; SET_CHANNELS],
    /// Whether the parameters were read in segment 0, so that the segment starts with part 1.
    /// A later segment that reuses them starts with part 1 too: the specification's syntax
    /// keeps `m_panSamplPart0` with the parameters, and ffmpeg's decoder reads such streams so
    /// (`docs/observations/dts-lossless.md`).
    part1: bool,
}

/// Where one segment's samples go: the first sample's index in each channel's buffer, the
/// segment's samples per channel, and its index.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Place {
    pub(crate) at: usize,
    pub(crate) len: usize,
    pub(crate) segment: usize,
}

/// The signed value of a folded code: even codes the positive half, odd the negative.
fn unfold(code: u64) -> Result<i32, Error> {
    let half = i32::try_from(code >> 1).map_err(|_| Error::Invalid {
        at: 0,
        what: "a DTS-HD lossless residual too large for 32 bits",
    })?;
    Ok(if code & 1 == 1 { -half - 1 } else { half })
}

/// Reads a Rice code with parameter `k`: zeros ended by a one, then `k` bits. Most codes fit
/// in the next 32 bits and are read from one load.
#[inline]
fn rice(r: &mut Bits<'_>, k: u32) -> Result<u64, Error> {
    let word = r.peek(32);
    let run = word.leading_zeros();
    if run + 1 + k <= 32 {
        let low = if k == 0 {
            0
        } else {
            (word << (run + 1)) >> (32 - k)
        };
        r.skip((run + 1 + k) as usize)?;
        return Ok((u64::from(run) << k) | u64::from(low));
    }
    let mut zeros: u64 = 0;
    loop {
        let run = r.peek(32).leading_zeros();
        if run < 32 {
            r.skip(run as usize + 1)?;
            zeros += u64::from(run);
            break;
        }
        r.skip(32)?;
        zeros += 32;
    }
    if zeros >= 1 << 32 {
        return Err(r.invalid("a DTS-HD lossless Rice code too long"));
    }
    Ok((zeros << k) | u64::from(r.read(k)?))
}

/// Reads the coding parameters at the start of a segment's MSB part (8.5.2.2).
fn parameters(
    r: &mut Bits<'_>,
    set: &ChannelSet,
    segment: usize,
    state: &mut State,
) -> Result<(), Error> {
    if segment != 0 && r.flag()? {
        return Ok(());
    }
    state.part1 = segment == 0;
    state.common = r.flag()?;
    let sets = if state.common { 1 } else { set.channels };
    let common = state.common;
    for p in state.sets.iter_mut().take(sets) {
        p.rice = r.flag()?;
        p.aux = 0;
        if !common && p.rice && r.flag()? {
            p.aux = r.read(set.abit_bits)? + 1;
        }
    }
    let part1 = state.part1;
    for p in state.sets.iter_mut().take(sets) {
        let linear = !p.rice;
        // A binary code's parameter counts its sign bit too.
        let adjust = |a: u32| if linear && a > 0 { a + 1 } else { a };
        if part1 {
            p.abit0 = adjust(r.read(set.abit_bits)?);
        }
        p.abit = adjust(r.read(set.abit_bits)?);
    }
    Ok(())
}

/// Reads one channel's entropy codes into `out`: `part1` codes with parameter `abit0` (part 1
/// of segment 0), then the rest with `abit`, hybrid Rice's isolated samples with `aux` bits.
fn channel(
    r: &mut Bits<'_>,
    out: &mut [i32],
    part1: usize,
    (rice_codes, abit0, abit, aux): (bool, u32, u32, u32),
    loci_bits: u32,
) -> Result<(), Error> {
    let (first, rest) = out.split_at_mut(part1.min(out.len()));
    if !rice_codes {
        for (bits, samples) in [(abit0, first), (abit, rest)] {
            for x in samples.iter_mut() {
                *x = if bits == 0 {
                    0
                } else {
                    unfold(u64::from(r.read(bits)?))?
                };
            }
        }
        return Ok(());
    }
    for x in first.iter_mut() {
        *x = unfold(rice(r, abit0)?)?;
    }
    // Hybrid Rice: which samples are coded in binary, flagged as 1 before decoding.
    rest.fill(0);
    if aux > 0 {
        for _ in 0..r.read(loci_bits)? {
            let at = r.read(loci_bits)? as usize;
            *rest
                .get_mut(at)
                .ok_or(r.invalid("a DTS-HD lossless isolated sample past its segment"))? = 1;
        }
    }
    for x in rest.iter_mut() {
        let code = if *x == 0 {
            rice(r, abit)?
        } else {
            u64::from(r.read(aux)?)
        };
        *x = unfold(code)?;
    }
    Ok(())
}

/// Unpacks a channel set's data for one segment, `data`, into each channel's buffer in
/// `samples` (the MSB part) and `lsbs` (the LSB part, unsigned), at `place`.
pub(crate) fn segment(
    data: &[u8],
    common: &Common,
    set: &ChannelSet,
    state: &mut State,
    place: Place,
    samples: &mut [Vec<i32>],
    lsbs: &mut [Vec<i32>],
) -> Result<(), Error> {
    let mut r = Bits::new(data);
    parameters(&mut r, set, place.segment, state)?;
    let highest = set.band.adaptive.iter().copied().max().unwrap_or(0);
    let loci_bits = place.len.trailing_zeros();
    for (ch, buffer) in samples.iter_mut().enumerate().take(set.channels) {
        let p = if state.common { 0 } else { ch % SET_CHANNELS };
        let part1 = match (state.part1, state.common) {
            (true, true) => usize::from(highest),
            (true, false) => usize::from(set.band.adaptive.get(ch).copied().unwrap_or(0)),
            (false, _) => 0,
        };
        let out = buffer
            .get_mut(place.at..place.at + place.len)
            .ok_or(r.invalid("a DTS-HD lossless segment past its frame"))?;
        let q = state.sets.get(p).copied().unwrap_or_default();
        let codes = (q.rice, q.abit0, q.abit, q.aux);
        channel(&mut r, out, part1, codes, loci_bits)?;
    }
    // Band 0's CRC words (table 8-2): one ending the MSB part, and with `nBandDataCRCEn` 2 or
    // more one ending the LSB part, each over its part.
    let lsb_crc = if common.band_crcs >= 2 && set.band.lsb_size > 0 {
        2
    } else {
        0
    };
    let msb_crc = if common.band_crcs >= 1 { 2 } else { 0 };
    let msb_end = data
        .len()
        .checked_sub(set.band.lsb_size + lsb_crc)
        .ok_or(r.invalid("a DTS-HD lossless LSB part larger than its segment"))?;
    // The MSB part ends, byte-aligned, exactly where its size says (8.5.2.2).
    if r.position().div_ceil(8) + msb_crc != msb_end {
        return Err(r.invalid("a DTS-HD lossless segment whose size doesn't match its data"));
    }
    let msb = data.get(..msb_end).unwrap_or_default();
    let lsb = data.get(msb_end..).unwrap_or_default();
    if (msb_crc > 0 && crc16(msb) != 0) || (lsb_crc > 0 && crc16(lsb) != 0) {
        return Err(r.invalid("a DTS-HD lossless segment whose CRC doesn't match"));
    }
    if set.band.lsb_size > 0 {
        lsb_part(lsb, set, place, lsbs)?;
    }
    Ok(())
}

/// Reads the LSB part of a channel set's segment, `data`: each channel's samples in turn, as
/// unsigned binary codes of its LSB width (8.5.2.5).
fn lsb_part(
    data: &[u8],
    set: &ChannelSet,
    place: Place,
    lsbs: &mut [Vec<i32>],
) -> Result<(), Error> {
    let mut r = Bits::new(data);
    for (ch, buffer) in lsbs.iter_mut().enumerate().take(set.channels) {
        let width = u32::from(set.band.lsb_widths.get(ch).copied().unwrap_or(0));
        let out = buffer
            .get_mut(place.at..place.at + place.len)
            .ok_or(r.invalid("a DTS-HD lossless segment past its frame"))?;
        for x in out.iter_mut() {
            *x = if width == 0 { 0 } else { r.read(width)? as i32 };
        }
    }
    Ok(())
}
