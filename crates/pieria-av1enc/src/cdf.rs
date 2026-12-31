//! The CDFs a tile codes with (8.3.2), from the defaults of section 10.3 that
//! `init_non_coeff_cdfs` and `init_coeff_cdfs` copy: only those of the syntax elements frames
//! without screen content tools, segmentation, delta quantizers, compound prediction, switchable filters or motion modes code, in square blocks whose intra
//! blocks are at most 32 × 32 (so chroma from luma is always allowed).

mod coeff0;
mod coeff1;
mod coeff2;
mod coeff3;
mod defaults;
mod inter;

use pieria_av1_tables::cdf_inter;
use pieria_core::Error;

pub(crate) use defaults::{RESTORATION_TYPE, USE_SGRPROJ, USE_WIENER};

/// The coefficient CDFs of one quantizer context, each flattened in the order of its
/// dimensions in 10.3 (without the quantizer context, which picks the whole set).
#[derive(Debug, Clone)]
pub(crate) struct CoeffDefaults {
    /// `TxbSkipCdf[ TX_SIZES ][ TXB_SKIP_CONTEXTS ][ 3 ]`.
    pub(crate) txb_skip: [u16; 195],
    /// `EobPt16Cdf[ PLANE_TYPES ][ 2 ][ 6 ]`.
    pub(crate) eob_pt_16: [u16; 24],
    /// `EobPt64Cdf[ PLANE_TYPES ][ 2 ][ 8 ]`.
    pub(crate) eob_pt_64: [u16; 32],
    /// `EobPt256Cdf[ PLANE_TYPES ][ 2 ][ 10 ]`.
    pub(crate) eob_pt_256: [u16; 40],
    /// `EobPt1024Cdf[ PLANE_TYPES ][ 12 ]`.
    pub(crate) eob_pt_1024: [u16; 24],
    /// `EobExtraCdf[ TX_SIZES ][ PLANE_TYPES ][ EOB_COEF_CONTEXTS ][ 3 ]`.
    pub(crate) eob_extra: [u16; 270],
    /// `DcSignCdf[ PLANE_TYPES ][ DC_SIGN_CONTEXTS ][ 3 ]`.
    pub(crate) dc_sign: [u16; 18],
    /// `CoeffBaseEobCdf[ TX_SIZES ][ PLANE_TYPES ][ SIG_COEF_CONTEXTS_EOB ][ 4 ]`.
    pub(crate) coeff_base_eob: [u16; 160],
    /// `CoeffBaseCdf[ TX_SIZES ][ PLANE_TYPES ][ SIG_COEF_CONTEXTS ][ 5 ]`.
    pub(crate) coeff_base: [u16; 2100],
    /// `CoeffBrCdf[ TX_SIZES ][ PLANE_TYPES ][ LEVEL_CONTEXTS ][ BR_CDF_SIZE + 1 ]`.
    pub(crate) coeff_br: [u16; 1050],
}

/// The CDFs of one tile, adapted as it is coded.
#[derive(Debug, Clone)]
pub(crate) struct Cdfs {
    /// `IntraFrameYModeCdf[ 5 ][ 5 ][ 14 ]`.
    pub(crate) y_mode: [u16; 350],
    /// `UVModeCflAllowedCdf[ 13 ][ 15 ]`.
    pub(crate) uv_mode_cfl: [u16; 195],
    /// `AngleDeltaCdf[ 8 ][ 8 ]`.
    pub(crate) angle_delta: [u16; 64],
    /// `PartitionW8Cdf[ 4 ][ 5 ]`.
    pub(crate) partition_8: [u16; 20],
    /// `PartitionW16Cdf[ 4 ][ 11 ]`.
    pub(crate) partition_16: [u16; 44],
    /// `PartitionW32Cdf[ 4 ][ 11 ]`.
    pub(crate) partition_32: [u16; 44],
    /// `PartitionW64Cdf[ 4 ][ 11 ]`.
    pub(crate) partition_64: [u16; 44],
    /// `SkipCdf[ 3 ][ 3 ]`.
    pub(crate) skip: [u16; 9],
    /// `IntraTxTypeSet1Cdf[ 2 ][ 13 ][ 8 ]`.
    pub(crate) tx_set1: [u16; 208],
    /// `IntraTxTypeSet2Cdf[ 3 ][ 13 ][ 6 ]`.
    pub(crate) tx_set2: [u16; 234],
    /// `UseWienerCdf`.
    pub(crate) use_wiener: [u16; 3],
    /// `UseSgrprojCdf`.
    pub(crate) use_sgrproj: [u16; 3],
    /// `RestorationTypeCdf`.
    pub(crate) restoration_type: [u16; 4],
    /// The coefficient CDFs.
    pub(crate) coeff: CoeffDefaults,
    /// The CDFs inter frames add.
    pub(crate) inter: InterCdfs,
}

