//! Sample descriptions (`stsd`): how a track's samples are coded. A video entry's fixed fields
//! follow 3GPP TS 26.244 (table 6.2), an audio entry's ETSI TS 102 366 (annex F.3), which gives
//! them as identical to ISO's AudioSampleEntry. Atoms after the fixed fields, such as a codec's
//! configuration, are kept as they are.

use pieria_core::{Error, Limits};

use crate::atom::{FourCc, Reader, as_u64, children};

/// One sample description.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    /// The coding format: `avc1`, `hvc1`, `dvh1`, `av01`, `mp4a`, `ac-3`, `ec-3`, `Opus`,
    /// `fLaC`, `alac`, `tx3g`…
    pub format: FourCc,
    /// Which data reference holds the samples.
    pub data_reference_index: u16,
    /// The fixed fields, by kind of media.
    pub kind: EntryKind,
    /// The atoms after the fixed fields, such as `avcC`, `hvcC`, `av1C`, `dvcC`, `esds`,
    /// `dOps`, `dfLa`, `dac3`, `dec3`, `colr` or `pasp`.
    pub extra: Vec<ExtraAtom>,
}

impl Entry {
    /// The body of the description's atom of type `kind`, among its own atoms or, in a
    /// QuickTime sound description, inside its `wave` atom (Apple's "siDecompressionParam
    /// atom"), where QuickTime keeps a codec's configuration such as `esds`.
    pub fn atom(&self, kind: &[u8; 4]) -> Option<&[u8]> {
        let own = self.extra.iter().find(|a| &a.kind.0 == kind);
        if let Some(a) = own {
            return Some(&a.data);
        }
        self.extra
            .iter()
            .filter(|a| &a.kind.0 == b"wave")
            .flat_map(|wave| children(&wave.data, 0).map_while(Result::ok))
            .find(|child| &child.kind == kind)
            .map(|child| child.body)
    }
}

/// A sample description's fixed fields.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EntryKind {
    /// A video track's.
    Video {
        /// Width in pixels.
        width: u16,
        /// Height in pixels.
        height: u16,
        /// The compressor's name, if one is given.
        compressor: Option<String>,
        /// Bits per pixel (24 for colour with no alpha).
        depth: u16,
    },
    /// An audio track's, from a version 2 QuickTime description's own fields when it has them.
    Audio {
        /// How many channels (some formats, AC-3 among them, say to ignore this).
        channels: u16,
        /// Bits per sample.
        sample_size: u16,
        /// Samples per second; in versions 0 and 1, rates above 65,535 Hz don't fit and are
        /// given by the media's time scale instead.
        sample_rate: u32,
    },
    /// Another kind of track's (subtitles, timecode…): everything after the common fields.
    Other {
        /// The description's data.
        data: Vec<u8>,
    },
}

/// An atom inside a sample description.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtraAtom {
    /// Its type.
    pub kind: FourCc,
    /// Its data, without its header.
    pub data: Vec<u8>,
}

/// The sample descriptions in a sample table's `body`, read by the layout `handler` calls for.
pub(crate) fn descriptions(
    body: &[u8],
    at: u64,
    handler: FourCc,
    limits: &Limits,
) -> Result<Vec<Entry>, Error> {
    let mut found = None;
    for child in children(body, at) {
        let child = child?;
        if &child.kind == b"stsd" {
            found = Some(child);
            break;
        }
    }
    let Some(stsd) = found else {
        return Ok(Vec::new());
    };
    let mut r = Reader::new(stsd.body, stsd.at);
    r.version_and_flags()?;
    let count = r.u32()?;
    limits.elements(u64::from(count), stsd.at)?;
    let (rest, rest_at) = r.rest();
    let mut entries = Vec::new();
    for child in children(rest, rest_at).take(usize::try_from(count).unwrap_or(usize::MAX)) {
        let child = child?;
        entries.push(entry(
            FourCc(child.kind),
            child.body,
            child.at,
            handler,
            limits,
        )?);
    }
    Ok(entries)
}

fn entry(
    format: FourCc,
    body: &[u8],
    at: u64,
    handler: FourCc,
    limits: &Limits,
) -> Result<Entry, Error> {
    let mut r = Reader::new(body, at);
    r.skip(6)?; // reserved
    let data_reference_index = r.u16()?;
    let kind = match &handler.bytes() {
        b"vide" => video(&mut r)?,
        b"soun" => audio(&mut r, at)?,
        _ => {
            let (data, data_at) = r.rest();
            // An MPEG-4 systems entry (`mp4s`, as for DVD subtitles) has nothing but atoms
            // after the common fields: its `esds` among them.
            let extra = if &format.0 == b"mp4s" {
                extra_atoms(data, data_at, limits)?
            } else {
                Vec::new()
            };
            return Ok(Entry {
                format,
                data_reference_index,
                kind: EntryKind::Other {
                    data: data.to_vec(),
                },
                extra,
            });
        }
    };
    let (rest, rest_at) = r.rest();
    Ok(Entry {
        format,
        data_reference_index,
        kind,
        extra: extra_atoms(rest, rest_at, limits)?,
    })
}

