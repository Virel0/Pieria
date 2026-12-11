//! An access unit's MLP sync: its length and check nibble, the major sync some units carry,
//! and the substream directory, as Dolby's bitstream description (2018, sections 3.3 and 4.1
//! to 4.5) gives them. Every check the description defines here is made.

use pieria_bits::BitReader;
use pieria_core::Error;
use pieria_headers::truehd::MAJOR_SYNC;

use crate::check;

/// The most substreams the 4-bit count allows that a stream may have.
pub(crate) const MAX_SUBSTREAMS: usize = 15;

/// The major sync's signature (section 4.2.3).
const SIGNATURE: u16 = 0xB752;

/// What a major sync says, of what decoding needs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct MajorSync {
    /// Samples per second.
    pub(crate) sample_rate: u32,
    /// Samples per channel in an access unit: 40 at 44.1 and 48 kHz, 80 at twice that, 160 at
    /// four times (section 2.2).
    pub(crate) frame: usize,
    /// How many substreams each access unit holds.
    pub(crate) substreams: usize,
    /// Which substreams carry the 2-, 6- and 8-channel presentations (section 4.2.9).
    pub(crate) substream_info: u8,
    /// The 2-channel presentation's modifier (table 4).
    pub(crate) modifier_2ch: u8,
    /// The 6-channel presentation's channel assignment (table 7).
    pub(crate) assignment_6ch: u8,
    /// The 8-channel presentation's channel assignment (tables 10 and 11).
    pub(crate) assignment_8ch: u16,
    /// The flags field (table 12).
    pub(crate) flags: u16,
}

/// One substream's entry in the directory.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Entry {
    /// Where the substream's segment ends, with its checks, in bytes from the unit's start.
    pub(crate) end: usize,
    /// Whether the segment ends with a parity byte and a CRC.
    pub(crate) checked: bool,
    /// Whether the segment has no restart header: set in units without a major sync, clear in
    /// those with one (section 4.5.2).
    pub(crate) restart_nonexistent: bool,
}

/// An access unit's sync and directory, read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Unit {
    /// The unit's length in bytes.
    pub(crate) len: usize,
    /// The major sync, if the unit starts with one.
    pub(crate) major: Option<MajorSync>,
    /// Where the first substream's segment starts, in bytes from the unit's start.
    pub(crate) start: usize,
    /// The directory, one entry per substream.
    pub(crate) entries: [Entry; MAX_SUBSTREAMS],
}

/// Reads the access unit `data` starts with: its sync, and its directory for the `substreams`
/// the last major sync gave (or the unit's own). A unit without a major sync before any has
/// been read is an error, as is any failed check or a directory that points outside the unit.
/// The sync's checks come before the unit's length: only a unit whose sync passes them and
/// that runs past `data` is cut short ([`Error::Truncated`]).
pub(crate) fn read_unit(data: &[u8], substreams: Option<usize>) -> Result<Unit, Error> {
    let head = data.first_chunk::<4>().ok_or(Error::Truncated { at: 0 })?;
    let len = ((usize::from(head[0] & 0x0F) << 8) | usize::from(head[1])) * 2;
    let has_major = data.get(4..8) == Some(&MAJOR_SYNC[..]);
    let (major, after) = if has_major {
        let (major, size) = read_major_sync(data.get(4..).unwrap_or_default())?;
        (Some(major), 4 + size)
    } else {
        (None, 4)
    };
    let substreams = major
        .map(|m| m.substreams)
        .or(substreams)
        .ok_or(invalid("a TrueHD access unit before any major sync"))?;
    let mut r = BitReader::new(data.get(after..).unwrap_or_default());
    let mut entries = [Entry::default(); MAX_SUBSTREAMS];
    let mut ends = [0usize; MAX_SUBSTREAMS];
    for (entry, end) in entries.iter_mut().zip(&mut ends).take(substreams) {
        let extra = r.read_bit()?;
        entry.restart_nonexistent = r.read_bit()?;
        entry.checked = r.read_bit()?;
        let _reserved = r.read_bit()?;
        *end = usize::try_from(r.read_bits(12)?).unwrap_or(usize::MAX);
        if extra {
            // Dynamic range control, which decoding to PCM leaves alone.
            r.skip_bits(16)?;
        }
    }
    let directory = usize::try_from(r.position() / 8).unwrap_or(usize::MAX);
    let start = after + directory;
    let sync = [data.get(..4), data.get(after..start)];
    let nibbles = sync
        .iter()
        .flatten()
        .fold(0, |x, part| x ^ check::nibbles(part));
    if nibbles != 0x0F {
        return Err(invalid("a TrueHD access unit whose check nibble fails"));
    }
    if len < start {
        return Err(invalid("a TrueHD access unit shorter than its sync"));
    }
    if len > data.len() {
        return Err(Error::Truncated { at: 0 });
    }
    let mut last = start;
    for (entry, end) in entries.iter_mut().zip(ends).take(substreams) {
        entry.end = start.saturating_add(end.saturating_mul(2));
        let least = last + if entry.checked { 2 } else { 0 };
        if entry.end < least || entry.end > len {
            return Err(invalid(
                "a TrueHD substream that ends outside its access unit",
            ));
        }
        last = entry.end;
    }
    Ok(Unit {
        len,
        major,
        start,
        entries,
    })
}

