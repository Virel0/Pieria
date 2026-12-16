//! Decoding one block: its residuals, the decorrelation passes, mid/side stereo, the checksum,
//! then the shift, the bits of 32-bit integers sent apart and the floating-point rebuild
//! (`docs/observations/wavpack-*.md`). Hybrid blocks take a path of their own (`hybrid`), so
//! that lossless decoding stays as it was.

use pieria_core::Error;

use crate::bits::Bits;
use crate::correction::Correction;
use crate::decorr::run;
use crate::float::{FloatInfo, rebuild};
use crate::header::{Header, flag};
use crate::setup::Setup;
use crate::words::Words;

/// What a block decoded to: its samples, interleaved where stereo, as integers or as the bits
/// of 32-bit floats; and the frame details its sub-blocks gave.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Decoded {
    /// 1 or 2.
    pub(crate) channels: u8,
    pub(crate) channel_info: Option<(u8, u32)>,
    pub(crate) sample_rate: Option<u32>,
}

/// Decodes the block `header` and `body` describe into `out`, `header.samples` interleaved
/// samples of each of its channels (false stereo's one channel given twice); a hybrid block
/// with its `correction` block's sub-blocks, where given, to the lossless samples, `spare`
/// holding the rest of each residual meanwhile.
pub(crate) fn decode(
    header: &Header,
    body: &[u8],
    correction: Option<&Correction<'_>>,
    out: &mut Vec<i32>,
    spare: &mut Vec<i32>,
) -> Result<Decoded, Error> {
    if header.flags & flag::HYBRID != 0 {
        return hybrid::decode(header, body, correction, out, spare);
    }
    if header.flags & flag::DSD != 0 {
        return Err(Error::Unsupported {
            at: 0,
            what: "WavPack's DSD audio",
        });
    }
    let stereo = !header.mono_data();
    let setup = Setup::read(body, stereo)?;
    let n = header.samples as usize;
    let width = if stereo { 2 } else { 1 };
    out.clear();
    out.resize(n * width, 0);
    let mut bits = Bits::new(setup.bitstream);
    Words::new(setup.medians).decode(&mut bits, out, stereo)?;
    if bits.overran() {
        return Err(Error::Truncated {
            at: body.len() as u64,
        });
    }
    // ffmpeg's encoder writes silent blocks without passes; ffmpeg's decoder gives any block
    // without passes as silence, so one whose residuals aren't silent is refused.
    if setup.passes.is_empty() && out.iter().any(|&s| s != 0) {
        return Err(invalid("a WavPack block without passes that isn't silent"));
    }
    run(out, &setup.passes, stereo);
    if stereo && header.flags & flag::JOINT != 0 {
        let (pairs, _) = out.as_chunks_mut::<2>();
        for [a, b] in pairs.iter_mut() {
            *b = b.wrapping_sub(*a >> 1);
            *a = a.wrapping_add(*b);
        }
    }
    if checksum(out) != header.crc {
        return Err(invalid("a WavPack block whose checksum doesn't match"));
    }
    finish(header, &setup, out)?;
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

/// The checksum of decoded samples: from all ones, three times itself plus each sample.
/// Taken four samples a step, as `3^4·crc + 3^3·a + 3^2·b + 3·c + d`, the same sum wrapped to
/// 32 bits: the step's chain is one multiply and add instead of four.
fn checksum(samples: &[i32]) -> u32 {
    let (quads, rest) = samples.as_chunks::<4>();
    let crc = quads.iter().fold(u32::MAX, |crc, &[a, b, c, d]| {
        crc.wrapping_mul(81).wrapping_add(
            (a as u32)
                .wrapping_mul(27)
                .wrapping_add((b as u32).wrapping_mul(9))
                .wrapping_add((c as u32).wrapping_mul(3))
                .wrapping_add(d as u32),
        )
    });
    rest.iter()
        .fold(crc, |crc, &s| crc.wrapping_mul(3).wrapping_add(s as u32))
}

/// The steps after the checksum: the header's shift, then 32-bit integers' sent bits and
/// shifted-in zeros, ones or duplicates, or the floating-point rebuild; integers wrap to the
/// block's bytes per sample.
fn finish(header: &Header, setup: &Setup<'_>, out: &mut [i32]) -> Result<(), Error> {
    let shift = header.shift();
    if shift > 0 {
        for s in out.iter_mut() {
            *s = s.wrapping_shl(shift);
        }
    }
    // A block's samples are floats only if its header says so and it carries their details;
    // with one and not the other, floats would land in an integer frame or the reverse.
    if setup.float.is_some() != header.float() {
        return Err(invalid(
            "a WavPack block whose float flag and float details disagree",
        ));
    }
    let mut extra = setup.extra.map(split_extra).transpose()?;
    if let Some(info) = setup.float {
        let info = FloatInfo::from(info);
        let crc = rebuild(out, &info, extra.as_mut().map(|(_, bits)| bits));
        return check_extra(extra.as_ref(), crc);
    }
    if let Some([sent, zeros, ones, dups]) = setup.int32 {
        let sent = u32::from(sent).min(32);
        if sent > 0 {
            if let Some(data) = setup.windowed {
                // wvunpack refuses one of odd length; the encoder pads it to whole words.
                if data.len() % 2 == 1 {
                    return Err(invalid("a WavPack sub-block 0x2C of odd length"));
                }
                let mut windowed = split_extra(data)?;
                add_windowed(out, sent, &mut windowed.1);
                extra = Some(windowed);
            } else {
                let Some((_, bits)) = extra.as_mut() else {
                    return Err(invalid("WavPack bits sent apart without their bitstream"));
                };
                for s in out.iter_mut() {
                    *s = s.wrapping_shl(sent) | bits.read(sent) as i32;
                }
            }
        }
        shift_in(out, zeros, ones, dups)?;
        // The extra bitstream's checksum is of the samples with their bits shifted in too
        // (`docs/observations/wavpack-int32.md`).
        if sent > 0 {
            check_extra(extra.as_ref(), int32_checksum(out))?;
        }
    }
    let bits = 8 * u32::from(header.bytes_per_sample());
    if bits < 32 && !header.float() {
        let unused = 32 - bits;
        for s in out.iter_mut() {
            *s = s.wrapping_shl(unused) >> unused;
        }
    }
    Ok(())
}

/// The extra bitstream's checksum of 32-bit integers: from all ones, nine times itself plus
/// three times each sample's low 16 bits plus its high 16 bits.
fn int32_checksum(out: &[i32]) -> u32 {
    out.iter().fold(u32::MAX, |crc, &s| {
        let v = s as u32;
        crc.wrapping_mul(9)
            .wrapping_add((v & 0xFFFF).wrapping_mul(3))
            .wrapping_add(v >> 16)
    })
}

/// Adds `sent` bits below each sample from the extra bitstream of sub-block 0x2C: after a
/// 5-bit count of significant bits (0 for all of them), only the sent bits within that count
/// of the sample's top bit come from the stream, the rest being zeros
/// (`docs/observations/wavpack-int32.md`).
fn add_windowed(out: &mut [i32], sent: u32, bits: &mut Bits<'_>) {
    let window = bits.read(5);
    for s in out.iter_mut() {
        // The sample's length: its magnitude's, for a negative one that of its complement.
        let length = 32 - (*s ^ (*s >> 31)).leading_zeros() + sent;
        let zeros = if window == 0 {
            0
        } else {
            length.saturating_sub(window).min(sent)
        };
        let low = bits.read(sent - zeros).checked_shl(zeros).unwrap_or(0);
        *s = s.wrapping_shl(sent) | low as i32;
    }
}

/// Zeros, ones or duplicates of the lowest bit shifted in below each sample; ffmpeg's decoder
/// reads two of them together in an order of its own, so those are refused.
fn shift_in(out: &mut [i32], zeros: u8, ones: u8, dups: u8) -> Result<(), Error> {
    let set = [zeros, ones, dups].iter().filter(|&&n| n > 0).count();
    if set > 1 {
        return Err(invalid(
            "WavPack integers with two kinds of bits shifted in",
        ));
    }
    let (z, o, d) = (u32::from(zeros), u32::from(ones), u32::from(dups));
    for s in out.iter_mut() {
        *s = if z > 0 {
            s.wrapping_shl(z)
        } else if o > 0 {
            s.wrapping_add(1).wrapping_shl(o).wrapping_sub(1)
        } else if d > 0 {
            let low = *s & 1;
            s.wrapping_add(low).wrapping_shl(d).wrapping_sub(low)
        } else {
            *s
        };
    }
    Ok(())
}

/// The extra bitstream's checksum, then its bits.
fn split_extra(data: &[u8]) -> Result<(u32, Bits<'_>), Error> {
    let Some((crc, rest)) = data.split_first_chunk::<4>() else {
        return Err(invalid("a cut WavPack extra bitstream"));
    };
    Ok((u32::from_le_bytes(*crc), Bits::new(rest)))
}

fn check_extra(extra: Option<&(u32, Bits<'_>)>, crc: u32) -> Result<(), Error> {
    match extra {
        Some((expected, _)) if *expected != crc => Err(invalid(
            "a WavPack extra bitstream whose checksum doesn't match",
        )),
        _ => Ok(()),
    }
}

fn invalid(what: &'static str) -> Error {
    Error::Invalid { at: 0, what }
}

mod hybrid;
#[cfg(test)]
mod tests;
