//! Which pictures a decoder skips where a coded video sequence starts (ITU-T H.265, 8.1.3):
//! those before the stream's first IRAP picture, and the RASL pictures of an IRAP picture whose
//! `NoRaslOutputFlag` is set, as their references came before it. [`super::Dpb`] decides by it,
//! and so can a reader that only sees the pictures' NAL unit headers, such as one finding which
//! picture of a stream is shown first.

use super::NalHeader;

/// Where a stream stands for skipping pictures at its start.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Skipping {
    /// Whether a picture has been begun since the start, the last flush or the last end of
    /// sequence: an IRAP picture with none before it has `NoRaslOutputFlag` set.
    started: bool,
    /// `NoRaslOutputFlag` of the IRAP picture the next pictures are associated with; None
    /// before the first.
    irap_no_rasl_output: Option<bool>,
}

impl Skipping {
    /// A stream's start.
    pub fn new() -> Self {
        Self::default()
    }

    /// `NoRaslOutputFlag` for a picture of `nal`: set for an IDR or BLA picture, and for an IRAP
    /// picture that comes first.
    pub fn no_rasl_output(&self, nal: NalHeader) -> bool {
        nal.is_irap() && (nal.is_idr() || nal.is_bla() || !self.started)
    }

    /// Whether the picture whose slices have the header `nal` is skipped; an IRAP picture's
    /// `NoRaslOutputFlag` is kept for the pictures after it. A picture not skipped is begun
    /// only once [`Skipping::begun`] says so.
    pub fn skips(&mut self, nal: NalHeader) -> bool {
        let no_rasl_output = self.no_rasl_output(nal);
        match self.irap_no_rasl_output {
            _ if nal.is_irap() => {
                self.irap_no_rasl_output = Some(no_rasl_output);
                false
            }
            None => true,
            Some(true) => nal.is_rasl(),
            Some(false) => false,
        }
    }

    /// Notes that a picture has been begun.
    pub fn begun(&mut self) {
        self.started = true;
    }
}

#[cfg(test)]
mod tests;
