//! RPUs and pictures made for the tests.

#![allow(clippy::unwrap_used, clippy::indexing_slicing, reason = "test helpers")]

use pieria_headers::dolby_vision::rpu::{Coef, Dm, Frame, Piece, Sequence};

use crate::Picture;

/// The denominator most tests use: what the profile 8.1 observation's RPUs send.
pub(crate) const DENOM: u8 = 23;

/// Sequence information with a base layer of `bl` bits, an HDR signal of `hdr` bits and
/// `denom` fractional bits.
pub(crate) fn sequence(bl: u8, hdr: u8, denom: u8) -> Sequence {
    Sequence {
        chroma_resampling_explicit_filter: false,
        coefficient_data_type: 0,
        coefficient_log2_denom: denom,
        vdr_rpu_normalized_idc: 1,
        bl_video_full_range: true,
        bl_bit_depth_minus8: bl - 8,
        el_bit_depth_minus8: bl - 8,
        vdr_bit_depth_minus8: hdr - 8,
        spatial_resampling_filter: false,
        reserved_zero_3bits: 0,
        el_spatial_resampling_filter: false,
        disable_residual: true,
    }
}

/// `x` as a fixed-point coefficient with `denom` fractional bits, rounded.
pub(crate) fn coef(x: f64, denom: u8) -> Coef {
    let one = (1u64 << denom) as f64;
    let fp = (x * one).round() as i128;
    let int = fp.div_euclid(1i128 << denom);
    let frac = fp - (int << denom);
    Coef {
        int: int as i64,
        frac: frac as u64,
    }
}

/// A polynomial piece with these coefficients, lowest order first.
pub(crate) fn poly(coefs: &[f64]) -> Piece {
    Piece::Polynomial {
        order_minus1: (coefs.len() - 2) as u8,
        coefs: coefs.iter().map(|&c| coef(c, DENOM)).collect(),
    }
}

/// A regression piece: a constant and seven coefficients per order.
pub(crate) fn mmr(constant: f64, orders: &[[f64; 7]]) -> Piece {
    Piece::Mmr {
        order_minus1: (orders.len() - 1) as u8,
        constant: coef(constant, DENOM),
        coefs: orders.iter().map(|o| o.map(|c| coef(c, DENOM))).collect(),
    }
}

/// A frame with these pivots (`pred_pivot_value`s) and pieces.
pub(crate) fn frame(pivots: [Vec<u16>; 3], pieces: [Vec<Piece>; 3]) -> Frame {
    Frame {
        vdr_rpu_id: 0,
        mapping_color_space: 0,
        mapping_chroma_format_idc: 0,
        pivots,
        nlq_header: None,
        pieces,
        nlq: None,
    }
}

/// The identity on every component of a 10-bit base layer: one piece from 0 to 1023.
pub(crate) fn identity() -> Frame {
    let one = || vec![poly(&[0.0, 1.0])];
    frame(
        [vec![0, 1023], vec![0, 1023], vec![0, 1023]],
        [one(), one(), one()],
    )
}

/// Display management data with these matrices and offsets.
pub(crate) fn dm(ycc: [i16; 9], offset: [u32; 3], lms: [i16; 9]) -> Dm {
    Dm {
        affected_dm_metadata_id: 0,
        current_dm_metadata_id: 0,
        scene_refresh_flag: 1,
        ycc_to_rgb: ycc,
        ycc_to_rgb_offset: offset,
        rgb_to_lms: lms,
        signal_eotf: 65535,
        signal_eotf_params: [0, 0],
        signal_eotf_param2: 0,
        signal_bit_depth: 12,
        signal_color_space: 2,
        signal_chroma_format: 0,
        signal_full_range_flag: 1,
        source_min_pq: 62,
        source_max_pq: 3079,
        source_diagonal: 42,
        ext_blocks: Vec::new(),
    }
}

/// BT.2020 RGB to LMS, as profile 8.1 RPUs carry it, in 1/16384.
pub(crate) const BT2020_LMS: [i16; 9] = [7222, 8771, 390, 2654, 12430, 1300, 0, 422, 15962];

/// Matrices that leave codes as they are: composed I, P and T are then PQ R'G'B', as the RPU's
/// LMS matrix is BT.2020's own.
pub(crate) fn plain_dm() -> Dm {
    dm([8192, 0, 0, 0, 8192, 0, 0, 0, 8192], [0, 0, 0], BT2020_LMS)
}

/// A 4:2:0 picture of `size` whose planes `f` fills from each sample's place.
pub(crate) fn picture(size: [u32; 2], f: impl Fn(usize, u32, u32) -> u16) -> Picture {
    let [w, h] = size;
    let [cw, ch] = size.map(|s| s.div_ceil(2));
    let plane = |p: usize, w: u32, h: u32| {
        (0..h)
            .flat_map(|y| (0..w).map(move |x| (x, y)))
            .map(|(x, y)| f(p, x, y))
            .collect()
    };
    Picture {
        size,
        planes: [plane(0, w, h), plane(1, cw, ch), plane(2, cw, ch)],
    }
}