/// The CDFs of the syntax elements of inter frames.
#[derive(Debug, Clone)]
pub(crate) struct InterCdfs {
    /// `YModeCdf[ BLOCK_SIZE_GROUPS ][ 14 ]`, for intra blocks outside intra frames.
    pub(crate) y_mode: [u16; 56],
    /// `IsInterCdf[ 4 ][ 3 ]`.
    pub(crate) is_inter: [u16; 12],
    /// `SingleRefCdf[ 3 ][ 6 ][ 3 ]`.
    pub(crate) single_ref: [u16; 54],
    /// `NewMvCdf[ 6 ][ 3 ]`.
    pub(crate) new_mv: [u16; 18],
    /// `ZeroMvCdf[ 2 ][ 3 ]`.
    pub(crate) zero_mv: [u16; 6],
    /// `RefMvCdf[ 6 ][ 3 ]`.
    pub(crate) ref_mv: [u16; 18],
    /// `DrlModeCdf[ 3 ][ 3 ]`.
    pub(crate) drl_mode: [u16; 9],
    /// `CompModeCdf[ 5 ][ 3 ]`.
    pub(crate) comp_mode: [u16; 15],
    /// `CompRefTypeCdf[ 5 ][ 3 ]`.
    pub(crate) comp_ref_type: [u16; 15],
    /// `CompRefCdf[ 3 ][ 3 ][ 3 ]`.
    pub(crate) comp_ref: [u16; 27],
    /// `CompBwdRefCdf[ 3 ][ 2 ][ 3 ]`.
    pub(crate) comp_bwd_ref: [u16; 18],
    /// `SkipModeCdf[ 3 ][ 3 ]`.
    pub(crate) skip_mode: [u16; 9],
    /// `CompoundModeCdf[ 8 ][ 9 ]`.
    pub(crate) compound_mode: [u16; 72],
    /// The motion vector CDFs of `MvCtx` 0 (`MV_INTRABC_CONTEXT`, the other, is for intra
    /// block copy).
    pub(crate) mv: MvCdfs,
    /// `InterTxTypeSet1Cdf[ 2 ][ 17 ]`.
    pub(crate) tx_set1: [u16; 34],
    /// `InterTxTypeSet2Cdf[ 13 ]`.
    pub(crate) tx_set2: [u16; 13],
    /// `InterTxTypeSet3Cdf[ 4 ][ 3 ]`.
    pub(crate) tx_set3: [u16; 12],
}

/// The motion vector CDFs of one `MvCtx`, those of each component (`comp`, 0 for rows)
/// side by side.
#[derive(Debug, Clone)]
pub(crate) struct MvCdfs {
    /// `MvJointCdf[ MvCtx ][ 5 ]`.
    pub(crate) joint: [u16; 5],
    /// `MvClassCdf[ MvCtx ][ comp ][ 12 ]`.
    pub(crate) class: [u16; 24],
    /// `MvClass0BitCdf[ MvCtx ][ comp ][ 3 ]`.
    pub(crate) class0_bit: [u16; 6],
    /// `MvClass0FrCdf[ MvCtx ][ comp ][ mv_class0_bit ][ 5 ]`.
    pub(crate) class0_fr: [u16; 20],
    /// `MvClass0HpCdf[ MvCtx ][ comp ][ 3 ]`.
    pub(crate) class0_hp: [u16; 6],
    /// `MvSignCdf[ MvCtx ][ comp ][ 3 ]`.
    pub(crate) sign: [u16; 6],
    /// `MvBitCdf[ MvCtx ][ comp ][ i ][ 3 ]`.
    pub(crate) bit: [u16; 60],
    /// `MvFrCdf[ MvCtx ][ comp ][ 5 ]`.
    pub(crate) fr: [u16; 10],
    /// `MvHpCdf[ MvCtx ][ comp ][ 3 ]`.
    pub(crate) hp: [u16; 6],
}

