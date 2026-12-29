//! The pictures the encoders are given, beside those copied into a buffer of theirs.

/// How Cb and Cr lie behind a picture's luma.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Chroma {
    /// In turns, `width` samples a line, as NV12 has them.
    #[default]
    Pairs,
    /// All of Cb, then all of Cr, half as many samples a line, as I420 has them.
    Planes,
}

/// A picture that something else holds as well, such as the decoder that predicts from it, and
/// that stays as it is until all have let go of it.
pub trait Shared: std::fmt::Debug + Send + Sync {
    /// The samples of luma (`plane` 0), Cb (1) or Cr (2) from the picture's first on, and how many
    /// it is from one line to the next.
    fn plane(&self, plane: usize) -> (&[u8], usize);
}
