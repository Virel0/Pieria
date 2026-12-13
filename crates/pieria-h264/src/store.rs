//! A decoded picture kept in a slot of the decoded picture buffer: its samples, its motion for
//! later pictures' direct prediction, and what identifies it.

use crate::output::Crop;
use crate::picture::{Motion, Planes};

/// A picture in a slot.
#[derive(Debug, Clone, Default)]
pub(crate) struct Stored {
    pub(crate) planes: Planes,
    pub(crate) motion: Motion,
    /// A number no other picture of the stream has, so references to it can be told apart
    /// from references to others: the deblocking filter and temporal direct prediction compare
    /// pictures, not reference indices (8.7.2.1, 8.4.1.2.3).
    pub(crate) id: i32,
    /// Its `PicOrderCnt()`.
    pub(crate) poc: i32,
    /// The part of it put out.
    pub(crate) crop: Crop,
}
