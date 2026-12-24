//! The tables of the AV1 Bitstream & Decoding Process Specification (v1.0.0 with errata 1):
//! the default CDFs, the scan orders, the conversion tables of block and transform sizes, the
//! filters of prediction and of the loop filters, the quantizer steps and matrices, and the
//! noise of film grain. Every number is copied from the specification's text by `extract.py`,
//! which stands beside this file: run the script rather than edit a table by hand.
//!
//! A table of several dimensions is one array, its entries one after another as the
//! specification lists them; each table's comment gives its name and shape there. The
//! quantizer matrices alone are not copied whole: the specification's 100,320 entries derive
//! from 30 symmetric 32x32 matrices and 30 32x16 ones (9.5.2), which are what the script
//! writes, after checking that the derivation gives back every entry;
//! [`quantizer_matrices`] derives them again.

#![forbid(unsafe_code)]

mod cdf_coeff0;
mod cdf_coeff1;
mod cdf_coeff2;
mod cdf_coeff3;
pub mod cdf_inter;
pub mod cdf_intra;
pub mod cdf_palette;
mod contexts;
mod filters;
mod grain;
mod predict;
mod qmatrix;
mod qmatrix0;
mod qmatrix1;
mod qmatrix2;
mod qmatrix3;
mod qmatrix4;
mod quant;
mod scans;
mod sizes;
mod warp;

pub use contexts::*;
pub use filters::*;
pub use grain::*;
pub use predict::*;
pub use qmatrix::{QM_TOTAL_SIZE, quantizer_matrices};
pub use quant::*;
pub use scans::*;
pub use sizes::*;
pub use warp::*;

/// The default CDFs of the coefficients for one quantizer context (9.4): each of
/// `Default_Txb_Skip_Cdf` to `Default_Coeff_Br_Cdf` without its first dimension, its entries
/// one after another.
#[derive(Debug, Clone, Copy)]
pub struct CoeffDefaults {
    /// `[5][13][3]`.
    pub txb_skip: &'static [u16],
    /// `[2][2][6]`.
    pub eob_pt_16: &'static [u16],
    /// `[2][2][7]`.
    pub eob_pt_32: &'static [u16],
    /// `[2][2][8]`.
    pub eob_pt_64: &'static [u16],
    /// `[2][2][9]`.
    pub eob_pt_128: &'static [u16],
    /// `[2][2][10]`.
    pub eob_pt_256: &'static [u16],
    /// `[2][11]`.
    pub eob_pt_512: &'static [u16],
    /// `[2][12]`.
    pub eob_pt_1024: &'static [u16],
    /// `[5][2][9][3]`.
    pub eob_extra: &'static [u16],
    /// `[2][3][3]`.
    pub dc_sign: &'static [u16],
    /// `[5][2][4][4]`.
    pub coeff_base_eob: &'static [u16],
    /// `[5][2][42][5]`.
    pub coeff_base: &'static [u16],
    /// `[5][2][21][5]`.
    pub coeff_br: &'static [u16],
}

/// The coefficient CDF defaults of each quantizer context, as `init_coeff_cdfs` chooses them
/// by `base_q_idx`: up to 20, up to 60, up to 120, above.
pub const COEFF_DEFAULTS: [CoeffDefaults; 4] = [
    cdf_coeff0::COEFF_Q0,
    cdf_coeff1::COEFF_Q1,
    cdf_coeff2::COEFF_Q2,
    cdf_coeff3::COEFF_Q3,
];
