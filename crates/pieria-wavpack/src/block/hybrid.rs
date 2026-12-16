//! Decoding a hybrid block (`docs/observations/wavpack-hybrid.md`): its residuals to within
//! their error limits, and with a correction block the rest of each, which goes onto the
//! passes' output before mid/side; then the noise shaping undone, and integers that stop at the
//! ends of their bytes per sample instead of wrapping.

use pieria_core::Error;

use super::{Decoded, SentBits, check_extra, checksum, invalid, sent_bits, split_extra};
use crate::bits::Bits;
use crate::correction::{Correction, Shaping};
use crate::decorr::{run, run_corrected};
use crate::float::{FloatInfo, rebuild};
use crate::header::{Header, flag};
use crate::hybrid::Hybrid;
use crate::setup::Setup;
use crate::words::Words;

/// [`super::decode`] for a block with the hybrid flag.
#[inline(never)]
pub(super) fn decode(
    header: &Header,
    body: &[u8],
    correction: Option<&Correction<'_>>,
    out: &mut Vec<i32>,
    spare: &mut Vec<i32>,
) -> Result<Decoded, Error> {
    if header.flags & flag::DSD != 0 {
        return Err(Error::Unsupported {
            at: 0,
            what: "WavPack's DSD audio",
        });
    }
    let stereo = !header.mono_data();
    let setup = Setup::read(body, stereo)?;
    // wvunpack decodes such a block as if it were lossless; no encoder writes one.
    let Some(profile) = setup.hybrid else {
        return Err(Error::Unsupported {
            at: 0,
            what: "a WavPack hybrid block without its hybrid profile",
        });
    };
    let n = header.samples as usize;
    let width = if stereo { 2 } else { 1 };
    out.clear();
    out.resize(n * width, 0);
    spare.clear();
    spare.resize(if correction.is_some() { n * width } else { 0 }, 0);
    let mut bits = Bits::new(setup.bitstream);
    let mut rests = correction.map(|c| Bits::new(c.bitstream));
    let mut limits = Hybrid::new(profile, header.flags, stereo);
    let rest = rests.as_mut().map(|b| (b, spare.as_mut_slice()));
    Words::new(setup.medians).decode_hybrid(&mut bits, out, stereo, &mut limits, rest)?;
    if bits.overran() || rests.as_ref().is_some_and(Bits::overran) {
        return Err(Error::Truncated {
            at: body.len() as u64,
        });
    }
    if setup.passes.is_empty() && out.iter().any(|&s| s != 0) {
        return Err(invalid("a WavPack block without passes that isn't silent"));
    }
    if correction.is_some() {
        run_corrected(out, spare, &setup.passes, stereo);
    } else {
        run(out, &setup.passes, stereo);
    }
    let joint = stereo && header.flags & flag::JOINT != 0;
    if correction.is_some() {
        for (r, &y) in spare.iter_mut().zip(out.iter()) {
            *r = r.wrapping_add(y);
        }
        if joint {
            mid_side(spare);
        }
    }
    if joint {
        mid_side(out);
    }
    if checksum(out) != header.crc {
        return Err(invalid("a WavPack block whose checksum doesn't match"));
    }
    let (extra, windowed) = match correction {
        Some(c) => {
            if let Some(state) = c.shaping {
                Shaping::new(state, header.flags, stereo).apply(spare, out, width);
            }
            if checksum(spare) != c.crc {
                return Err(invalid(
                    "a WavPack correction block whose checksum doesn't match",
                ));
            }
            std::mem::swap(out, spare);
            (c.extra, c.windowed)
        }
        None => (setup.extra, setup.windowed),
    };
    finish(header, &setup, (extra, windowed), correction.is_some(), out)?;
    let mut channels = if stereo { 2 } else { 1 };
    if header.flags & flag::FALSE_STEREO != 0 && header.flags & flag::MONO == 0 {
        let mono = std::mem::take(out);
        out.extend(mono.iter().flat_map(|&s| [s, s]));
        channels = 2;
    }
    Ok(Decoded {
        channels,
        channel_info: setup.channels,
        sample_rate: setup.sample_rate,
    })
}

/// Mid/side stereo, as [`super::decode`] undoes it.
fn mid_side(out: &mut [i32]) {
    let (pairs, _) = out.as_chunks_mut::<2>();
    for [a, b] in pairs.iter_mut() {
        *b = b.wrapping_sub(*a >> 1);
        *a = a.wrapping_add(*b);
    }
}

/// The steps after the checksum, as [`super::finish`] takes them but for integers the header's
/// shift last, the sent bits and the floats' read from the extra bitstream, sub-block 0xC or,
/// for integers, 0x2C, `extras`, which a block decoded without its correction lacks: its bits
/// are zeros. `corrected` says whether a correction block was applied.
fn finish(
    header: &Header,
    setup: &Setup<'_>,
    (extra, windowed): (Option<&[u8]>, Option<&[u8]>),
    corrected: bool,
    out: &mut [i32],
) -> Result<(), Error> {
    if setup.float.is_some() != header.float() {
        return Err(invalid(
            "a WavPack block whose float flag and float details disagree",
        ));
    }
    if setup.float.is_none() {
        let sent = sent_bits(extra, windowed)?;
        return finish_ints(header, setup.int32, sent, corrected, out);
    }
    let mut extra = extra.map(split_extra).transpose()?;
    if let Some(info) = setup.float {
        let shift = header.shift();
        if shift > 0 {
            for s in out.iter_mut() {
                *s = s.wrapping_shl(shift);
            }
        }
        let info = FloatInfo::from(info);
        let crc = rebuild(out, &info, extra.as_mut().map(|(_, bits)| bits));
        return check_extra(extra.as_ref(), crc);
    }
    Ok(())
}