/// The atoms after a description's fixed fields.
fn extra_atoms(rest: &[u8], rest_at: u64, limits: &Limits) -> Result<Vec<ExtraAtom>, Error> {
    let mut extra = Vec::new();
    for child in children(without_terminator(rest), rest_at) {
        let child = child?;
        limits.elements(as_u64(extra.len()).saturating_add(1), child.at)?;
        extra.push(ExtraAtom {
            kind: FourCc(child.kind),
            data: child.body.to_vec(),
        });
    }
    Ok(extra)
}

/// `atoms` without the zero bytes Apple's QuickTime muxer ends a sample entry's atoms with:
/// four of them, observed in its H.264 and HEVC files, too few to be an atom. Fewer than eight
/// trailing zero bytes are taken as that end.
fn without_terminator(atoms: &[u8]) -> &[u8] {
    let mut end = atoms.len();
    let mut at = 0;
    while let Some(&head) = atoms.get(at..).and_then(<[u8]>::first_chunk::<4>) {
        let size = u32::from_be_bytes(head);
        if size < 8 {
            break;
        }
        at = at.saturating_add(usize::try_from(size).unwrap_or(usize::MAX));
    }
    if let Some(tail) = atoms.get(at..)
        && tail.len() < 8
        && tail.iter().all(|&b| b == 0)
    {
        end = at;
    }
    atoms.get(..end).unwrap_or(atoms)
}

/// A video entry's fixed fields (3GPP TS 26.244, table 6.2).
fn video(r: &mut Reader<'_>) -> Result<EntryKind, Error> {
    r.skip(16)?; // reserved
    let width = r.u16()?;
    let height = r.u16()?;
    r.skip(4 + 4 + 4 + 2)?; // horizontal and vertical resolution, reserved, frame count
    let name = r.bytes::<32>()?;
    let depth = r.u16()?;
    r.skip(2)?; // -1
    // The compressor's name is a counted string: a length byte, then up to 31 bytes.
    let compressor = name
        .split_first()
        .and_then(|(n, text)| text.get(..usize::from(*n)))
        .and_then(|text| std::str::from_utf8(text).ok())
        .filter(|text| !text.is_empty())
        .map(str::to_owned);
    Ok(EntryKind::Video {
        width,
        height,
        compressor,
        depth,
    })
}

/// An audio entry's fixed fields (ETSI TS 102 366, annex F.3). Where ISO reserves the first
/// eight bytes, QuickTime keeps a sound description version there; versions 1 and 2 add fields
/// no free specification describes, so they're refused.
/// A sound description: version 0 as MP4 has it, or QuickTime's versions 1 and 2 as Apple's
/// QuickTime File Format describes them.
fn audio(r: &mut Reader<'_>, at: u64) -> Result<EntryKind, Error> {
    let version = r.u16()?;
    r.skip(6)?; // revision and vendor, reserved in MP4
    let channels = r.u16()?;
    let sample_size = r.u16()?;
    r.skip(4)?; // compression ID and packet size, reserved in MP4
    let sample_rate = r.u32()? >> 16;
    match version {
        0 => {}
        // Samples per packet, and bytes per packet, frame and sample.
        1 => r.skip(16)?,
        2 => return version_2(r, at),
        _ => {
            return Err(Error::Unsupported {
                at,
                what: "a sound description version other than 0, 1 and 2",
            });
        }
    }
    Ok(EntryKind::Audio {
        channels,
        sample_size,
        sample_rate,
    })
}

/// Where a version 2 description's own fields end: its 8-byte header, the common fields and
/// version 0's, then 36 bytes of its own.
const VERSION_2_END: u32 = 72;

/// Version 2's own fields, which replace version 0's channels, sample size and rate. Apple's
/// field list leaves out the 64-bit sample rate (`audioSampleRate`) its text names; its place,
/// right after `sizeOfStructOnly`, was observed (`docs/observations/quicktime-sound-v2.md`).
fn version_2(r: &mut Reader<'_>, at: u64) -> Result<EntryKind, Error> {
    let extensions_at = r.u32()?; // sizeOfStructOnly
    let rate = f64::from_bits(r.u64()?);
    let channels = r.u32()?;
    r.skip(4)?; // always 0x7F000000
    let bits = r.u32()?;
    r.skip(12)?; // format flags, and bytes and frames per packet
    let past = extensions_at
        .checked_sub(VERSION_2_END)
        .ok_or(Error::Invalid {
            at,
            what: "a version 2 sound description whose extensions start inside its fields",
        })?;
    r.skip(usize::try_from(past).unwrap_or(usize::MAX))?;
    let too_wide = Error::Invalid {
        at,
        what: "a version 2 sound description with more channels or bits than fit 16 bits",
    };
    Ok(EntryKind::Audio {
        channels: u16::try_from(channels).map_err(|_| too_wide.clone())?,
        sample_size: u16::try_from(bits).map_err(|_| too_wide)?,
        sample_rate: if rate.is_finite() && (1.0..=f64::from(u32::MAX)).contains(&rate) {
            rate.round() as u32
        } else {
            0
        },
    })
}

#[cfg(test)]
mod tests;
