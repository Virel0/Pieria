//! Dolby TrueHD's access units and major sync, as far as observation confirmed them: no free
//! specification describes TrueHD. `docs/observations/truehd-atmos.md` says what was observed
//! and how each field read here was confirmed. Only the access units' lengths and whether a
//! stream carries Dolby Atmos are read; nothing else in the major sync is interpreted.

use pieria_core::Error;

use crate::invalid;

/// The sync word a TrueHD major sync starts with, 4 bytes into its access unit.
pub const MAJOR_SYNC: [u8; 4] = [0xF8, 0x72, 0x6F, 0xBA];

/// The two bytes 8 bytes into every major sync observed.
const SIGNATURE: [u8; 2] = [0xB7, 0x52];

/// What a major sync says, of what was confirmed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MajorSync {
    /// Whether the stream carries Dolby Atmos: true or false when the two fields observed to
    /// mark it agree, `None` when they don't.
    pub atmos: Option<bool>,
}

/// The access units `data` holds, one after another: each takes the low 12 bits of its first
/// two bytes, times two, in bytes. A length shorter than its 4-byte header, or one running past
/// the end of `data`, is an error.
pub fn access_units(data: &[u8]) -> impl Iterator<Item = Result<&[u8], Error>> {
    let mut rest = data;
    let mut failed = false;
    std::iter::from_fn(move || {
        if failed || rest.is_empty() {
            return None;
        }
        let at = data.len() - rest.len();
        let unit = rest.first_chunk::<2>().and_then(|&[b0, b1]| {
            let len = ((usize::from(b0 & 0x0F) << 8) | usize::from(b1)) * 2;
            (len >= 4).then_some(len)
        });
        let Some((unit, after)) = unit.and_then(|len| rest.split_at_checked(len)) else {
            failed = true;
            return Some(Err(Error::Invalid {
                at: u64::try_from(at).unwrap_or(u64::MAX),
                what: "a TrueHD access unit shorter than its header or past its data",
            }));
        };
        rest = after;
        Some(Ok(unit))
    })
}

/// The first major sync among the access units in `data`, if any carries one.
pub fn find_major_sync(data: &[u8]) -> Result<Option<MajorSync>, Error> {
    for unit in access_units(data) {
        if let Some(sync) = unit?.get(4..).filter(|s| s.starts_with(&MAJOR_SYNC)) {
            return parse_major_sync(sync).map(Some);
        }
    }
    Ok(None)
}

/// Reads a major sync, from its sync word on.
pub fn parse_major_sync(data: &[u8]) -> Result<MajorSync, Error> {
    let b = data.first_chunk::<26>().ok_or(Error::Truncated { at: 0 })?;
    if b[..4] != MAJOR_SYNC {
        return Err(invalid("a TrueHD major sync without its sync word"));
    }
    if b[8..10] != SIGNATURE {
        return Err(Error::Unsupported {
            at: 8,
            what: "a TrueHD major sync of a form not observed",
        });
    }
    let atmos = match (b[10] & 0x10 != 0, b[25] & 0x01 != 0) {
        (true, true) => Some(true),
        (false, false) => Some(false),
        _ => None,
    };
    Ok(MajorSync { atmos })
}

#[cfg(test)]
mod tests;
