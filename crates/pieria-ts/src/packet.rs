//! Transport packets (ITU-T H.222.0, table 2-2) and their adaptation field (table 2-6).

use pieria_core::Error;

/// Every transport packet starts with this byte.
pub(crate) const SYNC: u8 = 0x47;
/// A transport packet's length.
pub(crate) const PACKET: usize = 188;

/// One transport packet, as far as Pieria reads it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Packet<'a> {
    /// The packet's stream.
    pub pid: u16,
    /// Whether a PES packet or a section starts in this payload.
    pub unit_start: bool,
    /// Whether the payload is scrambled (encrypted).
    pub scrambled: bool,
    /// Whether the adaptation field marks this as a random access point.
    pub random_access: bool,
    /// The continuity counter, which goes up by one with each of a stream's packets that carry a
    /// payload (2.4.3.3).
    pub counter: u8,
    /// The payload after the header and adaptation field.
    pub payload: &'a [u8],
}

/// The transport packet in `data` (exactly 188 bytes, from byte `at` of the file).
pub(crate) fn parse(data: &[u8], at: u64) -> Result<Packet<'_>, Error> {
    let [sync, b1, b2, b3] = *data.first_chunk::<4>().ok_or(Error::Truncated { at })?;
    if sync != SYNC {
        return Err(Error::Invalid {
            at,
            what: "a transport packet without its sync byte",
        });
    }
    let pid = u16::from_be_bytes([b1 & 0x1F, b2]);
    let unit_start = b1 & 0x40 != 0;
    let scrambled = b3 >> 6 != 0;
    let control = (b3 >> 4) & 0x3;
    let mut payload_at = 4;
    let mut random_access = false;
    if control & 0x2 != 0 {
        let length = usize::from(*data.get(4).ok_or(Error::Truncated { at })?);
        if length > 0 {
            random_access = data.get(5).is_some_and(|flags| flags & 0x40 != 0);
        }
        payload_at = 5 + length;
    }
    let payload = if control & 0x1 != 0 {
        data.get(payload_at..).ok_or(Error::Invalid {
            at,
            what: "an adaptation field longer than its packet",
        })?
    } else {
        &[]
    };
    Ok(Packet {
        pid,
        unit_start,
        scrambled,
        random_access,
        counter: b3 & 0x0F,
        payload,
    })
}

/// How long each packet is in `data`, which starts at a packet: 188 for a transport stream,
/// 192 when each packet carries a 4-byte prefix before its sync byte (as in `.m2ts`). Three
/// sync bytes in a row at the same spacing decide it.
pub(crate) fn framing(data: &[u8]) -> Option<(usize, usize)> {
    [(PACKET, 0), (PACKET + 4, 4)]
        .into_iter()
        .find(|&(size, prefix)| (0..3).all(|i| data.get(prefix + i * size) == Some(&SYNC)))
}

#[cfg(test)]
mod tests;
