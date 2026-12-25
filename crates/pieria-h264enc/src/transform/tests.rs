use super::*;

#[test]
fn a_flat_block_has_only_its_mean() {
    let w = forward_4x4(&[[7; 4]; 4]);
    assert_eq!(w[0], 16 * 7);
    assert!(w[1..].iter().all(|&v| v == 0));
    let w = forward_8x8(&[[-9; 8]; 8]);
    assert_eq!(w[0], 64 * -9);
    assert!(w[1..].iter().all(|&v| v == 0));
}

#[test]
fn each_basis_picture_transforms_to_its_own_coefficient() {
    // A coefficient's picture, as the inverse transform makes it, gives nothing at the other
    // places but what rounding leaves.
    for p in 0..16 {
        let mut d = [0; 16];
        d[p] = 64 * 40;
        let picture = add_4x4(&d, &[[128; 4]; 4]).map(|r| r.map(|s| i16::from(s) - 128));
        let w = forward_4x4(&picture);
        let most = w.iter().map(|v| v.abs()).max().unwrap();
        assert_eq!(w[p].abs(), most);
        assert!(
            w.iter()
                .enumerate()
                .all(|(i, v)| i == p || v.abs() * 20 < most)
        );
    }
    for p in 0..64 {
        let mut d = [0; 64];
        d[p] = 64 * 40;
        let picture = add_8x8(&d, &[[128; 8]; 8]).map(|r| r.map(|s| i16::from(s) - 128));
        let w = forward_8x8(&picture);
        let most = w.iter().map(|v| v.abs()).max().unwrap();
        assert_eq!(w[p].abs(), most);
        assert!(
            w.iter()
                .enumerate()
                .all(|(i, v)| i == p || v.abs() * 20 < most)
        );
    }
}

#[test]
fn the_dc_transforms_undo_themselves() {
    let c: [i32; 16] = std::array::from_fn(|i| (i * i * 7 % 31) as i32 - 15);
    assert_eq!(hadamard_4x4(&hadamard_4x4(&c)), c.map(|v| 16 * v));
    let c = [3, -8, 100, 41];
    assert_eq!(hadamard_2x2(hadamard_2x2(c)), c.map(|v| 4 * v));
}

#[test]
fn full_scale_residuals_stay_within_16_bits() {
    // The largest value each output can take, from a residual of 255 of its vector's signs.
    for p in 0..64 {
        let mut d = [0; 64];
        d[p] = 1 << 20;
        let signs =
            add_8x8(&d, &[[128; 8]; 8]).map(|r| r.map(|s| if s >= 128 { 255 } else { -255 }));
        let w = forward_8x8(&signs);
        let wide = signs.map(|r| r.map(i32::from));
        let mean: i32 = wide.iter().flatten().sum();
        assert_eq!(i32::from(w[0]), mean);
        // The sums of the magnitudes in a vector: 8, 7.75 and 6. Shifts lose a little.
        let sum = |i: usize| [32, 31, 24, 31][i % 4];
        let exact = 255 * sum(p / 8) * sum(p % 8) / 16;
        assert!((i32::from(w[p]) - exact).abs() < 60, "place {p}: {}", w[p]);
    }
}