/// Two copies of `cdf` side by side: one for each motion vector component.
fn twice<const N: usize, const M: usize>(cdf: &[u16; N]) -> [u16; M] {
    std::array::from_fn(|i| cdf.get(i % N).copied().unwrap_or(0))
}

impl InterCdfs {
    fn new() -> Self {
        Self {
            y_mode: inter::Y_MODE,
            is_inter: inter::IS_INTER,
            single_ref: inter::SINGLE_REF,
            new_mv: inter::NEW_MV,
            zero_mv: inter::ZERO_MV,
            ref_mv: inter::REF_MV,
            drl_mode: inter::DRL_MODE,
            comp_mode: cdf_inter::COMP_MODE,
            comp_ref_type: cdf_inter::COMP_REF_TYPE,
            comp_ref: cdf_inter::COMP_REF,
            comp_bwd_ref: cdf_inter::COMP_BWD_REF,
            skip_mode: cdf_inter::SKIP_MODE,
            compound_mode: cdf_inter::COMPOUND_MODE,
            mv: MvCdfs {
                joint: inter::MV_JOINT,
                class: inter::MV_CLASS,
                class0_bit: twice(&inter::MV_CLASS0_BIT),
                class0_fr: inter::MV_CLASS0_FR,
                class0_hp: twice(&inter::MV_CLASS0_HP),
                sign: twice(&inter::MV_SIGN),
                bit: twice(&inter::MV_BIT),
                fr: inter::MV_FR,
                hp: twice(&inter::MV_HP),
            },
            tx_set1: inter::INTER_TX_TYPE_SET1,
            tx_set2: inter::INTER_TX_TYPE_SET2,
            tx_set3: inter::INTER_TX_TYPE_SET3,
        }
    }
}

impl Cdfs {
    /// The CDFs a frame without a primary reference frame starts each tile with, for its
    /// `base_q_idx` (7.20's `init_non_coeff_cdfs` and `init_coeff_cdfs`).
    pub(crate) fn new(base_q_idx: u8) -> Self {
        let coeff = match base_q_idx {
            0..=20 => coeff0::COEFF_Q0,
            21..=60 => coeff1::COEFF_Q1,
            61..=120 => coeff2::COEFF_Q2,
            _ => coeff3::COEFF_Q3,
        };
        Self {
            y_mode: defaults::INTRA_FRAME_Y_MODE,
            uv_mode_cfl: defaults::UV_MODE_CFL_ALLOWED,
            angle_delta: defaults::ANGLE_DELTA,
            partition_8: defaults::PARTITION_W8,
            partition_16: defaults::PARTITION_W16,
            partition_32: defaults::PARTITION_W32,
            partition_64: defaults::PARTITION_W64,
            skip: defaults::SKIP,
            tx_set1: defaults::INTRA_TX_TYPE_SET1,
            tx_set2: defaults::INTRA_TX_TYPE_SET2,
            use_wiener: USE_WIENER,
            use_sgrproj: USE_SGRPROJ,
            restoration_type: RESTORATION_TYPE,
            coeff,
            inter: InterCdfs::new(),
        }
    }
}

impl Cdfs {
    /// These CDFs as `load_cdfs` gives them to a frame that loads them: every count 0.
    pub(crate) fn loaded(&self) -> Self {
        let mut out = self.clone();
        for (table, len) in out.tables_mut() {
            for cdf in table.chunks_mut(len) {
                if let Some(count) = cdf.last_mut() {
                    *count = 0;
                }
            }
        }
        out
    }

