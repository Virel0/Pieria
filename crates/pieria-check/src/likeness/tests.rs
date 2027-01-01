use super::*;

/// Noise that is loud and soft in turns, smoothed a little as speech is.
fn voice(len: usize, mut state: u32) -> Vec<f32> {
    let mut last = 0.0;
    (0..len)
        .map(|i| {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            last = 0.6 * last + 0.4 * (state as i32 as f32 / i32::MAX as f32);
            let loud = (i as f32 / 1100.0).sin().max(0.1);
            last * loud * 0.5
        })
        .collect()
}

fn compared(a: &[f32], b: &[f32]) -> Fit {
    let comparer = Comparer::new();
    comparer.compare(&comparer.voice(a), &comparer.voice(b))
}

fn least(fit: &Fit) -> f32 {
    fit.bits.iter().copied().fold(1.0, f32::min)
}

#[test]
fn a_copy_moved_quieter_and_upside_down_is_alike() {
    let whole = voice(60_000, 3);
    for later in [0usize, 1, 2400, 7000] {
        let b: Vec<f32> = whole[later..later + 48_000]
            .iter()
            .map(|s| s * -0.1)
            .collect();
        let fit = compared(&whole[..48_000], &b);
        assert_eq!(fit.later, later as i64);
        assert!(fit.bits.len() >= 10);
        assert!(least(&fit) > 0.99, "{later}: {}", least(&fit));
    }
}

#[test]
fn a_copy_between_two_samples_is_alike() {
    // Tones up to 3 kHz whose pitch wanders, half a sample apart.
    let at = |t: f64| -> f32 {
        let wander = (t / 1700.0).sin() * 9.0;
        (1..12)
            .map(|k| f64::from(k) * (0.2 * t + wander))
            .map(|x| x.sin() as f32 / 12.0)
            .sum()
    };
    let moved = |by: f64| -> Vec<f32> { (0..48_000).map(|i| at(f64::from(i) + by)).collect() };
    let fit = compared(&moved(0.0), &moved(0.5));
    assert!(least(&fit) > 0.98, "{}", least(&fit));
}

#[test]
fn two_voices_over_one_music_differ_where_they_speak() {
    let music = voice(48_000, 7);
    let over = |seed| -> Vec<f32> {
        let words = voice(48_000, seed);
        // Words in the second half only.
        let word = |i: usize| if i < 24_000 { 0.0 } else { words[i] };
        music.iter().enumerate().map(|(i, m)| m + word(i)).collect()
    };
    let fit = compared(&over(21), &over(22));
    assert_eq!(fit.later, 0);
    let half = fit.bits.len() / 2;
    assert!(fit.bits[..half - 1].iter().all(|&b| b > 0.99));
    let unlike = fit.bits[half + 1..].iter().filter(|&&b| b < 0.8).count();
    assert!(unlike >= 4, "{:?}", fit.bits);
}

#[test]
fn words_beside_silence_are_unlike_and_two_silences_say_nothing() {
    let words = voice(48_000, 9);
    let silence = vec![0.0; 48_000];
    let fit = compared(&words, &silence);
    assert!(!fit.bits.is_empty() && fit.bits.iter().all(|&b| b < 0.01));
    assert!(compared(&silence, &silence).bits.is_empty());
    assert!(compared(&[], &[]).bits.is_empty());
}