/// Reads a major sync from its sync word on, checking its CRC and signature, and says how
/// many bytes it took.
fn read_major_sync(data: &[u8]) -> Result<(MajorSync, usize), Error> {
    let mut r = BitReader::new(data);
    r.skip_bits(32)?;
    let rate_code = r.read_bits(4)?;
    let _multichannel_types = r.read_bits(4)?;
    let modifier_2ch = r.read_bits(2)? as u8;
    let _modifier_6ch = r.read_bits(2)?;
    let assignment_6ch = r.read_bits(5)? as u8;
    let _modifier_8ch = r.read_bits(2)?;
    let assignment_8ch = r.read_bits(13)? as u16;
    let signature = r.read_bits(16)?;
    let flags = r.read_bits(16)? as u16;
    let _reserved = r.read_bits(16)?;
    let _rate = r.read_bits(16)?;
    let substreams = r.read_bits(4)? as usize;
    let _reserved = r.read_bits(2)?;
    let _extended_substream_info = r.read_bits(2)?;
    let substream_info = r.read_bits(8)? as u8;
    // Channel meaning: 64 bits, the last of which says whether more follows; what follows
    // gives its own length in 16-bit words, less one, counting the 4 bits that give it.
    r.skip_bits(63)?;
    if r.read_bit()? {
        let words = r.read_bits(4)? + 1;
        r.skip_bits(words * 16 - 4)?;
    }
    let crc_at = usize::try_from(r.position() / 8).unwrap_or(usize::MAX);
    let stored = r.read_bits(16)? as u16;
    // The CRC first, so that damage reads as damage rather than as a form not observed.
    if check::major_sync_crc(data.get(..crc_at).unwrap_or_default()) != stored {
        return Err(invalid("a TrueHD major sync whose CRC fails"));
    }
    if signature != u64::from(SIGNATURE) {
        return Err(Error::Unsupported {
            at: 8,
            what: "a TrueHD major sync of a form not observed",
        });
    }
    let (sample_rate, frame) = match rate_code {
        0b0000 => (48_000, 40),
        0b0001 => (96_000, 80),
        0b0010 => (192_000, 160),
        0b1000 => (44_100, 40),
        0b1001 => (88_200, 80),
        0b1010 => (176_400, 160),
        _ => return Err(invalid("a TrueHD sample rate that is reserved")),
    };
    if substreams == 0 {
        return Err(invalid("a TrueHD stream without substreams"));
    }
    let major = MajorSync {
        sample_rate,
        frame,
        substreams,
        substream_info,
        modifier_2ch,
        assignment_6ch,
        assignment_8ch,
        flags,
    };
    Ok((major, crc_at + 2))
}

fn invalid(what: &'static str) -> Error {
    Error::Invalid { at: 0, what }
}

#[cfg(test)]
mod tests;
