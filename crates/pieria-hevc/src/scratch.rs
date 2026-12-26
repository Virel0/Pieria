//! Buffers a slice's blocks work in, kept from block to block so none is allocated per block.

use crate::intra::Around;
use crate::plane::Samples;

/// The most samples a transform block holds.
pub(crate) const BLOCK: usize = 32 * 32;

/// The most samples a prediction block holds, and the lines above and below that an
/// interpolation filter reads besides.
pub(crate) const PREDICTION: usize = 64 * (64 + 7);

/// The buffers.
#[derive(Debug)]
pub(crate) struct Scratch {
    /// A transform block's coefficients, a line after another; all zero between blocks.
    pub(crate) coeffs: Vec<i16>,
    /// Its residual, and what the first transform stage leaves the second.
    pub(crate) residual: Vec<i16>,
    pub(crate) middle: Vec<i16>,
    /// A prediction block's samples from each reference list before weighting, and the lines
    /// a two-dimensional interpolation filters first.
    pub(crate) predicted: [Vec<i16>; 2],
    pub(crate) rows: Vec<i16>,
    /// The samples an interpolation reads, where some lie outside the reference picture.
    pub(crate) window: Samples,
    /// The samples around an intra block, or nothing while one is predicted.
    pub(crate) around: Option<Box<Around>>,
}

impl Default for Scratch {
    fn default() -> Self {
        Self {
            coeffs: vec![0; BLOCK],
            residual: vec![0; BLOCK],
            middle: vec![0; BLOCK],
            predicted: [vec![0; 64 * 64], vec![0; 64 * 64]],
            rows: vec![0; PREDICTION],
            window: Samples::default(),
            around: None,
        }
    }
}
