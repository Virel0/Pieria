use super::*;

/// Bands at this level up to `edge` Hz and down by `fall` dB each after it, to the floor of 16
/// bits.
fn shaped(level: f64, edge: usize, fall: f64) -> Vec<f64> {
    (0..240)
        .map(|b: usize| (level - fall * b.saturating_sub(edge / BAND) as f64).max(-121.0))
        .collect()
}

#[test]
fn a_steep_end_is_an_edge_and_a_slow_one_isnt() {
    for edge in [14_000, 16_000, 19_000] {
        let Top::Edge(hz) = top(&shaped(-50.0, edge, 15.0)) else {
            panic!("an edge at {edge}");
        };
        assert!(hz.abs_diff(edge as u32) <= 200, "{edge}: {hz}");
    }
    // Falling 40 dB in an octave, as old recordings and gentle filters do.
    assert_eq!(top(&shaped(-50.0, 9000, 0.7)), Top::Fades);
    assert_eq!(top(&shaped(-60.0, 0, 0.1)), Top::Open);
    // Resampling's own end, above where one is looked for.
    assert_eq!(top(&shaped(-50.0, 20_500, 15.0)), Top::Open);
    // Too quiet, or dull long before.
    assert_eq!(top(&shaped(-97.0, 16_000, 15.0)), Top::Dull);
    assert_eq!(top(&shaped(-40.0, 9000, 15.0)), Top::Dull);
}

#[test]
fn something_above_the_edge_undoes_it() {
    let mut bands = shaped(-50.0, 16_000, 15.0);
    bands[210] = -70.0;
    assert_eq!(top(&bands), Top::Fades);
}

#[test]
fn stretches_must_agree_in_more_than_one_passage() {
    let edge = |hz| Top::Edge(hz);
    let judged = |p: &[&[Top]]| judge(&p.iter().map(|p| p.to_vec()).collect::<Vec<_>>());
    let same = [edge(16_000), edge(16_200), edge(15_900)];
    assert_eq!(judged(&[&same, &same[..1]]), Some(Some(16_000)));
    assert_eq!(judged(&[&same]), None, "one passage");
    assert_eq!(judged(&[&same[..1], &same[1..2]]), None, "two stretches");
    assert_eq!(judged(&[&same, &same, &[Top::Dull; 9]]), Some(Some(16_000)));
    assert_eq!(judged(&[&same, &same[..1], &[Top::Fades; 3]]), None);
    // Sound beyond rules it out, a little of it makes it doubtful.
    assert_eq!(judged(&[&same, &[Top::Open; 3]]), Some(None));
    assert_eq!(judged(&[&same, &same, &[Top::Open]]), None);
    // Edges all over are no encoder's.
    let all_over = [edge(14_000), edge(15_500), edge(17_000), edge(18_500)];
    assert_eq!(judged(&[&all_over, &all_over]), None);
    assert_eq!(judged(&[]), None);
}

#[test]
fn levels_are_counted_from_a_full_scale_sine() {
    let sine: Vec<f32> = (0..48_000 * 2)
        .map(|i| (std::f64::consts::TAU * 12_550.0 * f64::from(i) / 48_000.0).sin() as f32)
        .collect();
    let mut power = vec![0.0; POINTS / 2 + 1];
    let transform = Transform::new(POINTS);
    transform.add_power([&sine[..POINTS], &[]], &[1.0; POINTS], &mut power);
    let level = bands(&power, 48_000, (POINTS * POINTS) as f64 / 4.0);
    let top = level.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    assert!(top.abs() < 1.0, "{top}");
    assert!(tops(&[&sine], 32_000).is_empty(), "no room for an edge");
    assert!(tops(&[], 48_000).is_empty());
    assert_eq!(tops(&[&sine, &sine], 48_000).len(), 1);
}
