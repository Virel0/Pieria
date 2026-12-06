use super::*;

fn db(x: f32) -> f32 {
    10.0 * x.log10()
}

#[test]
fn a_tone_masks_far_less_than_noise() {
    let m = model(0);
    let (mut energy, mut allowed) = ([0.0f32; LONG], [0.0f32; LONG]);
    // One strong line in band 10 (lines 52 to 62 at 44.1 kHz).
    m.long.thresholds(
        |l| if l == 55 { 1.0 } else { 0.0 },
        &mut energy,
        &mut allowed,
    );
    let tone = db(energy[10]) - db(allowed[10]);
    // Flat noise across the band.
    m.long.thresholds(
        |l| if (52..62).contains(&l) { 0.3 } else { 0.0 },
        &mut energy,
        &mut allowed,
    );
    let noise = db(energy[10]) - db(allowed[10]);
    assert!(tone > noise + 10.0, "{tone} {noise}");
    assert!(noise > 3.0, "{noise}");
    // Masking reaches further up than down.
    assert!(allowed[12] > allowed[8]);
}

#[test]
fn silence_gets_the_threshold_in_quiet() {
    let m = model(0);
    let (mut energy, mut allowed) = ([0.0f32; LONG], [0.0f32; LONG]);
    m.long.thresholds(|_| 0.0, &mut energy, &mut allowed);
    assert!(allowed.iter().all(|&a| a > 0.0));
    // Least at a few kHz (band 16, about 4.4 kHz), more at the bottom and the top.
    assert!(allowed[16] < allowed[0] && allowed[16] < allowed[21]);
}
