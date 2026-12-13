use super::*;

#[test]
fn intra_16x16_types_carry_mode_and_pattern() {
    assert_eq!(intra(1), Some(MbType::I16x16 { mode: 0, cbp: 0 }));
    assert_eq!(intra(12), Some(MbType::I16x16 { mode: 3, cbp: 0x20 }));
    assert_eq!(intra(13), Some(MbType::I16x16 { mode: 0, cbp: 0x0F }));
    assert_eq!(intra(24), Some(MbType::I16x16 { mode: 3, cbp: 0x2F }));
    assert_eq!(intra(25), Some(MbType::Pcm));
    assert_eq!(intra(26), None);
}

#[test]
fn p_and_b_types() {
    assert_eq!(p(4), Some(MbType::P8x8 { ref0: true }));
    assert_eq!(p(5), Some(MbType::INxN));
    assert_eq!(p(31), None);
    assert_eq!(
        b(11),
        Some(MbType::Inter {
            shape: Shape::Columns,
            pred: [L1, L0]
        })
    );
    assert_eq!(
        b(20),
        Some(MbType::Inter {
            shape: Shape::Rows,
            pred: [BI, BI]
        })
    );
    assert_eq!(b(22), Some(MbType::B8x8));
    assert_eq!(b(48), Some(MbType::Pcm));
    assert_eq!(b(49), None);
}

#[test]
fn sub_types() {
    assert_eq!(b_sub(0).map(SubType::direct), Some(true));
    assert_eq!(
        b_sub(12),
        Some(SubType {
            shape: SubShape::Quarters,
            pred: BI
        })
    );
    assert_eq!(
        p_sub(3),
        Some(SubType {
            shape: SubShape::Quarters,
            pred: L0
        })
    );
    assert_eq!(p_sub(4), None);
    assert_eq!(SubShape::Columns.parts().len(), 2);
}
