//! Program-specific information: the program association table (ITU-T H.222.0, table 2-30)
//! and program map tables (table 2-33), carried as sections across transport packets.

use pieria_core::Error;

use crate::Descriptor;

/// The descriptor tags this reader looks inside (table 2-45).
const REGISTRATION: u8 = 5;
const LANGUAGE: u8 = 10;

/// A section put back together from the packets of one stream.
#[derive(Default)]
pub(crate) struct Assembler {
    buf: Vec<u8>,
    started: bool,
}

/// A section's longest possible length: the 12-bit section length plus the three bytes before.
const MAX_SECTION: usize = 4096 + 3;

impl Assembler {
    /// Adds a packet's payload; gives back a whole section once one is complete.
    pub fn push(&mut self, payload: &[u8], unit_start: bool) -> Option<Vec<u8>> {
        if unit_start {
            // A pointer field says how many bytes finish the previous section first.
            let (&pointer, rest) = payload.split_first()?;
            self.buf = rest.get(usize::from(pointer)..)?.to_vec();
            self.started = true;
        } else if self.started && self.buf.len() < MAX_SECTION {
            self.buf.extend_from_slice(payload);
        }
        let [_, hi, lo] = *self.buf.first_chunk::<3>()?;
        let length = usize::from(u16::from_be_bytes([hi & 0x0F, lo])) + 3;
        if !self.started || self.buf.len() < length {
            return None;
        }
        self.started = false;
        Some(self.buf.drain(..).take(length).collect())
    }
}

/// A section's body after its common header, once its CRC checks out; `table` is the table ID
/// it must have.
fn body(section: &[u8], table: u8, at: u64) -> Result<&[u8], Error> {
    if pieria_bits::crc32_mpeg2(section) != 0 {
        return Err(Error::Invalid {
            at,
            what: "a program table whose CRC doesn't match",
        });
    }
    if section.first() != Some(&table) {
        return Err(Error::Invalid {
            at,
            what: "a program table with the wrong table ID",
        });
    }
    // Eight bytes of header before the entries, four of CRC after them.
    section
        .get(8..section.len().saturating_sub(4))
        .ok_or(Error::Invalid {
            at,
            what: "a program table too short for its header",
        })
}

/// The program association table: each program's number and the stream carrying its map.
/// Program 0 names the network information stream, which isn't a program.
pub(crate) fn programs(section: &[u8], at: u64) -> Result<Vec<(u16, u16)>, Error> {
    Ok(body(section, 0x00, at)?
        .as_chunks::<4>()
        .0
        .iter()
        .map(|[n0, n1, p0, p1]| {
            (
                u16::from_be_bytes([*n0, *n1]),
                u16::from_be_bytes([p0 & 0x1F, *p1]),
            )
        })
        .filter(|(number, _)| *number != 0)
        .collect())
}

/// One stream a program map lists.
pub(crate) struct Listed {
    pub stream_type: u8,
    pub pid: u16,
    pub descriptors: Vec<Descriptor>,
}

/// A program map table: the program's clock stream, and its streams.
pub(crate) fn program_map(section: &[u8], at: u64) -> Result<(u16, Vec<Listed>), Error> {
    let short = Error::Invalid {
        at,
        what: "a program map that runs past its end",
    };
    let data = body(section, 0x02, at)?;
    let [pcr0, pcr1, info0, info1] = *data.first_chunk::<4>().ok_or(short.clone())?;
    let pcr_pid = u16::from_be_bytes([pcr0 & 0x1F, pcr1]);
    let info = usize::from(u16::from_be_bytes([info0 & 0x0F, info1]));
    let mut rest = data.get(4 + info..).ok_or(short.clone())?;
    let mut streams = Vec::new();
    while let Some([stream_type, pid0, pid1, len0, len1]) = rest.first_chunk::<5>().copied() {
        let length = usize::from(u16::from_be_bytes([len0 & 0x0F, len1]));
        let info = rest.get(5..5 + length).ok_or(short.clone())?;
        streams.push(Listed {
            stream_type,
            pid: u16::from_be_bytes([pid0 & 0x1F, pid1]),
            descriptors: descriptors(info),
        });
        rest = rest.get(5 + length..).unwrap_or(&[]);
    }
    Ok((pcr_pid, streams))
}

/// The descriptors in a stream's information, stopping at one that runs past the end.
fn descriptors(mut data: &[u8]) -> Vec<Descriptor> {
    let mut out = Vec::new();
    while let Some([tag, length]) = data.first_chunk::<2>().copied() {
        let Some(body) = data.get(2..2 + usize::from(length)) else {
            break;
        };
        out.push(Descriptor {
            tag,
            data: body.to_vec(),
        });
        data = data.get(2 + usize::from(length)..).unwrap_or(&[]);
    }
    out
}

/// The first language a stream's descriptors give, as a three-letter ISO 639-2 code.
pub(crate) fn language(descriptors: &[Descriptor]) -> Option<String> {
    let code = descriptors
        .iter()
        .find(|d| d.tag == LANGUAGE)?
        .data
        .first_chunk::<3>()?;
    code.iter().all(u8::is_ascii_alphabetic).then(|| {
        code.iter()
            .map(|&b| char::from(b.to_ascii_lowercase()))
            .collect()
    })
}

/// The format identifier a stream's registration descriptor gives, such as `AC-3` or `HEVC`.
pub(crate) fn registration(descriptors: &[Descriptor]) -> Option<[u8; 4]> {
    descriptors
        .iter()
        .find(|d| d.tag == REGISTRATION)?
        .data
        .first_chunk::<4>()
        .copied()
}

#[cfg(test)]
mod tests;
