use super::*;

/// One channel's span: a 1 kHz tone at `level`, with a burst of a 12 kHz tone from `burst` on.
fn span(level: f32, burst: Option<usize>) -> Vec<f32> {
    (0..SPAN)
        .map(|i| {
            let t = i as f32 / 48_000.0;
            let tone = level * (std::f32::consts::TAU * 1000.0 * t).sin();
            let hit = burst.is_some_and(|b| i >= b);
            tone + if hit {
                0.5 * (std::f32::consts::TAU * 12_000.0 * t).sin()
            } else {
                0.0
            }
        })
        .collect()
}

#[test]
fn switches_the_block_whose_new_samples_rise() {
    let detector = Detector::new(48_000);
    // Block b's new samples start at LOOKBACK + 256·(b + 1).
    let burst = LOOKBACK + BLOCK * 4 + 100;
    let (first, second) = (span(0.3, Some(burst)), span(0.3, None));
    let switch = detector.run(&[&first, &second], 2);
    assert_eq!(switch[0], [false, false, false, true, false, false]);
    assert_eq!(switch[1], [false; BLOCKS]);
    assert_eq!(switch[2], [false; BLOCKS]);
}

#[test]
fn quiet_rises_do_not_switch() {
    let detector = Detector::new(44_100);
    let mut pcm: Vec<f32> = span(0.0, Some(LOOKBACK + BLOCK * 2));
    pcm.iter_mut().for_each(|x| *x *= 0.001);
    assert_eq!(detector.run(&[&pcm], 1)[0], [false; BLOCKS]);
}
