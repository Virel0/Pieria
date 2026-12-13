//! Macroblock and sub-macroblock types (ITU-T H.264, tables 7-11 to 7-14 and 7-17, 7-18): what
//! each `mb_type` and `sub_mb_type` value means.

/// How an inter macroblock is split into partitions.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Shape {
    /// One 16x16 partition.
    Whole,
    /// Two 16x8 partitions, top then bottom.
    Rows,
    /// Two 8x16 partitions, left then right.
    Columns,
}

/// Which lists a partition predicts from: bit 0 list 0, bit 1 list 1.
pub(crate) type Pred = u8;
pub(crate) const L0: Pred = 1;
pub(crate) const L1: Pred = 2;
pub(crate) const BI: Pred = 3;

/// What `mb_type` says of a macroblock.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum MbType {
    /// I_NxN: Intra_4x4, or Intra_8x8 when `transform_size_8x8_flag` says so.
    INxN,
    /// I_16x16 with its prediction mode and coded block pattern (chroma in bits 4 and 5).
    I16x16 { mode: u8, cbp: u8 },
    /// I_PCM.
    Pcm,
    /// An inter macroblock of one or two partitions.
    Inter { shape: Shape, pred: [Pred; 2] },
    /// P_8x8, or P_8x8ref0 with every reference index 0.
    P8x8 { ref0: bool },
    /// B_8x8.
    B8x8,
    /// B_Direct_16x16.
    Direct,
}

impl MbType {
    pub(crate) fn intra(self) -> bool {
        matches!(self, Self::INxN | Self::I16x16 { .. } | Self::Pcm)
    }
}

/// An I slice's `mb_type` (table 7-11), also the intra types of P and B slices less 5 or 23.
pub(crate) fn intra(t: u32) -> Option<MbType> {
    Some(match t {
        0 => MbType::INxN,
        1..=24 => {
            let k = (t - 1) as u8;
            let luma = if k >= 12 { 15 } else { 0 };
            MbType::I16x16 {
                mode: k % 4,
                cbp: luma | (((k / 4) % 3) << 4),
            }
        }
        25 => MbType::Pcm,
        _ => return None,
    })
}

/// A P slice's `mb_type` (table 7-13).
pub(crate) fn p(t: u32) -> Option<MbType> {
    let inter = |shape, pred| MbType::Inter { shape, pred };
    Some(match t {
        0 => inter(Shape::Whole, [L0, 0]),
        1 => inter(Shape::Rows, [L0, L0]),
        2 => inter(Shape::Columns, [L0, L0]),
        3 => MbType::P8x8 { ref0: false },
        4 => MbType::P8x8 { ref0: true },
        _ => return intra(t - 5),
    })
}

/// The partitions' lists of B slices' `mb_type`s 4 to 21, in pairs of 16x8 then 8x16.
const B_PAIRS: [[Pred; 2]; 9] = [
    [L0, L0],
    [L1, L1],
    [L0, L1],
    [L1, L0],
    [L0, BI],
    [L1, BI],
    [BI, L0],
    [BI, L1],
    [BI, BI],
];

/// A B slice's `mb_type` (table 7-14).
pub(crate) fn b(t: u32) -> Option<MbType> {
    let inter = |shape, pred| MbType::Inter { shape, pred };
    Some(match t {
        0 => MbType::Direct,
        1 => inter(Shape::Whole, [L0, 0]),
        2 => inter(Shape::Whole, [L1, 0]),
        3 => inter(Shape::Whole, [BI, 0]),
        4..=21 => {
            let k = (t - 4) as usize;
            let shape = if k.is_multiple_of(2) {
                Shape::Rows
            } else {
                Shape::Columns
            };
            inter(shape, B_PAIRS.get(k / 2).copied()?)
        }
        22 => MbType::B8x8,
        _ => return intra(t - 23),
    })
}

/// How a sub-macroblock is split.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SubShape {
    /// One 8x8 partition.
    Whole,
    /// Two 8x4.
    Rows,
    /// Two 4x8.
    Columns,
    /// Four 4x4.
    Quarters,
}

impl SubShape {
    /// The partitions' positions and sizes in the 8x8 block, in 4x4 blocks: (x, y, w, h).
    pub(crate) fn parts(self) -> &'static [(u8, u8, u8, u8)] {
        match self {
            Self::Whole => &[(0, 0, 2, 2)],
            Self::Rows => &[(0, 0, 2, 1), (0, 1, 2, 1)],
            Self::Columns => &[(0, 0, 1, 2), (1, 0, 1, 2)],
            Self::Quarters => &[(0, 0, 1, 1), (1, 0, 1, 1), (0, 1, 1, 1), (1, 1, 1, 1)],
        }
    }
}

/// What `sub_mb_type` says of a sub-macroblock: its split and lists, or direct prediction
/// (`pred` 0).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct SubType {
    pub(crate) shape: SubShape,
    pub(crate) pred: Pred,
}

impl SubType {
    pub(crate) fn direct(self) -> bool {
        self.pred == 0
    }
}

/// A P sub-macroblock's `sub_mb_type` (table 7-17).
pub(crate) fn p_sub(t: u32) -> Option<SubType> {
    let shape = match t {
        0 => SubShape::Whole,
        1 => SubShape::Rows,
        2 => SubShape::Columns,
        3 => SubShape::Quarters,
        _ => return None,
    };
    Some(SubType { shape, pred: L0 })
}

/// A B sub-macroblock's `sub_mb_type` (table 7-18).
pub(crate) fn b_sub(t: u32) -> Option<SubType> {
    let (shape, pred) = match t {
        0 => (SubShape::Whole, 0),
        1 => (SubShape::Whole, L0),
        2 => (SubShape::Whole, L1),
        3 => (SubShape::Whole, BI),
        4 => (SubShape::Rows, L0),
        5 => (SubShape::Columns, L0),
        6 => (SubShape::Rows, L1),
        7 => (SubShape::Columns, L1),
        8 => (SubShape::Rows, BI),
        9 => (SubShape::Columns, BI),
        10 => (SubShape::Quarters, L0),
        11 => (SubShape::Quarters, L1),
        12 => (SubShape::Quarters, BI),
        _ => return None,
    };
    Some(SubType { shape, pred })
}

#[cfg(test)]
mod tests;