    /// CDFs that hold no odds but, in every entry, its own place in [`Cdfs::flat`]'s order:
    /// what [`crate::ec::tokens::Tokens`] reads to name the CDF a symbol is coded with.
    pub(crate) fn places() -> Self {
        let mut out = Self::new(0);
        let mut place = 0u16;
        for (table, _) in out.tables_mut() {
            for entry in table {
                *entry = place;
                place = place.wrapping_add(1);
            }
        }
        out
    }

    /// Every entry, table after table, in one list.
    pub(crate) fn flat(&self) -> Vec<u16> {
        let mut from = self.clone();
        let mut out = Vec::with_capacity(size_of::<Self>() / size_of::<u16>());
        for (table, _) in from.tables_mut() {
            out.extend_from_slice(table);
        }
        out
    }

    /// The CDFs whose entries `flat` lists as [`Cdfs::flat`] does; none if it has too few.
    pub(crate) fn from_flat(flat: &[u16]) -> Option<Self> {
        let mut out = Self::new(0);
        let mut rest = flat;
        for (table, _) in out.tables_mut() {
            let (entries, after) = rest.split_at_checked(table.len())?;
            table.copy_from_slice(entries);
            rest = after;
        }
        Some(out)
    }

    /// Every table, with the length of each CDF in it.
    fn tables_mut(&mut self) -> [(&mut [u16], usize); 48] {
        let (k, i) = (&mut self.coeff, &mut self.inter);
        let mv = &mut i.mv;
        [
            (&mut self.y_mode[..], 14),
            (&mut self.uv_mode_cfl[..], 15),
            (&mut self.angle_delta[..], 8),
            (&mut self.partition_8[..], 5),
            (&mut self.partition_16[..], 11),
            (&mut self.partition_32[..], 11),
            (&mut self.partition_64[..], 11),
            (&mut self.skip[..], 3),
            (&mut self.tx_set1[..], 8),
            (&mut self.tx_set2[..], 6),
            (&mut self.use_wiener[..], 3),
            (&mut self.use_sgrproj[..], 3),
            (&mut self.restoration_type[..], 4),
            (&mut k.txb_skip[..], 3),
            (&mut k.eob_pt_16[..], 6),
            (&mut k.eob_pt_64[..], 8),
            (&mut k.eob_pt_256[..], 10),
            (&mut k.eob_pt_1024[..], 12),
            (&mut k.eob_extra[..], 3),
            (&mut k.dc_sign[..], 3),
            (&mut k.coeff_base_eob[..], 4),
            (&mut k.coeff_base[..], 5),
            (&mut k.coeff_br[..], 5),
            (&mut i.y_mode[..], 14),
            (&mut i.is_inter[..], 3),
            (&mut i.single_ref[..], 3),
            (&mut i.new_mv[..], 3),
            (&mut i.zero_mv[..], 3),
            (&mut i.ref_mv[..], 3),
            (&mut i.drl_mode[..], 3),
            (&mut i.tx_set1[..], 17),
            (&mut i.tx_set2[..], 13),
            (&mut i.tx_set3[..], 3),
            (&mut mv.joint[..], 5),
            (&mut mv.class[..], 12),
            (&mut mv.class0_bit[..], 3),
            (&mut mv.class0_fr[..], 5),
            (&mut mv.class0_hp[..], 3),
            (&mut mv.sign[..], 3),
            (&mut mv.bit[..], 3),
            (&mut mv.fr[..], 5),
            (&mut mv.hp[..], 3),
            (&mut i.comp_mode[..], 3),
            (&mut i.comp_ref_type[..], 3),
            (&mut i.comp_ref[..], 3),
            (&mut i.comp_bwd_ref[..], 3),
            (&mut i.compound_mode[..], 9),
            (&mut i.skip_mode[..], 3),
        ]
    }
}

/// The CDF at `index` of a flattened table of CDFs `len` entries long each.
pub(crate) fn at(table: &mut [u16], index: usize, len: usize) -> Result<&mut [u16], Error> {
    table
        .get_mut(index * len..(index + 1) * len)
        .ok_or(Error::Invalid {
            at: 0,
            what: "AV1 encoder: a CDF context out of range",
        })
}

#[cfg(test)]
mod tests;
