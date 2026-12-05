//! Vorbis's identification header, the first of its three header packets, as Ogg's first packet
//! of a Vorbis stream and the first of Matroska's laced codec private data carry it (Xiph's
//! Vorbis I specification, 4.2.1 and 4.2.2).

use pieria_core::Error;

use crate::invalid;

/// The bytes every Vorbis header packet starts with after its type: `vorbis`.
pub const SIGNATURE: [u8; 6] = *b"vorbis";

/// What a Vorbis identification header says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Identification {
    /// Channels, 1 to 255.
    pub channels: u8,
    /// Samples per second.
    pub sample_rate: u32,
    /// The bit rate hints, in bits per second, where they're above 0: the most, the nominal and
    /// the least.
    pub bitrate_maximum: Option<u32>,
    /// The nominal bit rate hint.
    pub bitrate_nominal: Option<u32>,
    /// The least bit rate hint.
    pub bitrate_minimum: Option<u32>,
    /// The short block size, a power of two from 64 to 8192.
    pub blocksize_0: u16,
    /// The long block size, a power of two from `blocksize_0` to 8192.
    pub blocksize_1: u16,
}

/// Reads an identification header packet: type 1, `vorbis`, then its fields, little-endian.
pub fn parse_identification(packet: &[u8]) -> Result<Identification, Error> {
    let rest = packet
        .strip_prefix(&[1])
        .and_then(|rest| rest.strip_prefix(&SIGNATURE))
        .ok_or(invalid(
            "a Vorbis identification header without its signature",
        ))?;
    let fields = rest.first_chunk::<23>().ok_or(Error::Truncated {
        at: packet.len() as u64,
    })?;
    let word = |at: usize| {
        let mut b = [0; 4];
        b.copy_from_slice(fields.get(at..at + 4).unwrap_or(&[0; 4]));
        u32::from_le_bytes(b)
    };
    if word(0) != 0 {
        return Err(Error::Unsupported {
            at: 7,
            what: "a Vorbis version other than 0",
        });
    }
    let [.., channels, _, _, _, _] = *fields.first_chunk::<9>().unwrap_or(&[0; 9]);
    let sample_rate = word(5);
    let sizes = fields.get(21).copied().unwrap_or(0);
    let framing = fields.get(22).copied().unwrap_or(0);
    let (exp0, exp1) = (sizes & 0x0F, sizes >> 4);
    if channels == 0 || sample_rate == 0 {
        return Err(invalid("a Vorbis stream without channels or a sample rate"));
    }
    if !(6..=13).contains(&exp0) || !(exp0..=13).contains(&exp1) {
        return Err(invalid(
            "Vorbis block sizes the specification doesn't allow",
        ));
    }
    if framing & 1 == 0 {
        return Err(invalid(
            "a Vorbis identification header without its framing bit",
        ));
    }
    let hint = |at: usize| Some(word(at)).filter(|&b| b > 0 && b <= i32::MAX as u32);
    Ok(Identification {
        channels,
        sample_rate,
        bitrate_maximum: hint(9),
        bitrate_nominal: hint(13),
        bitrate_minimum: hint(17),
        blocksize_0: 1 << exp0,
        blocksize_1: 1 << exp1,
    })
}

#[cfg(test)]
mod tests;
