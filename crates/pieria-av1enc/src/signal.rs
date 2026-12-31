//! What a stream says of its pictures beside their size and depth, in its sequence header: their
//! colours, range and chroma's place (5.5.2), and the level it claims for its rates.

use pieria_core::Error;

use crate::bits::BitWriter;

/// `MC_IDENTITY`, R'G'B', which 4:2:0 pictures can't be (6.4.2).
const IDENTITY: u8 = 0;
/// `CSP_RESERVED`: positions of chroma from here on have no meaning.
const RESERVED: u8 = 3;
/// The greatest `seq_level_idx`: the maximum parameters level.
const HIGHEST: u8 = 31;

/// What the sequence header says of the pictures. By default nothing, as earlier versions coded:
/// unknown colours in the narrow range, and the level of the frame's size alone.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Signal {
    /// ITU-T H.273's codes for the colour primaries, transfer characteristics and matrix
    /// coefficients, each 2 where it isn't known.
    pub colour: Option<[u8; 3]>,
    /// Whether samples use the full range of their values (`color_range`).
    pub full_range: bool,
    /// Where chroma samples lie (`chroma_sample_position`): 0 where it isn't known, 1 between
    /// two lines of luma and level with its columns, 2 at a luma sample.
    pub chroma_position: u8,
    /// The least `seq_level_idx` to claim, for a host that knows the frame and bit rates, which
    /// the encoder's own choice leaves out: the greater of the two is claimed.
    pub least_level: u8,
}

impl Signal {
    /// Refuses what the sequence header has no place for.
    pub(crate) fn check(&self) -> Result<(), Error> {
        let identity = self.colour.is_some_and(|[.., matrix]| matrix == IDENTITY);
        if identity || self.chroma_position >= RESERVED || self.least_level > HIGHEST {
            return Err(Error::Invalid {
                at: 0,
                what: "AV1 encoder: a matrix, place of chroma or level 4:2:0 pictures don't have",
            });
        }
        Ok(())
    }

    /// `color_config( )` from `color_description_present_flag` to `chroma_sample_position`, of
    /// 4:2:0 pictures in the Main profile.
    pub(crate) fn write(&self, w: &mut BitWriter) {
        w.flag(self.colour.is_some()); // color_description_present_flag
        for code in self.colour.into_iter().flatten() {
            w.f(8, code.into()); // color_primaries, transfer_characteristics, matrix_coefficients
        }
        w.flag(self.full_range); // color_range
        w.f(2, self.chroma_position.into()); // chroma_sample_position
    }
}

#[cfg(test)]
mod tests;
