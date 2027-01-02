//! How much each of a missing sample's estimates counts, by how much the picture moves there.
//!
//! The estimates are published ones, and [`crate::plain::line`] makes them: the samples above and
//! below (the field's own, `kept`), the same place in the fields before and after (`woven`), the
//! average along an edge (`edge`), the three-point median of the field's own and those (`median`),
//! and two corrections that make fine detail of the lines around: the field's lines further away
//! (`far`), and how the fields before and after differ from their own lines around (`woven` less
//! `around`), which BBC Research's three-field filter takes from them.
//!
//! The numbers are least squares over moving free films (Sintel, Big Buck Bunny, Tears of Steel) and
//! stills moved by parts of a sample, their fields taken from whole pictures so that the lines left
//! out are known, each class of movement fitted by itself. Two things are set by hand
//! (`docs/decisions/deinterlacing.md`): still luma is woven, as coding noise must not soften it, and
//! what moves a little is brought from that to the fit over a few classes; and luma's two
//! corrections count 1/32 more, as the fit alone is softer than the pictures it was made from.
//! Luma's last three classes are fitted to rolling and crawling text as well: it moves by more than
//! nearly anything in those films, and asks for more of the lines further away.

/// The classes of movement: 0 to 8 by single steps of 8 bits, then by four steps each.
pub(crate) const CLASSES: usize = 16;

/// What each estimate counts, in 64ths, for every class of movement. All of a class add up to 64,
/// `kept` and `woven` counting for two samples each and `around` taken away.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Weights {
    /// The sample above, and the one below.
    pub(crate) kept: [i8; CLASSES],
    /// The one before, and the one after.
    pub(crate) woven: [i8; CLASSES],
    /// The mean along the edge.
    pub(crate) edge: [i8; CLASSES],
    /// The median.
    pub(crate) median: [i8; CLASSES],
    /// The mean of the samples three lines above and below. This weight alone may be below 0.
    pub(crate) far: [i8; CLASSES],
    /// The mean of the four two lines above and below in the fields before and after, taken away.
    pub(crate) around: [i8; CLASSES],
    /// The movement from which on a sample may be lighter or darker than the lines above and below and the
    /// other field all are. Below it, going further only rings beside hard edges; what moves faster, as
    /// running text does, needs it for its edges.
    pub(crate) free: u8,
}

/// The class of a movement of `moved` steps of 8 bits.
#[inline(always)]
pub(crate) fn class(moved: u8) -> usize {
    usize::from(moved.min(8) + (moved.saturating_sub(8) >> 2).min(7))
}

/// Luma's weights.
pub(crate) const LUMA: Weights = Weights {
    kept: [0, 2, 10, 14, 15, 12, 12, 13, 17, 21, 22, 24, 26, 26, 27, 38],
    woven: [32, 30, 26, 19, 10, 8, 8, 10, 10, 8, 6, 6, 6, 4, 2, 0],
    edge: [0, 4, 8, 8, 8, 10, 10, 10, 12, 16, 18, 18, 20, 22, 20, 4],
    median: [0, 0, 0, 10, 24, 28, 28, 26, 18, 10, 8, 6, 2, 2, 4, 0],
    far: [0, 0, 0, 0, 2, 2, 2, 2, 0, -4, -6, -8, -10, -12, -14, -16],
    around: [0, 4, 16, 20, 20, 16, 16, 20, 20, 16, 12, 12, 12, 8, 4, 0],
    free: 36,
};

/// Chroma's weights.
pub(crate) const CHROMA: Weights = Weights {
    kept: [0, 4, 16, 16, 17, 15, 14, 14, 16, 22, 24, 24, 25, 25, 23, 18],
    woven: [32, 22, 10, 10, 10, 8, 6, 6, 4, 2, 2, 2, 0, 0, 0, 0],
    edge: [0, 4, 6, 8, 8, 10, 10, 12, 16, 20, 20, 20, 20, 20, 24, 32],
    median: [0, 16, 20, 20, 20, 22, 24, 22, 18, 6, 2, 2, 0, 0, 0, 0],
    far: [0, 4, 6, 4, 2, 2, 2, 2, -2, -6, -6, -6, -6, -6, -6, -4],
    around: [0, 12, 20, 20, 20, 16, 12, 12, 8, 4, 4, 4, 0, 0, 0, 0],
    free: 0,
};
