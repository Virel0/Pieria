//! Slices made up for the macroblock rows a picture handed on ([`crate::jobs`]) lacks, so a GPU's
//! decoder is given one that covers the whole picture: H.262 says nothing of what a decoder does
//! with the rest (7.6.3.9), and a driver may leave there what its surface held before. They hold
//! what [`crate::conceal`] puts there: the same place in a reference frame, or mid-grey.

use std::ops::Range;

use crate::headers::{Coding, PictureType, Structure};
use crate::tables::{ADDRESS, MB_ESCAPE};

/// What a made-up macroblock shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Shows {
    /// The same place in the forward reference frame.
    Forward,
    /// The same place in the backward one.
    Backward,
    /// Mid-grey.
    Grey,
}

/// Bits written most significant first.
#[derive(Default)]
struct Writer {
    data: Vec<u8>,
    free: u32,
}

impl Writer {
    /// Writes a code as Annex B prints it.
    fn code(&mut self, code: &str) {
        for bit in code.bytes().filter(|&b| b != b' ') {
            if self.free == 0 {
                self.data.push(0);
                self.free = 8;
            }
            self.free -= 1;
            if let Some(last) = self.data.last_mut() {
                *last |= u8::from(bit == b'1') << self.free;
            }
        }
    }

    /// Writes `macroblock_address_increment` and the escapes before it (Table B.1).
    fn increment(&mut self, by: usize) {
        let of = |value| ADDRESS.iter().find(|(_, v)| usize::from(*v) == value);
        // An escape is 33, and an increment 1 to 33.
        for _ in 0..by.saturating_sub(1) / 33 {
            self.code(of(usize::from(MB_ESCAPE)).map_or("", |(code, _)| code));
        }
        self.code(of(by.saturating_sub(1) % 33 + 1).map_or("", |(code, _)| code));
    }
}

/// The bytes after its start code of a slice of the macroblocks of row `row` in `columns`, in a 4:2:0
/// picture of `kind` and `coding`, each showing `shows` (in an I-picture only [`Shows::Grey`]), and how
/// many bits its header takes; `extended_rows` as the picture's.
pub(crate) fn slice_of(
    (kind, coding): (PictureType, &Coding),
    (row, columns): (usize, Range<usize>),
    shows: Shows,
    extended_rows: bool,
) -> (Vec<u8>, u32) {
    let mut w = Writer::default();
    let mut header = 6;
    if extended_rows {
        // slice_vertical_position_extension (6.3.16).
        for bit in (7..10).rev() {
            w.code(if row >> bit & 1 == 1 { "1" } else { "0" });
        }
        header += 3;
    }
    w.code("00001"); // quantiser_scale_code
    w.code("0"); // extra_bit_slice
    for column in columns.clone() {
        w.increment(if column == columns.start {
            column + 1
        } else {
            1
        });
        match shows {
            Shows::Grey => grey(&mut w, kind, coding),
            Shows::Forward | Shows::Backward => still(&mut w, kind, coding, shows),
        }
    }
    (w.data, header)
}

/// [`slice_of`] a row's first `count` macroblocks.
#[cfg(test)]
fn slice(
    picture: (PictureType, &Coding),
    (row, count): (usize, usize),
    shows: Shows,
    extended_rows: bool,
) -> (Vec<u8>, u32) {
    slice_of(picture, (row, 0..count), shows, extended_rows)
}

/// An intra macroblock whose blocks have no coefficient but a DC equal to its predictor's reset
/// value (Table 7-2).
fn grey(w: &mut Writer, kind: PictureType, coding: &Coding) {
    w.code(match kind {
        PictureType::I => "1",
        PictureType::P | PictureType::B => "00011",
    });
    let frame = coding.structure == Structure::Frame;
    if frame && !coding.frame_pred_frame_dct {
        w.code("0"); // dct_type
    }
    if coding.concealment_motion_vectors {
        zero_vector(w, coding.structure);
        w.code("1"); // marker_bit
    }
    let end = if coding.intra_vlc_format {
        "0110"
    } else {
        "10"
    };
    for size_0 in ["100", "100", "100", "100", "00", "00"] {
        w.code(size_0);
        w.code(end);
    }
}

/// A macroblock predicted from the same place in a reference frame, with nothing added.
fn still(w: &mut Writer, kind: PictureType, coding: &Coding, shows: Shows) {
    w.code(match (kind, shows) {
        (PictureType::B, Shows::Backward) => "010",
        (PictureType::B, _) => "0010",
        _ => "001",
    });
    let frame = coding.structure == Structure::Frame;
    if !frame {
        w.code("01"); // field_motion_type: field prediction
    } else if !coding.frame_pred_frame_dct {
        w.code("10"); // frame_motion_type: frame prediction
    }
    zero_vector(w, coding.structure);
}

/// A vector equal to its predictors, zero at a slice's start: from the field of the picture's own
/// parity, in a field picture.
fn zero_vector(w: &mut Writer, structure: Structure) {
    match structure {
        Structure::Frame => {}
        Structure::Top => w.code("0"), // motion_vertical_field_select
        Structure::Bottom => w.code("1"),
    }
    w.code("11"); // motion_code of 0, horizontal and vertical
}

#[cfg(test)]
mod tests;
