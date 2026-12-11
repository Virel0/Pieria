//! Which substreams a decoder decodes, and the speakers of the channels it gives, from a major
//! sync (Dolby's bitstream description, 2018, section 4.2: tables 4, 7, 10, 11, 14 and 15).

use pieria_core::Error;

use crate::sync::MajorSync;

/// A speaker a TrueHD channel feeds, by the names of Dolby's bitstream description (section
/// 1.4).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Speaker {
    /// Left.
    L,
    /// Right.
    R,
    /// Centre.
    C,
    /// Low-frequency effects.
    Lfe,
    /// Left surround (ITU-R BS.2051's side left).
    Ls,
    /// Right surround (side right).
    Rs,
    /// Left back.
    Lb,
    /// Right back.
    Rb,
    /// Top front left.
    Tfl,
    /// Top front right.
    Tfr,
    /// Top side left.
    Tsl,
    /// Top side right.
    Tsr,
    /// Left screen.
    Lsc,
    /// Right screen.
    Rsc,
    /// Back centre.
    Cb,
    /// Top centre.
    Tc,
    /// Left surround direct.
    Lsd,
    /// Right surround direct.
    Rsd,
    /// Left wide.
    Lw,
    /// Right wide.
    Rw,
    /// Top front centre.
    Tfc,
    /// Second low-frequency effects.
    Lfe2,
}

/// The presentation a decoder gives: the substreams it takes, 0 up to `top`, and its speakers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Presentation {
    pub(crate) top: usize,
    pub(crate) speakers: Vec<Speaker>,
}

/// The 8-channel presentation's assignment bits (table 10), in order.
const EIGHT: [&[Speaker]; 13] = [
    &[Speaker::L, Speaker::R],
    &[Speaker::C],
    &[Speaker::Lfe],
    &[Speaker::Ls, Speaker::Rs],
    &[Speaker::Tfl, Speaker::Tfr],
    &[Speaker::Lsc, Speaker::Rsc],
    &[Speaker::Lb, Speaker::Rb],
    &[Speaker::Cb],
    &[Speaker::Tc],
    &[Speaker::Lsd, Speaker::Rsd],
    &[Speaker::Lw, Speaker::Rw],
    &[Speaker::Tfc],
    &[Speaker::Lfe2],
];

/// The 8-channel presentation's assignment bits when bit 11 of the flags is set (table 11).
const EIGHT_TOP_SIDE: [&[Speaker]; 5] = [
    &[Speaker::L, Speaker::R],
    &[Speaker::C],
    &[Speaker::Lfe],
    &[Speaker::Ls, Speaker::Rs],
    &[Speaker::Tsl, Speaker::Tsr],
];

/// The presentation with the most channels, up to eight, of those the major sync says are
/// carried rather than copied from a smaller one: the 8-channel one when substreams 0, 1 and 2
/// carry it, else the 6-channel one when substreams 0 and 1 do, else the 2-channel one. Codes
/// the description calls illegal, and an 8-channel presentation said to copy a 6-channel one
/// that isn't carried, are errors; presentations carried in some substreams but not those
/// before them, never observed, are refused, as are assignments of more than 8 or 6 channels.
pub(crate) fn presentation(sync: &MajorSync) -> Result<Presentation, Error> {
    let info = sync.substream_info;
    let eight = (info >> 4) & 0b111;
    let six = (info >> 2) & 0b11;
    if eight == 0 || six == 0 || (eight == 0b011 && six != 0b11) {
        return Err(Error::Invalid {
            at: 0,
            what: "a TrueHD substream info the description calls illegal",
        });
    }
    if (eight & 0b100 != 0 && eight != 0b111) || eight == 0b010 || six == 0b10 {
        return Err(unobserved());
    }
    let (top, speakers) = if eight == 0b111 {
        let table: &[&[Speaker]] = if sync.flags & (1 << 11) != 0 {
            &EIGHT_TOP_SIDE
        } else {
            &EIGHT
        };
        (2, speakers(table, u32::from(sync.assignment_8ch), 13, 8)?)
    } else if six == 0b11 {
        let table = EIGHT.get(..5).unwrap_or_default();
        (1, speakers(table, u32::from(sync.assignment_6ch), 5, 6)?)
    } else {
        // One or two channels: which, substream 0's restart header says.
        (0, vec![Speaker::L, Speaker::R])
    };
    if top >= sync.substreams {
        return Err(Error::Invalid {
            at: 0,
            what: "a TrueHD presentation in substreams the stream doesn't have",
        });
    }
    Ok(Presentation { top, speakers })
}

/// The speakers `bits` of an assignment field `width` bits wide name, in the order of `table`;
/// more than `most` is refused.
fn speakers(
    table: &[&[Speaker]],
    bits: u32,
    width: u32,
    most: usize,
) -> Result<Vec<Speaker>, Error> {
    if bits >> table.len().min(32) != 0 || bits >> width != 0 {
        return Err(Error::Unsupported {
            at: 0,
            what: "a TrueHD channel assignment that is reserved",
        });
    }
    let speakers: Vec<Speaker> = table
        .iter()
        .enumerate()
        .filter(|(i, _)| bits & (1 << i) != 0)
        .flat_map(|(_, s)| s.iter().copied())
        .collect();
    if speakers.len() > most {
        return Err(Error::Unsupported {
            at: 0,
            what: "a TrueHD presentation of more channels than it may have",
        });
    }
    Ok(speakers)
}

fn unobserved() -> Error {
    Error::Unsupported {
        at: 0,
        what: "a TrueHD presentation in substreams of a kind not observed",
    }
}

#[cfg(test)]
mod tests;
