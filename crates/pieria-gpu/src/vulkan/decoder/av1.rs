//! AV1's part of a decoder: so far, the levels a device's decoder reaches, as the stream front
//! end's format gives them.

/// The highest `seq_level_idx` naming a level (7.3); 31 names none.
const HIGHEST_LEVEL: u8 = 23;
/// `seq_level_idx` for a stream with no level constraints.
const NO_LEVEL: u8 = 31;

/// `StdVideoAV1Level` for `seq_level_idx`, which numbers levels the same way: None for an index
/// AV1 leaves unnamed. A stream of no level (31) asks for none, so it passes as the lowest; the
/// device's sizes and slots, checked besides, say whether it decodes it.
pub(super) fn std_level(seq_level_idx: u8) -> Option<u32> {
    match seq_level_idx {
        0..=HIGHEST_LEVEL => Some(u32::from(seq_level_idx)),
        NO_LEVEL => Some(0),
        _ => None,
    }
}

#[cfg(test)]
mod tests;