/// Integers in hybrid mode: they stop at the ends of the block's bytes per sample instead of
/// wrapping, 32-bit ones decoded without their correction at 0x7FFFFF00 above. Where the sent
/// bits are missing they are zeros, the rest stopping at its own ends first, and a 32-bit
/// sample gets zeros for its ones or duplicates too; without sent bits a 32-bit sample gets
/// them, but zeros in its low 8 bits. Bits shifted in after sent bits read from an extra
/// bitstream wrap to 32 bits; otherwise they are shifted in whole before the sample stops at
/// its ends. Either way a count of 32 or more shifts by its low five bits, 32 not at all. The
/// header's shift comes after all of that, the sample stopping first at its ends shifted down
/// by it; in a 32-bit sample it counts among the low 8 bits kept clear. A shift as large as the
/// sample's bits or larger gives 0 (observed from wvunpack's output).
fn finish_ints(
    header: &Header,
    int32: Option<[u8; 4]>,
    mut extra: Option<(u32, SentBits<'_>)>,
    corrected: bool,
    out: &mut [i32],
) -> Result<(), Error> {
    let [sent, zeros, ones, dups] = int32.unwrap_or_default();
    if [zeros, ones, dups].iter().filter(|&&n| n > 0).count() > 1 {
        return Err(invalid(
            "WavPack integers with two kinds of bits shifted in",
        ));
    }
    let sent = u32::from(sent).min(31);
    // With its correction a block's sent bits are never left out unchecked.
    if sent > 0 && corrected && extra.is_none() {
        return Err(invalid("WavPack bits sent apart without their bitstream"));
    }
    if sent > 0 {
        let top = i32::MAX >> sent;
        for s in out.iter_mut() {
            let value = (*s).clamp(!top, top);
            let low = extra
                .as_mut()
                .map_or(0, |(_, bits)| bits.read(value, sent) as i32);
            *s = (value << sent) | low;
        }
    }
    let bits = 8 * u32::from(header.bytes_per_sample());
    let (bottom, top) = match bits {
        32 if !corrected => (i64::from(i32::MIN), 0x7FFF_FF00),
        32 => (i64::from(i32::MIN), i64::from(i32::MAX)),
        _ => (-(1i64 << (bits - 1)), (1i64 << (bits - 1)) - 1),
    };
    // The header's shift comes last, the sample stopping at the ends it leaves room for.
    let shift = header.shift();
    let (bottom, top) = (bottom >> shift, top >> shift);
    if int32.is_none() && shift == 0 {
        // The common case, 8 to 24-bit samples with nothing shifted in, as a plain loop.
        for s in out.iter_mut() {
            *s = i64::from(*s).clamp(bottom, top) as i32;
        }
        return Ok(());
    }
    let (mut z, mut o, mut d) = (u32::from(zeros), u32::from(ones), u32::from(dups));
    let wrap = sent > 0 && extra.is_some();
    // The low bits a 32-bit sample decoded without its correction and the extra bitstream
    // keeps clear.
    let mut clear = 0;
    if bits == 32 && !corrected && extra.is_none() {
        let count = z.max(o).max(d);
        if sent > 0 {
            // Zeros where its ones or duplicates would go.
            (z, o, d) = (count, 0, 0);
        } else {
            // Ones or duplicates, as lossless, but none of them in the low 8 bits, the
            // header's shift counting among those.
            clear = (1i64 << (count & 31).min(8u32.saturating_sub(shift))) - 1;
        }
    }
    for s in out.iter_mut() {
        let shifted = if wrap {
            i64::from(shift_wrapping(*s, z, o, d))
        } else {
            let v = i64::from(*s);
            let low = v & 1;
            if z > 0 {
                v << (z & 31)
            } else if o > 0 {
                ((v + 1) << (o & 31)) - 1
            } else if d > 0 {
                ((v + low) << (d & 31)) - low
            } else {
                v
            }
        };
        *s = (shifted & !clear).clamp(bottom, top) as i32;
    }
    if sent > 0 && extra.is_some_and(|(expected, _)| expected != int32_checksum(out)) {
        return Err(invalid(
            "a WavPack extra bitstream whose checksum doesn't match",
        ));
    }
    if shift >= bits {
        // A shift that leaves no room for the sample gives 0, as in wvunpack.
        out.fill(0);
    } else if shift > 0 {
        for s in out.iter_mut() {
            *s = s.wrapping_shl(shift);
        }
    }
    Ok(())
}

/// Zeros, ones or duplicates of the lowest bit shifted in below `s`, wrapping to 32 bits, as
/// lossless blocks shift them in.
fn shift_wrapping(s: i32, zeros: u32, ones: u32, dups: u32) -> i32 {
    if zeros > 0 {
        s.wrapping_shl(zeros)
    } else if ones > 0 {
        s.wrapping_add(1).wrapping_shl(ones).wrapping_sub(1)
    } else if dups > 0 {
        let low = s & 1;
        s.wrapping_add(low).wrapping_shl(dups).wrapping_sub(low)
    } else {
        s
    }
}

/// The extra bitstream's checksum of 32-bit integers, finished, the bits shifted in included
/// (observed: with bits both sent and shifted in, only this matches): from all ones, nine times
/// itself plus three times each sample's low 16 bits plus its high 16 bits.
fn int32_checksum(out: &[i32]) -> u32 {
    out.iter().fold(u32::MAX, |crc, &s| {
        let v = s as u32;
        crc.wrapping_mul(9)
            .wrapping_add((v & 0xFFFF).wrapping_mul(3))
            .wrapping_add(v >> 16)
    })
}

#[cfg(test)]
mod tests;
