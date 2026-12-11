//! Scoring video frames against their source with SSIM, the structural similarity index of
//! Wang, Bovik, Sheikh and Simoncelli, "Image Quality Assessment: From Error Visibility to
//! Structural Similarity" (IEEE Transactions on Image Processing, 2004), written from the paper
//! for Pieria's own tests and benchmarks (`docs/decisions/ssim.md`), such as checking a GPU
//! encoder's output against its source in CI.
//!
//! For each pair of planes, the index at a place is equation 13,
//!
//! ```text
//! SSIM(x, y) = (2·μx·μy + C1)(2·σxy + C2) / ((μx² + μy² + C1)(σx² + σy² + C2))
//! ```
//!
//! with C1 = (K1·L)², C2 = (K2·L)², K1 = 0.01, K2 = 0.03 and L = 2^bits − 1, and a plane's
//! score is the mean of the index over every place its window fits wholly inside (equation 17).
//! [`Window`] chooses the window: the paper's Gaussian, or 8×8 blocks as ffmpeg's `ssim` filter
//! reports. A frame's total weighs each plane's score by its samples, as ffmpeg's does.
//!
//! Frames are raw ([`Format`]), read from two [`Source`](pieria_core::Source)s whose length must
//! be the same whole number of frames ([`compare`]); nothing is decoded here.
//!
//! Audio is scored with a noise-to-mask ratio and a signal-to-noise ratio ([`noise`]), on raw
//! samples too (`docs/decisions/nmr.md`).

#![forbid(unsafe_code)]

mod block;
mod compare;
mod frames;
mod nmr;
mod ssim;

pub use compare::{Summary, compare};
pub use frames::{Format, Frame, Layout};
pub use nmr::{Audio, BAND_COUNT, BANDS, LARGEST, Noise, noise};

use pieria_core::Error;

/// Where, around each place, the means, variances and covariance are taken.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Window {
    /// The paper's 11×11 Gaussian of standard deviation 1.5 samples, at every place it fits:
    /// the definition, and the default.
    #[default]
    Gaussian,
    /// A uniform 8×8 window every 4 samples across and down, variances over 63: what tools
    /// commonly report, and what ffmpeg's `ssim` filter gives, to about 1e-6.
    Blocks,
}

impl Window {
    /// The window's side, in samples: a plane must be at least this wide and high.
    pub fn side(self) -> usize {
        match self {
            Self::Gaussian => ssim::SIDE,
            Self::Blocks => block::SIDE,
        }
    }
}

/// One frame's scores, or the mean of several frames' scores.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Scores {
    /// The Y plane's.
    pub y: f64,
    /// The U plane's.
    pub u: f64,
    /// The V plane's.
    pub v: f64,
    /// The three planes' scores weighed by their samples: for 4:2:0, Y four times as much as
    /// U or V.
    pub all: f64,
}

/// Scores frames of one layout with one window, keeping its working memory between frames.
#[derive(Debug, Clone)]
pub struct Scorer {
    layout: Layout,
    window: Window,
    gaussian: ssim::Gaussian,
    blocks: block::Blocks,
}

impl Scorer {
    /// A scorer for `layout`'s frames with `window`, refused if a plane is smaller than the
    /// window.
    pub fn new(layout: Layout, window: Window) -> Result<Self, Error> {
        let side = window.side();
        if layout.planes().iter().any(|&(w, h)| w < side || h < side) {
            return Err(Error::Unsupported {
                at: 0,
                what: "a plane smaller than the window",
            });
        }
        Ok(Self {
            layout,
            window,
            gaussian: ssim::Gaussian::default(),
            blocks: block::Blocks::default(),
        })
    }

    /// The scores of the frame `distorted` against the frame `reference`, both of the
    /// scorer's layout; `None` if either isn't.
    pub fn frame(&mut self, reference: &Frame, distorted: &Frame) -> Option<Scores> {
        let bits = self.layout.format().bits();
        let mut scores = [0.0; 3];
        let mut weighed = 0.0;
        let mut samples = 0;
        let planes = reference.planes.iter().zip(&distorted.planes);
        for ((score, (a, b)), &(w, h)) in scores.iter_mut().zip(planes).zip(&self.layout.planes()) {
            *score = match self.window {
                Window::Gaussian => self.gaussian.plane(a, b, w, h, bits)?,
                Window::Blocks => self.blocks.plane(a, b, w, h, bits)?,
            };
            weighed += *score * (w * h) as f64;
            samples += w * h;
        }
        let [y, u, v] = scores;
        Some(Scores {
            y,
            u,
            v,
            all: weighed / samples as f64,
        })
    }
}

/// C1 and C2 for `bits`-bit samples: (0.01·L)² and (0.03·L)², L = 2^bits − 1.
pub(crate) fn constants(bits: u32) -> (f64, f64) {
    let l = f64::from((1u32 << bits) - 1);
    ((0.01 * l) * (0.01 * l), (0.03 * l) * (0.03 * l))
}

/// The index at one place from its means, variances and covariance (the paper's equation 13).
pub(crate) fn index(mx: f64, my: f64, vx: f64, vy: f64, cxy: f64, c1: f64, c2: f64) -> f64 {
    ((2.0 * mx * my + c1) * (2.0 * cxy + c2)) / ((mx * mx + my * my + c1) * (vx + vy + c2))
}

#[cfg(test)]
mod tests;
