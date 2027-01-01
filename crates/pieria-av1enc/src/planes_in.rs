//! A picture handed over whole, in samples of its own size.

use std::sync::Arc;

use pieria_core::Error;
use pieria_videnc::picture::Shared;

use crate::encoder::flow::INVALID;
use crate::lean::{Rows, Sample};

/// A picture's planes, each by rows without a gap: Y, Cb and Cr, chroma of half the size
/// both ways, rounded up. What [`crate::Gop::push_planes`] takes, and gives back for a later
/// picture.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Planes {
    /// Of 8 bits.
    Eight([Vec<u8>; 3]),
    /// Of 10 bits, a sample in the lower bits of each 16.
    Ten([Vec<u16>; 3]),
}

impl Planes {
    /// Planes for pictures of `bit_depth` bits, empty yet.
    pub fn new(bit_depth: u8) -> Self {
        match bit_depth {
            8 => Self::Eight(Default::default()),
            _ => Self::Ten(Default::default()),
        }
    }

    /// How many samples each plane has.
    pub(crate) fn sizes(&self) -> [usize; 3] {
        match self {
            Self::Eight(planes) => planes.each_ref().map(Vec::len),
            Self::Ten(planes) => planes.each_ref().map(Vec::len),
        }
    }

    /// The planes in samples of 16 bits.
    pub(crate) fn wide(&self) -> [Vec<u16>; 3] {
        match self {
            Self::Eight(planes) => planes
                .each_ref()
                .map(|plane| plane.iter().map(|&s| s.into()).collect()),
            Self::Ten(planes) => planes.clone(),
        }
    }

    /// Fills the planes with the samples of `from`; refused if one is past their depth.
    pub(crate) fn fill(&mut self, from: [&[u16]; 3]) -> Result<(), Error> {
        match self {
            Self::Eight(planes) => fill(planes, from),
            Self::Ten(planes) => fill(planes, from),
        }
    }
}

/// A picture handed over, or lent by who holds it as well.
#[derive(Debug, Clone)]
pub(crate) enum Given {
    Own(Planes),
    /// Of 8 bits, read where it lies.
    Shared(Arc<dyn Shared>),
}

/// `planes`, whose rows lie one after another, each of the width and height `sizes` gives.
pub(crate) fn rows<T>(planes: [&[T]; 3], sizes: [(usize, usize); 3]) -> [Rows<'_, T>; 3] {
    let mut sizes = sizes.into_iter();
    planes.map(|plane| (plane, sizes.next().unwrap_or_default().0))
}

/// `planes` made of the samples of `from`.
fn fill<T: Sample>(planes: &mut [Vec<T>; 3], from: [&[u16]; 3]) -> Result<(), Error> {
    for (plane, from) in planes.iter_mut().zip(from) {
        plane.clear();
        plane.extend(from.iter().map(|&s| T::of(s)));
        // A sample past the depth sets a bit that none within it has.
        if from.iter().fold(0, |all, &s| all | s) > crate::lean::sample::most::<T>() {
            return Err(INVALID);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::Planes;

    #[test]
    fn samples_past_the_depth_are_refused_in_any_plane() {
        for (depth, most) in [(8, 255u16), (10, 1023)] {
            let mut planes = Planes::new(depth);
            let fine = [vec![most; 40], vec![0; 9], vec![7; 9]];
            let from = fine.each_ref().map(Vec::as_slice);
            planes.fill(from).unwrap();
            assert_eq!((planes.wide(), planes.sizes()), (fine.clone(), [40, 9, 9]));
            for plane in 0..3 {
                let mut over = fine.clone();
                over[plane][5] = most + 1;
                assert!(planes.fill(over.each_ref().map(Vec::as_slice)).is_err());
            }
        }
    }
}
