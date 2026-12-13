use super::*;

#[test]
fn nv12_and_p010_come_apart_into_planes() {
    // 3×2: luma 6 samples, chroma 2×1 pairs.
    let nv12 = [1, 2, 3, 4, 5, 6, 10, 20, 11, 21];
    let frame = Frame {
        size: [3, 2],
        data: &nv12,
        order: 0,
        tag: None,
    };
    let p = View::Gpu(&frame).planes();
    assert_eq!(p.luma, [1, 2, 3, 4, 5, 6]);
    assert_eq!(
        (p.cb, p.cr, p.chroma_size),
        (vec![10, 11], vec![20, 21], (2, 1))
    );
    let p010: Vec<u8> = nv12
        .iter()
        .flat_map(|&v| (u16::from(v) << 8 | 0x7F).to_le_bytes())
        .collect();
    let frame = Frame {
        size: [3, 2],
        data: &p010,
        order: 0,
        tag: None,
    };
    let wide = View::Gpu(&frame).planes();
    assert_eq!(wide.luma, [1, 2, 3, 4, 5, 6]);
    assert_eq!(wide.cr, [20, 21]);
    assert_eq!(narrow(&[0xC0, 0xFF]), [255]);
    assert_eq!(narrow(&[0x80, 0x01]), [2]);
}
