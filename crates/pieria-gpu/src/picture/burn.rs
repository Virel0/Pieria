//! Burning bitmaps (rendered subtitles) into processed pictures on the GPU, after the picture
//! shader: [`Bitmap`] is one picture to lay over, [`Overlays`] gives a decoder the bitmaps of
//! each picture it puts out, and [`Atlas`] packs one picture's bitmaps for the composite shader
//! (`shaders/composite.comp`), uploading only those it doesn't hold yet. Nothing here calls
//! Vulkan; `vulkan::compute::burn` runs the shader. [`Burned`] lays them over pictures in the
//! host's memory on the processor instead.
//!
//! A bitmap's colours are display R'G'B' premultiplied by alpha. They are laid "over" the
//! picture in its own Y'CbCr: turned into Y'CbCr with the matrix and range the caller names
//! ([`Coding`]) at the output's depth, with constants worked out here in 64-bit floats as the
//! picture shader's are (docs/decisions/gpu-burn-in.md). On PQ or HLG pictures their white is
//! placed at BT.2408's HDR reference white ([`REFERENCE_WHITE`], `hdr`).

use std::sync::Arc;

use pieria_core::Limits;

use super::{Colour, Layout, Matrix};
use crate::decode::DecodeError;

pub(crate) mod hdr;
mod host;
mod pack;

pub use hdr::REFERENCE_WHITE;
pub(crate) use hdr::Target;
pub use host::Burned;
pub use pack::{Atlas, MAX_BITMAPS, Packed, Upload};

/// Luma samples across and down each tile of the composite shader: one workgroup of 8x8
/// invocations, each a 2x2 block.
pub const TILE: u32 = 16;

/// Words of the host's data for each bitmap, as `composite.comp` reads them.
pub const RECORD_WORDS: usize = 8;

/// How bitmaps' colours turn into Y'CbCr: with which matrix, and into the code values of
/// which range (at the output's depth). An ASS script names them with its `YCbCr Matrix`
/// setting, meant to match the video it was made on; the codes are put out as they come,
/// whatever the output's own matrix and range, as ffmpeg's `subtitles` filter does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Coding {
    /// The matrix.
    pub matrix: Matrix,
    /// Whether the full range of code values rather than the narrow one.
    pub full_range: bool,
}

/// A picture to lay over a processed picture, as a subtitle renderer makes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Bitmap {
    /// Its left edge, in the output picture's luma samples from its left.
    pub x: i32,
    /// Its top edge, in luma samples from the top.
    pub y: i32,
    /// Its width in pixels.
    pub width: u32,
    /// Its height in pixels.
    pub height: u32,
    /// Its pixels, row by row from the top, four bytes each: red, green and blue (display
    /// R'G'B') already multiplied by alpha, then alpha. Bitmaps that share these (the same
    /// `Arc`) are uploaded once, and kept on the GPU for as long as following pictures show
    /// them.
    pub pixels: Arc<[u8]>,
    /// How much of it to show, 0 to 255: below 255 while it fades.
    pub alpha: u8,
}

/// Where a decoder gets the bitmaps to burn into each picture it puts out.
pub trait Overlays {
    /// The bitmaps to lay over the picture put out `index`-th (from 0), which is `size` luma
    /// samples across and down, in the order to lay them: each over those before it.
    fn bitmaps(&mut self, index: u64, size: [u32; 2]) -> Result<Vec<Bitmap>, DecodeError>;

    /// As [`Overlays::bitmaps`], for a picture that came from the unit tagged `tag`, where the
    /// stream's units were tagged (`set_tag`); by default the tag is passed over.
    fn tagged_bitmaps(
        &mut self,
        index: u64,
        tag: Option<u64>,
        size: [u32; 2],
    ) -> Result<Vec<Bitmap>, DecodeError> {
        let _ = tag;
        self.bitmaps(index, size)
    }
}

/// The limits the atlas works within for pictures of `output`: `limits`, raised for large
/// pictures to two whole pictures of bitmaps (8 bytes a pixel), as a subtitle renderer may
/// show one over the whole picture. Sizes are at most [`super::MAX_SIDE`] across and down, so
/// this stays within 2 GiB.
pub(crate) fn limits_for(output: &Layout, limits: &Limits) -> Limits {
    let [w, h] = output.size.map(|s| u64::from(s.min(super::MAX_SIDE)));
    Limits {
        max_allocation: limits.max_allocation.max(w * h * 8),
        ..*limits
    }
}

