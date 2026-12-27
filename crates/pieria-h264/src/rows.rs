//! How far a picture's decoding has got, a macroblock row at a time: which rows every
//! macroblock of is decoded, which are deblocked, and which are published to the pictures
//! predicting from this one ([`Frame`]).
//!
//! The deblocking filter runs a row behind the decoding: intra prediction reads the samples
//! of the row above as they were before the filter (8.3.1.2), and the filter changes the last
//! lines of every row, so a row is filtered only once the row below it is decoded. Its top
//! edges change the row above's last lines too, so a row is final, and published, once the
//! row below it is filtered. Every thread count runs the filter at the same points, so every
//! thread count gives the same pictures, damaged streams' included. In an MBAFF frame all of
//! this goes by pairs of rows, as its macroblocks come in pairs.

use crate::deblock;
use crate::frame::Frame;
use crate::picture::Current;

/// The rows of the picture being decoded.
#[derive(Debug)]
pub(crate) struct Rows<'f> {
    /// Whether each macroblock is counted as decoded.
    counted: Vec<bool>,
    /// How many macroblocks of each row are decoded.
    per_row: Vec<usize>,
    /// The rows from the top whose every macroblock is decoded.
    decoded: usize,
    /// The rows from the top the deblocking filter has passed.
    filtered: usize,
    /// Where finished rows go as they are finished, when other threads read them.
    frame: Option<&'f Frame>,
}

impl<'f> Rows<'f> {
    /// A picture `pic` with nothing decoded; finished rows are published to `frame` if given.
    pub(crate) fn new(pic: &Current, frame: Option<&'f Frame>) -> Self {
        Self {
            counted: vec![false; pic.mbs.len()],
            per_row: vec![0; pic.mbs_y],
            decoded: 0,
            filtered: 0,
            frame,
        }
    }

    /// Whether macroblock `mb` is decoded already.
    pub(crate) fn taken(&self, mb: usize) -> bool {
        self.counted.get(mb).copied().unwrap_or(true)
    }

    /// Counts macroblock `mb` as decoded, then filters each row whose next row is decoded too,
    /// and publishes the rows that makes final. A macroblock decoded again counts once.
    #[inline]
    pub(crate) fn decoded(&mut self, pic: &mut Current, mb: usize) {
        let Some(c) = self.counted.get_mut(mb) else {
            return;
        };
        if *c {
            return;
        }
        *c = true;
        if let Some(n) = self.per_row.get_mut(pic.column_row(mb).1) {
            *n += 1;
            if *n < pic.mbs_x {
                return;
            }
        }
        self.row_decoded(pic);
    }

    /// What [`Rows::decoded`] does where a row's last macroblock was decoded.
    #[inline(never)]
    fn row_decoded(&mut self, pic: &mut Current) {
        let before = self.decoded;
        while self.per_row.get(self.decoded) == Some(&pic.mbs_x) {
            self.decoded += 1;
        }
        if self.decoded == before {
            return;
        }
        // An MBAFF frame's rows go in pairs, a pair of macroblocks at a time.
        let unit = if pic.mbaff { 2 } else { 1 };
        let ready = (self.decoded / unit * unit).saturating_sub(unit);
        if ready > self.filtered {
            deblock::rows(pic, self.filtered..ready);
            self.filtered = ready;
            if let Some(f) = self.frame {
                let published = self.filtered.saturating_sub(unit);
                pic.planes.hand_on(published);
                f.publish(pic, 0..published);
            }
        }
    }

    /// Ends the picture, its macroblocks all decoded or concealed: filters the rows not yet
    /// filtered and publishes every row.
    pub(crate) fn finish(&mut self, pic: &mut Current) {
        deblock::rows(pic, self.filtered..pic.mbs_y);
        self.filtered = pic.mbs_y;
        if let Some(f) = self.frame {
            pic.planes.hand_on(pic.mbs_y);
            f.publish(pic, 0..pic.mbs_y);
        }
    }
}
