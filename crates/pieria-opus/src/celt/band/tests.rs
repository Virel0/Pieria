use super::*;

#[test]
fn haar_twice_is_the_identity() {
    let original: Vec<f32> = (0..16).map(|i| i as f32 - 3.5).collect();
    let mut x = original.clone();
    haar(&mut x, 8, 2);
    haar(&mut x, 8, 2);
    for (a, b) in x.iter().zip(&original) {
        assert!((a - b).abs() < 1e-5);
    }
}

#[test]
fn interleaving_undoes_deinterleaving() {
    for hadamard in [false, true] {
        for stride in [2, 4, 8, 16] {
            let original: Vec<f32> = (0..3 * stride).map(|i| i as f32).collect();
            let mut x = original.clone();
            deinterleave(&mut x, 3, stride, hadamard);
            if !hadamard {
                // Block i's samples, one after another.
                assert_eq!(x[..3], [0.0, stride as f32, 2.0 * stride as f32]);
            }
            interleave(&mut x, 3, stride, hadamard);
            assert_eq!(x, original);
        }
    }
}

#[test]
fn the_noise_generator_is_celts() {
    assert_eq!(lcg(0), 1_013_904_223);
    assert_eq!(lcg(1), 1_015_568_748);
}

#[test]
fn stereo_merge_gives_left_and_right() {
    // A mid of [1, 0] and no side: both channels are the mid, scaled to unit norm.
    let mut x = [1.0, 0.0];
    let mut y = [0.0, 0.0];
    stereo_merge(&mut x, &mut y, 1.0);
    assert!((x[0] - 1.0).abs() < 1e-6 && (y[0] - 1.0).abs() < 1e-6);
}
