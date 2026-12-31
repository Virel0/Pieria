//! The specification's constants and lookup tables the encoder uses: the large ones copied
//! from its text by `tables/extract.py` ([`scans`], [`quant`], [`spec`]), and a few short ones
//! of names rather than numbers written out here from section 10.

mod quant;
mod scans;
mod spec;

pub(crate) use spec::{
    CDEF_DIRECTIONS, CDEF_DIV_TABLE, CDEF_PRI_TAPS, CDEF_SEC_TAPS, CDEF_UV_DIR,
    COEFF_BASE_CTX_OFFSET, COS128, DR_INTRA_DERIVATIVE, INTRA_MODE_CONTEXT, MAG_REF_OFFSET,
    MODE_TO_ANGLE, SGR_PARAMS, SGRPROJ_XQD_MAX, SGRPROJ_XQD_MID, SGRPROJ_XQD_MIN,
    SIG_REF_DIFF_OFFSET, SIZE_GROUP, SM_WEIGHTS_4, SM_WEIGHTS_8, SM_WEIGHTS_16, SM_WEIGHTS_32,
    SUBPEL_FILTERS, TRANSFORM_ROW_SHIFT, WIENER_TAPS_K, WIENER_TAPS_MAX, WIENER_TAPS_MID,
    WIENER_TAPS_MIN,
};

use crate::frame::Block;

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
    /// `FLIPADST_DCT`.
    pub(crate) const FLIPADST_DCT: u8 = 4;
    /// `DCT_FLIPADST`.
    pub(crate) const DCT_FLIPADST: u8 = 5;
    /// `FLIPADST_FLIPADST`.
    pub(crate) const FLIPADST_FLIPADST: u8 = 6;
    /// `ADST_FLIPADST`.
    pub(crate) const ADST_FLIPADST: u8 = 7;
    /// `FLIPADST_ADST`.
    pub(crate) const FLIPADST_ADST: u8 = 8;
    /// `IDTX`.
    pub(crate) const IDTX: u8 = 9;
    /// `V_DCT`.
    pub(crate) const V_DCT: u8 = 10;
    /// `H_DCT`.
    pub(crate) const H_DCT: u8 = 11;
    /// `V_ADST`.
    pub(crate) const V_ADST: u8 = 12;
    /// `H_ADST`.
    pub(crate) const H_ADST: u8 = 13;
    /// `V_FLIPADST`.
    pub(crate) const V_FLIPADST: u8 = 14;
    /// `H_FLIPADST`.
    pub(crate) const H_FLIPADST: u8 = 15;
}

use tx_type::{
    ADST_ADST, ADST_DCT, ADST_FLIPADST, DCT_ADST, DCT_DCT, DCT_FLIPADST, FLIPADST_ADST,
    FLIPADST_DCT, FLIPADST_FLIPADST, H_ADST, H_DCT, H_FLIPADST, IDTX, V_ADST, V_DCT, V_FLIPADST,
};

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

/// `Tx_Type_Inter_Inv_Set1` (5.11.47): the transform type of each `inter_tx_type` of
/// `TX_SET_INTER_1`, which holds all sixteen types. `TX_SET_INTER_2` holds those numbered below
/// 12 (`Tx_Type_In_Set_Inter`), in the order of [`INTER_INV_SET2`].
pub(crate) const INTER_INV_SET1: [u8; 16] = [
    IDTX,
    V_DCT,
    H_DCT,
    V_ADST,
    H_ADST,
    V_FLIPADST,
    H_FLIPADST,
    DCT_DCT,
    ADST_DCT,
    DCT_ADST,
    FLIPADST_DCT,
    DCT_FLIPADST,
    ADST_ADST,
    FLIPADST_FLIPADST,
    ADST_FLIPADST,
    FLIPADST_ADST,
];

/// `Tx_Type_Inter_Inv_Set2` (5.11.47), for `TX_SET_INTER_2`.
pub(crate) const INTER_INV_SET2: [u8; 12] = [
    IDTX,
    V_DCT,
    H_DCT,
    DCT_DCT,
    ADST_DCT,
    DCT_ADST,
    FLIPADST_DCT,
    DCT_FLIPADST,
    ADST_ADST,
    FLIPADST_FLIPADST,
    ADST_FLIPADST,
    FLIPADST_ADST,
];

/// `Tx_Type_Inter_Inv_Set3` (5.11.47), for `TX_SET_INTER_3`.
pub(crate) const INTER_INV_SET3: [u8; 2] = [IDTX, DCT_DCT];

/// `get_tx_set( )` (5.11.48) of an inter block's square transform `4 << tx` wide, with
/// `reduced_tx_set` 0: 0 (`TX_SET_DCTONLY`) for 64 × 64, 3 (`TX_SET_INTER_3`) for 32 × 32,
/// 2 for 16 × 16 and 1 below.
pub(crate) fn inter_set(tx: usize) -> u8 {
    match tx {
        0 | 1 => 1,
        2 => 2,
        3 => 3,
        _ => 0,
    }
}

/// `Tx_Type_In_Set_Inter[ set ][ type ]` (5.11.40).
pub(crate) fn in_inter_set(set: u8, tx: u8) -> bool {
    match set {
        0 => tx == DCT_DCT,
        1 => tx < 16,
        2 => tx < 12,
        _ => INTER_INV_SET3.contains(&tx),
    }
}

/// `compute_tx_type( )` (5.11.40) for the chroma transform `4 << tx` wide of block `b`, whose
/// luma transform has coefficients if `luma_coded`: an intra block's follows its chroma mode;
/// an inter block's is its luma type (`DCT_DCT` when luma has none) where the chroma set
/// holds it.
pub(crate) fn chroma_tx_type(b: &Block, tx: usize, luma_coded: bool) -> u8 {
    if b.inter.is_some() {
        inter_chroma_tx_type(b.tx_type, tx, luma_coded)
    } else {
        let kind = MODE_TO_TXFM
            .get(usize::from(b.uv_mode))
            .copied()
            .unwrap_or(DCT_DCT);
        let set = match tx {
            0 | 1 => 1,
            2 => 2,
            _ => 0,
        };
        if in_intra_set(set, kind) {
            kind
        } else {
            DCT_DCT
        }
    }
}

/// `compute_tx_type( )` (5.11.40) for the chroma transform `4 << tx` wide of an inter block
/// whose luma transform is of type `luma`, with coefficients if `luma_coded`.
pub(crate) fn inter_chroma_tx_type(luma: u8, tx: usize, luma_coded: bool) -> u8 {
    if luma_coded && in_inter_set(inter_set(tx), luma) {
        luma
    } else {
        DCT_DCT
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

/// One more than each coefficient's place in [`scan`], by rows: for the end of a block
/// without going through the scan.
pub(crate) fn places(tx: usize) -> &'static [i32] {
    static PLACES: [std::sync::LazyLock<Vec<i32>>; 4] = [
        std::sync::LazyLock::new(|| placed(0)),
        std::sync::LazyLock::new(|| placed(1)),
        std::sync::LazyLock::new(|| placed(2)),
        std::sync::LazyLock::new(|| placed(3)),
    ];
    PLACES
        .get(tx.min(3))
        .map_or(&[], |places| places.as_slice())
}

/// [`places`], worked out.
fn placed(tx: usize) -> Vec<i32> {
    let order = scan(tx);
    let mut places = vec![0; order.len()];
    for (at, &p) in order.iter().enumerate() {
        if let Some(place) = places.get_mut(usize::from(p)) {
            *place = at as i32 + 1;
        }
    }
    places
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

#[cfg(test)]
mod tests;
