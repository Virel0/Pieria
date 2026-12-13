//! The specification's constants and lookup tables the encoder uses: the large ones copied
//! from its text by `tables/extract.py` ([`scans`], [`quant`], [`spec`]), and a few short ones
//! of names rather than numbers written out here from section 10.

mod quant;
mod scans;
mod spec;

pub(crate) use spec::{
    COEFF_BASE_CTX_OFFSET, COS128, DR_INTRA_DERIVATIVE, INTRA_MODE_CONTEXT, MAG_REF_OFFSET,
    MODE_TO_ANGLE, SIG_REF_DIFF_OFFSET, SIZE_GROUP, SM_WEIGHTS_4, SM_WEIGHTS_8, SM_WEIGHTS_16,
    SM_WEIGHTS_32, TRANSFORM_ROW_SHIFT,
};

/// The intra prediction modes (6.10.22's `intra_frame_y_mode`), in their coded order.
pub(crate) mod mode {
    /// `DC_PRED`.
    pub(crate) const DC: u8 = 0;
    /// `V_PRED`.
    pub(crate) const V: u8 = 1;
    /// `H_PRED`.
    pub(crate) const H: u8 = 2;
    /// `D67_PRED`, the last directional mode.
    pub(crate) const D67: u8 = 8;
    /// `SMOOTH_PRED`.
    pub(crate) const SMOOTH: u8 = 9;
    /// `SMOOTH_V_PRED`.
    pub(crate) const SMOOTH_V: u8 = 10;
    /// `SMOOTH_H_PRED`.
    pub(crate) const SMOOTH_H: u8 = 11;
    /// `PAETH_PRED`.
    pub(crate) const PAETH: u8 = 12;
    /// How many there are (`INTRA_MODES`).
    pub(crate) const COUNT: u8 = 13;

    /// Whether `mode` is one of the eight directional modes (5.11.44).
    pub(crate) fn directional(mode: u8) -> bool {
        (V..=D67).contains(&mode)
    }
}

/// The transform types (6.10.19), by their numbers.
pub(crate) mod tx_type {
    /// `DCT_DCT`: DCT down the columns and along the rows.
    pub(crate) const DCT_DCT: u8 = 0;
    /// `ADST_DCT`: ADST down the columns, DCT along the rows.
    pub(crate) const ADST_DCT: u8 = 1;
    /// `DCT_ADST`: DCT down the columns, ADST along the rows.
    pub(crate) const DCT_ADST: u8 = 2;
    /// `ADST_ADST`.
    pub(crate) const ADST_ADST: u8 = 3;
    /// `IDTX`.
    pub(crate) const IDTX: u8 = 9;
    /// `V_DCT`.
    pub(crate) const V_DCT: u8 = 10;
    /// `H_DCT`.
    pub(crate) const H_DCT: u8 = 11;
}

use tx_type::{ADST_ADST, ADST_DCT, DCT_ADST, DCT_DCT, H_DCT, IDTX, V_DCT};

/// `Mode_To_Txfm` (5.11.40): the transform type a chroma block of each `UVMode` uses.
pub(crate) const MODE_TO_TXFM: [u8; 14] = [
    DCT_DCT, ADST_DCT, DCT_ADST, DCT_DCT, ADST_ADST, ADST_DCT, DCT_ADST, DCT_ADST, ADST_DCT,
    ADST_ADST, ADST_DCT, DCT_ADST, ADST_ADST, DCT_DCT,
];

/// `Tx_Type_Intra_Inv_Set1` (5.11.47): the transform type of each `intra_tx_type` of
/// `TX_SET_INTRA_1`.
pub(crate) const INTRA_INV_SET1: [u8; 7] =
    [IDTX, DCT_DCT, V_DCT, H_DCT, ADST_ADST, ADST_DCT, DCT_ADST];

/// `Tx_Type_Intra_Inv_Set2` (5.11.47), for `TX_SET_INTRA_2`.
pub(crate) const INTRA_INV_SET2: [u8; 5] = [IDTX, DCT_DCT, ADST_ADST, ADST_DCT, DCT_ADST];

/// `Tx_Type_In_Set_Intra[ set ][ type ]` (5.11.40) for the sets `TX_SET_INTRA_1` (1) and
/// `TX_SET_INTRA_2` (2); set 0 (`TX_SET_DCTONLY`) holds `DCT_DCT` alone.
pub(crate) fn in_intra_set(set: u8, tx: u8) -> bool {
    match set {
        0 => tx == DCT_DCT,
        1 => INTRA_INV_SET1.contains(&tx),
        _ => INTRA_INV_SET2.contains(&tx),
    }
}

/// The default scan (5.11.41) of the square transform `4 << tx` samples wide.
pub(crate) fn scan(tx: usize) -> &'static [u16] {
    match tx {
        0 => &scans::DEFAULT_SCAN_4X4,
        1 => &scans::DEFAULT_SCAN_8X8,
        2 => &scans::DEFAULT_SCAN_16X16,
        _ => &scans::DEFAULT_SCAN_32X32,
    }
}

/// `dc_q( qindex )` (7.12.2) at 8 or 10 bits.
pub(crate) fn dc_q(bit_depth: u8, qindex: u8) -> i32 {
    lookup(&quant::DC_QLOOKUP, bit_depth, qindex)
}

/// `ac_q( qindex )` (7.12.2) at 8 or 10 bits.
pub(crate) fn ac_q(bit_depth: u8, qindex: u8) -> i32 {
    lookup(&quant::AC_QLOOKUP, bit_depth, qindex)
}

fn lookup(table: &[u16; 512], bit_depth: u8, qindex: u8) -> i32 {
    let row = if bit_depth > 8 { 256 } else { 0 };
    i32::from(table.get(row + usize::from(qindex)).copied().unwrap_or(0))
}