/// The composite shader's work for pictures of one layout, checked.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Plan {
    pub(crate) output: Layout,
    /// The SPIR-V for the output's depth.
    pub(crate) shader: &'static [u8],
    /// The specialization constants, in `constant_id` order, as 32-bit values.
    pub(crate) constants: Vec<u32>,
}

/// The composite shader's work for the pictures `picture` (the picture shader's plan) puts
/// out, whose bitmaps' colours turn into Y'CbCr as `target` says: for SDR output, as its
/// coding says; for HDR output, placed at [`REFERENCE_WHITE`] in its transfer (`hdr`), then
/// coded with BT.2020's matrix in the output's range. HDR output is refused where the picture
/// shader changes colours: tone mapping or a change of matrix puts out pictures that aren't
/// the stream's PQ or HLG.
pub(crate) fn plan(picture: &super::Plan, target: Target) -> Result<Plan, DecodeError> {
    taken(picture.colour, target)?;
    let output = &picture.output;
    let shader: &'static [u8] = if output.bit_depth > 8 {
        include_bytes!("../../shaders/composite-10.spv")
    } else {
        include_bytes!("../../shaders/composite-8.spv")
    };
    let rows = rows(output, coded_as(output, target));
    Ok(Plan {
        output: *output,
        shader,
        constants: rows
            .into_iter()
            .flatten()
            .map(|f| (f as f32).to_bits())
            .chain(hdr::constants(output, target))
            .collect(),
    })
}

/// Refuses HDR output of pictures whose `colour` changes.
fn taken(colour: Colour, target: Target) -> Result<(), DecodeError> {
    if target.hdr.is_some() && colour != Colour::Keep {
        return Err(DecodeError::Unsupported(
            "subtitles are burned into HDR pictures only where their colours are kept".to_owned(),
        ));
    }
    Ok(())
}

/// How the composite's colours, once placed for the output, turn into its code values: as
/// the coding says for SDR output, with BT.2020's matrix in the output's range for HDR.
pub(crate) fn coded_as(output: &Layout, target: Target) -> Coding {
    match target.hdr {
        None => target.coding,
        Some(_) => Coding {
            matrix: Matrix::Bt2020,
            full_range: output.full_range,
        },
    }
}

/// The code values for R'G'B' from 0 to 1, as rows (luma, Cb, Cr) of the coefficients of R',
/// G' and B' and the code value of zero: BT.709's and BT.2100's quantisation of
/// E'Y = KR R' + KG G' + KB B', E'Cb = (B' - E'Y) / (2 (1 - KB)) and
/// E'Cr = (R' - E'Y) / (2 (1 - KR)) with `coding`'s matrix, at the output's depth n, in
/// `coding`'s range: narrow (luma 219 and chroma 224 steps of 2^(n-8) from 16 and around 128
/// times that) or full (2^n - 1 steps, chroma around 2^(n-1)).
pub(crate) fn rows(output: &Layout, coding: Coding) -> [[f64; 4]; 3] {
    let [kr, kb] = coding.matrix.coefficients();
    let kg = 1.0 - kr - kb;
    let n = i32::from(output.bit_depth);
    let step = 2f64.powi(n - 8);
    let (luma, chroma, black, grey) = if coding.full_range {
        let max = 2f64.powi(n) - 1.0;
        (max, max, 0.0, 2f64.powi(n - 1))
    } else {
        (219.0 * step, 224.0 * step, 16.0 * step, 128.0 * step)
    };
    let cb = chroma / (2.0 * (1.0 - kb));
    let cr = chroma / (2.0 * (1.0 - kr));
    [
        [luma * kr, luma * kg, luma * kb, black],
        [-cb * kr, -cb * kg, cb * (1.0 - kb), grey],
        [cr * (1.0 - kr), -cr * kg, -cr * kb, grey],
    ]
}

#[cfg(test)]
pub(crate) mod reference;
#[cfg(test)]
mod tests;
