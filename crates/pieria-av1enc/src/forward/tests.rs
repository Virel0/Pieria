use super::Forward;
use crate::tables::tx_type;
use crate::transform::inverse_2d;

#[test]
fn forward_then_inverse_gives_the_residual_back() {
    let forward = Forward::new();
    for tx in 0..4 {
        let kinds: &[u8] = if tx == 3 {
            &[tx_type::DCT_DCT]
        } else {
            &[
                tx_type::DCT_DCT,
                tx_type::ADST_DCT,
                tx_type::DCT_ADST,
                tx_type::ADST_ADST,
            ]
        };
        let w = 4usize << tx;
        let residual: Vec<i32> = (0..w * w)
            .map(|i| ((i * 37 + (i / w) * 11) % 97) as i32 - 48)
            .collect();
        for &kind in kinds {
            let mut coefficients = vec![0.0; w * w];
            forward.transform(&residual, tx, kind, &mut coefficients);
            let dequant: Vec<i32> = coefficients.iter().map(|c| c.round() as i32).collect();
            let mut back = vec![0; w * w];
            assert!(inverse_2d(&dequant, tx, kind, 8, &mut back));
            let worst = residual
                .iter()
                .zip(&back)
                .map(|(a, b)| (a - b).abs())
                .max()
                .unwrap();
            assert!(worst <= 1, "tx {tx} kind {kind}: off by {worst}");
        }
    }
}
