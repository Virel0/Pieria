use super::*;

#[test]
fn multiplies_as_the_reference() {
    // (a * low 16 bits of b) >> 16, with b's sign.
    assert_eq!(smulwb(1 << 16, 3), 3);
    assert_eq!(smulwb(-(1 << 16), 3), -3);
    assert_eq!(smulwb(1 << 20, 0x1_0002), 32);
    assert_eq!(smulbb(0x1_0003, -2), -6);
    assert_eq!(smulww(1 << 16, 1 << 16), 1 << 16);
    assert_eq!(smmul(1 << 30, 8), 2);
}

#[test]
fn rounds_shifts_half_up() {
    assert_eq!(rshift_round(5, 1), 3);
    assert_eq!(rshift_round(-5, 1), -2);
    assert_eq!(rshift_round(0x180, 8), 2);
    assert_eq!(rshift_round64(-0x180, 8), -1);
    assert_eq!(sat16(40_000), i16::MAX);
    assert_eq!(lshift_sat32(1 << 30, 2), i32::MAX >> 2 << 2);
}

#[test]
fn log2lin_and_the_square_root_approximate() {
    for k in 0..30 {
        assert_eq!(log2lin(k << 7), 1 << k);
    }
    assert_eq!(log2lin(-1), 0);
    // Halfway between octaves, within the polynomial's error.
    let mid = log2lin((10 << 7) + 64);
    assert!((mid - 1448).abs() < 8, "{mid}");
    for x in [1, 100, 65_536, 1 << 30] {
        let y = sqrt_approx(x);
        let exact = f64::from(x).sqrt();
        assert!(
            (f64::from(y) - exact).abs() <= exact * 0.02 + 1.0,
            "{x}: {y}"
        );
    }
}

#[test]
fn divides_in_any_q() {
    // The reference's division is an approximation, good to a unit in the last place.
    assert!((div32_var_q(1 << 16, 1 << 16, 16) - (1 << 16)).abs() <= 1);
    assert!((div32_var_q(3 << 16, 2 << 16, 16) - 98_304).abs() <= 1);
    // 1 / 2^16 in Q47 is 2^31, past 32 bits: saturated.
    assert!(inverse32_var_q(1 << 16, 47) > i32::MAX - 16);
    assert!((inverse32_var_q(1 << 20, 47) - (1 << 27)).abs() <= 1);
}

#[test]
fn the_random_generator_is_silks() {
    assert_eq!(rand(0), 907_633_515);
    assert_eq!(rand(1), 907_633_515 + 196_314_165);
}
