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
/// Taken eight samples a step in eight lanes, lane `j` gathering every eighth sample from the
/// `j`th as `3^8·lane + sample` and the last lane starting from all ones: summed as
/// `3^7·lane0 + 3^6·lane1 + … + lane7`, that is the same sum wrapped to 32 bits, and the lanes'
/// chains are independent, one multiply and add per eight samples each.
fn checksum(samples: &[i32]) -> u32 {
    const STEP: u32 = 3u32.pow(8);
    let (eights, rest) = samples.as_chunks::<8>();
    let mut lanes = [0u32, 0, 0, 0, 0, 0, 0, u32::MAX];
    for eight in eights {
        for (lane, &s) in lanes.iter_mut().zip(eight) {
            *lane = lane.wrapping_mul(STEP).wrapping_add(s as u32);
        }
    }
    let crc = lanes
        .iter()
        .fold(0u32, |crc, &lane| crc.wrapping_mul(3).wrapping_add(lane));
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
        let shift = Shift::new(zeros, ones, dups)?;
        let sent = u32::from(sent).min(32);
        if sent == 0 {
            for s in out.iter_mut() {
                *s = shift.apply(*s);
            }
        } else {
            let Some((expected, mut bits)) = sent_bits(setup.extra, setup.windowed)? else {
                return Err(invalid("WavPack bits sent apart without their bitstream"));
            };
            // The extra bitstream's checksum is of the samples with their bits shifted in too
            // (`docs/observations/wavpack-int32.md`). One loop for each kind of stream and
            // shift, so that neither is a branch in it; the commonest, 0xC without a shift, as
            // plain as before (closures there cost 2 % on one thread).
            let crc = match (bits.window, shift.is_none()) {
                (0, true) => add_plain(out, sent, &mut bits.bits),
                (0, false) => add_sent(out, sent, |_| bits.bits.read(sent), |s| shift.apply(s)),
                (_, true) => add_sent(out, sent, |s| bits.read(s, sent), |s| s),
                (_, false) => add_sent(out, sent, |s| bits.read(s, sent), |s| shift.apply(s)),
            };
            if crc != expected {
                return Err(invalid(
                    "a WavPack extra bitstream whose checksum doesn't match",
                ));
            }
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

/// One sample's step of the extra bitstream's checksum of 32-bit integers: from all ones, nine
/// times itself plus three times each sample's low 16 bits plus its high 16 bits.
#[inline(always)]
fn int32_checksum_step(crc: u32, sample: i32) -> u32 {
    let v = sample as u32;
    crc.wrapping_mul(9)
        .wrapping_add((v & 0xFFFF).wrapping_mul(3))
        .wrapping_add(v >> 16)
}

/// Adds `sent` bits from `bits` below each sample and gives the extra bitstream's checksum.
fn add_plain(out: &mut [i32], sent: u32, bits: &mut Bits<'_>) -> u32 {
    let mut crc = u32::MAX;
    for s in out.iter_mut() {
        *s = s.wrapping_shl(sent) | bits.read(sent) as i32;
        crc = int32_checksum_step(crc, *s);
    }
    crc
}

/// Adds `sent` bits below each sample, `read` giving them from the sample before, shifts the
/// result as `shift` says, and gives the extra bitstream's checksum of the samples.
#[inline(always)]
fn add_sent(
    out: &mut [i32],
    sent: u32,
    mut read: impl FnMut(i32) -> u32,
    shift: impl Fn(i32) -> i32,
) -> u32 {
    let mut crc = u32::MAX;
    for s in out.iter_mut() {
        let low = read(*s);
        *s = shift(s.wrapping_shl(sent) | low as i32);
        crc = int32_checksum_step(crc, *s);
    }
    crc
}

/// Where a block's bits sent apart come from: the extra bitstream of sub-block 0xC, all of
/// them; or that of sub-block 0x2C, only those within a window of significant bits below each
/// sample's top bit (`docs/observations/wavpack-int32.md`).
#[derive(Debug, Clone)]
pub(crate) struct SentBits<'a> {
    bits: Bits<'a>,
    /// 0x2C's count of significant bits, 0 for all of them; 0 for 0xC.
    window: u32,
}

impl SentBits<'_> {
    /// The `sent` bits to add below `value`, the sample before them.
    #[inline(always)]
    pub(crate) fn read(&mut self, value: i32, sent: u32) -> u32 {
        if self.window == 0 {
            return self.bits.read(sent);
        }
        // The sample's length: its magnitude's, for a negative one that of its complement.
        let length = 32 - (value ^ (value >> 31)).leading_zeros() + sent;
        let zeros = length.saturating_sub(self.window).min(sent);
        self.bits.read(sent - zeros).checked_shl(zeros).unwrap_or(0)
    }
}

/// The checksum and the bits sent apart of a block whose extra bitstream is `extra` (0xC) or
/// `windowed` (0x2C, taken first), where it has one: 0x2C starts its bits with the 5-bit
/// window, and wvunpack refuses one of odd length, which the encoder pads to whole words.
pub(crate) fn sent_bits<'a>(
    extra: Option<&'a [u8]>,
    windowed: Option<&'a [u8]>,
) -> Result<Option<(u32, SentBits<'a>)>, Error> {
    if let Some(data) = windowed {
        if data.len() % 2 == 1 {
            return Err(invalid("a WavPack sub-block 0x2C of odd length"));
        }
        let (crc, mut bits) = split_extra(data)?;
        let window = bits.read(5);
        return Ok(Some((crc, SentBits { bits, window })));
    }
    extra
        .map(|data| split_extra(data).map(|(crc, bits)| (crc, SentBits { bits, window: 0 })))
        .transpose()
}

/// Zeros, ones or duplicates of the lowest bit shifted in below each sample; ffmpeg's decoder
/// reads two of them together in an order of its own, so those are refused.
#[derive(Debug, Clone, Copy)]
struct Shift {
    zeros: u32,
    ones: u32,
    dups: u32,
}

impl Shift {
    fn new(zeros: u8, ones: u8, dups: u8) -> Result<Self, Error> {
        if [zeros, ones, dups].iter().filter(|&&n| n > 0).count() > 1 {
            return Err(invalid(
                "WavPack integers with two kinds of bits shifted in",
            ));
        }
        Ok(Self {
            zeros: u32::from(zeros),
            ones: u32::from(ones),
            dups: u32::from(dups),
        })
    }

    /// Whether nothing is shifted in.
    fn is_none(self) -> bool {
        self.zeros == 0 && self.ones == 0 && self.dups == 0
    }

    #[inline(always)]
    fn apply(self, s: i32) -> i32 {
        if self.zeros > 0 {
            s.wrapping_shl(self.zeros)
        } else if self.ones > 0 {
            s.wrapping_add(1).wrapping_shl(self.ones).wrapping_sub(1)
        } else if self.dups > 0 {
            let low = s & 1;
            s.wrapping_add(low)
                .wrapping_shl(self.dups)
                .wrapping_sub(low)
        } else {
            s
        }
    }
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
