//! A decoded picture kept in a slot of the decoded picture buffer: its samples and motion,
//! shared with the pictures predicting from it, and what identifies it.

use std::sync::Arc;

use crate::frame::Frame;
use crate::output::Crop;

/// A picture in a slot.
#[derive(Debug, Clone)]
pub(crate) struct Stored {
    /// Its samples and motion, published as they are decoded.
    pub(crate) frame: Arc<Frame>,
    /// A number no other picture of the stream has, so references to it can be told apart
    /// from references to others: the deblocking filter and temporal direct prediction compare
    /// pictures, not reference indices (8.7.2.1, 8.4.1.2.3).
    pub(crate) id: i32,
    /// Its `PicOrderCnt()`.
    pub(crate) poc: i32,
    /// The part of it put out.
    pub(crate) crop: Crop,
}
