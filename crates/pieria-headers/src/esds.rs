//! MP4's `esds` box, which wraps the setup data of AAC, MP3 and DTS in `mp4a` sample entries. Its
//! layout was learned by observation, not from the paid standard that defines it:
//! `docs/observations/aac-setup-data.md` says what was observed and how each field read here was
//! confirmed.

use pieria_core::Error;

use crate::invalid;

/// What an `esds` box says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EsDescriptor {
    /// The stream's ID, as written: 1 in ffmpeg's files, 0 in Apple's.
    pub es_id: u16,
    /// What the stream holds: 0x40 AAC, 0x6B MP3 and 0xA9 DTS in the files observed.
    pub object_type: u8,
    /// The stream type, 5 for audio in every file observed.
    pub stream_type: u8,
    /// The decoder's buffer size in bytes, as written.
    pub buffer_size: u32,
    /// The peak bit rate as written, which may be 0.
    pub max_bit_rate: u32,
    /// The average bit rate as written: ffmpeg's equals the samples' own, Apple's is its
    /// encoder's target.
    pub avg_bit_rate: u32,
    /// The codec's setup data, AAC's AudioSpecificConfig, if the box carries any.
    pub decoder_specific_info: Option<Vec<u8>>,
}

/// The tags of the descriptors observed.
const ES: u8 = 0x03;
const DECODER_CONFIG: u8 = 0x04;
const DECODER_SPECIFIC: u8 = 0x05;

/// Reads an `esds` box's body.
pub fn parse_esds(data: &[u8]) -> Result<EsDescriptor, Error> {
    let (head, rest) = data.split_first_chunk::<4>().ok_or(short(data))?;
    if *head != [0; 4] {
        return Err(Error::Unsupported {
            at: 0,
            what: "an esds box version or flags other than 0",
        });
    }
    let es = child(rest, ES)?.ok_or(invalid("an esds box without its ES descriptor"))?;
    let (id_and_flags, children) = es.split_first_chunk::<3>().ok_or(short(es))?;
    let [i0, i1, flags] = *id_and_flags;
    if flags != 0 {
        return Err(Error::Unsupported {
            at: 0,
            what: "ES descriptor flags not observed",
        });
    }
    let config = child(children, DECODER_CONFIG)?.ok_or(invalid(
        "an ES descriptor without its decoder configuration",
    ))?;
    let (fields, children) = config.split_first_chunk::<13>().ok_or(short(config))?;
    let be32 = |i: usize| {
        fields
            .get(i..i + 4)
            .and_then(|b| b.first_chunk::<4>())
            .copied()
    };
    let word = |i: usize| be32(i).map_or(0, u32::from_be_bytes);
    Ok(EsDescriptor {
        es_id: u16::from_be_bytes([i0, i1]),
        object_type: fields[0],
        stream_type: fields[1] >> 2,
        buffer_size: word(1) & 0x00FF_FFFF,
        max_bit_rate: word(5),
        avg_bit_rate: word(9),
        decoder_specific_info: child(children, DECODER_SPECIFIC)?.map(<[u8]>::to_vec),
    })
}

/// The contents of the first descriptor tagged `tag` among those filling `data`. Each is a tag,
/// a size in 7-bit groups whose top bit says another follows, and that many bytes.
fn child(mut data: &[u8], tag: u8) -> Result<Option<&[u8]>, Error> {
    while let Some((&t, rest)) = data.split_first() {
        let (size, rest) = size(rest)?;
        let (contents, after) = rest.split_at_checked(size).ok_or(short(rest))?;
        if t == tag {
            return Ok(Some(contents));
        }
        data = after;
    }
    Ok(None)
}

/// A descriptor's size: up to four 7-bit groups, most significant first.
fn size(data: &[u8]) -> Result<(usize, &[u8]), Error> {
    let mut value = 0usize;
    for (i, &b) in data.iter().take(4).enumerate() {
        value = (value << 7) | usize::from(b & 0x7F);
        if b & 0x80 == 0 {
            return Ok((value, data.get(i + 1..).unwrap_or_default()));
        }
    }
    Err(invalid(
        "a descriptor size longer than four bytes, or cut short",
    ))
}

fn short(data: &[u8]) -> Error {
    Error::Truncated {
        at: u64::try_from(data.len()).unwrap_or(u64::MAX),
    }
}

#[cfg(test)]
mod tests;
