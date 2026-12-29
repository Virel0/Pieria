//! What the rate control knows of a picture, whatever codes it.

/// The coarsest quantiser of H.264 and H.265.
pub const MAX_QP: u8 = 51;

/// What a picture is in its stream.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    /// A key picture, coded by itself.
    Key,
    /// A P picture, predicted from the key or P picture before it.
    P,
    /// A B picture, predicted from the nearest reference pictures before and after it, and
    /// whether others are predicted from it.
    B {
        /// Whether others are.
        reference: bool,
    },
}

/// The bits a picture took, and what they were estimated at while its rows were coded.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Size {
    /// The bits it took.
    pub bits: u64,
    /// What they were estimated at.
    pub estimate: u64,
}

/// A picture's quantiser, and what the row coding it is held to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Quantiser {
    /// The quantiser, past the finest one of [`super::Tuning::below`].
    pub qp: u8,
    /// The bits the picture may take at most, whatever the model says.
    pub most: u64,
    /// What the model says it takes, 0 at a constant quantiser.
    pub expected: u64,
}
