use super::*;

fn db(x: f32) -> f32 {
    10.0 * x.log10()
}

#[test]
fn a_tone_masks_far_less_than_noise() {
    // 44.1 kHz: band 20 is lines 132 to 144.
    let m = model(4);
    let (mut energy, mut allowed) = ([0.0f32; MAX_BANDS], [0.0f32; MAX_BANDS]);
    let mut lines = [0.0f32; 1024];
    lines[137] = 1.0;
    m.long.thresholds(&lines, &mut energy, &mut allowed);
    let tone = db(energy[20]) - db(allowed[20]);
    for (l, v) in lines.iter_mut().enumerate() {
        *v = if (132..144).contains(&l) {
            0.3 * if l % 2 == 0 { 1.0 } else { -0.8 }
        } else {
            0.0
        };
    }
    m.long.thresholds(&lines, &mut energy, &mut allowed);
    let noise = db(energy[20]) - db(allowed[20]);
    assert!(tone > noise + 10.0, "{tone} {noise}");
    assert!(noise > 3.0, "{noise}");
    // Masking reaches further up than down.
    assert!(allowed[24] > allowed[16]);
}

#[test]
fn silence_gets_the_threshold_in_quiet() {
    for index in 0..13 {
        let m = model(index);
        let bands = m.long.ranges.len();
        let (mut energy, mut allowed) = ([0.0f32; MAX_BANDS], [0.0f32; MAX_BANDS]);
        m.long.thresholds(&[0.0; 1024], &mut energy, &mut allowed);
        assert!(allowed[..bands].iter().all(|&a| a > 0.0), "{index}");
        let least = allowed[..bands].iter().copied().fold(f32::MAX, f32::min);
        assert!(least < allowed[0] && least < allowed[bands - 1], "{index}");
    }
}

#[test]
fn every_rate_has_its_bands() {
    for index in 0..13 {
        let m = model(index);
        assert_eq!(m.long.ranges.last().unwrap().1, 1024);
        assert_eq!(m.short.ranges.last().unwrap().1, 128);
        assert!(m.long.ranges.len() <= MAX_BANDS && m.short.ranges.len() <= 16);
    }
}

#[test]
fn a_tones_offset_is_the_same_low_and_high() {
    // 44.1 kHz: band 20 is lines 132 to 144 (about 3 kHz), band 39 lines 640 to 672 (14 kHz):
    // a tone in each, alone, keeps the same offset below its energy but for each band's spread
    // and weight.
    let m = model(4);
    let offset = |line: usize, band: usize| {
        let (mut energy, mut allowed) = ([0.0f32; MAX_BANDS], [0.0f32; MAX_BANDS]);
        let mut lines = [0.0f32; 1024];
        lines[line] = 1.0;
        m.long.thresholds(&lines, &mut energy, &mut allowed);
        let row = &m.long.spread[band];
        db(energy[band]) - db(allowed[band]) + db(row[band] * m.long.weight[band])
    };
    let (low, high) = (offset(137, 20), offset(655, 39));
    assert!((low - TONE_OFFSET as f32).abs() < 0.1, "{low}");
    assert!((high - TONE_OFFSET as f32).abs() < 0.1, "{high}");
}

#[test]
fn quiet_highs_above_12_khz_are_heard() {
    // A sine of -70 dBFS from 12 to 18 kHz alone: the threshold in quiet, held from 12 kHz at
    // 21 dB SPL (-75 dBFS), lets it be coded. Risen to 66 dB SPL by 16 kHz, it left such bands
    // out.
    let m = model(3);
    for hz in [12_500.0f64, 14_000.0, 15_500.0, 18_000.0] {
        let mut lines = [0.0f32; 1024];
        let line = (hz / 24_000.0 * 1024.0) as usize;
        lines[line] = 10f32.powf(-70.0 / 20.0);
        let (mut energy, mut allowed) = ([0.0f32; MAX_BANDS], [0.0f32; MAX_BANDS]);
        m.long.thresholds(&lines, &mut energy, &mut allowed);
        let b = m
            .long
            .ranges
            .iter()
            .position(|r| r.0 <= line && line < r.1)
            .unwrap();
        assert!(allowed[b] < energy[b], "{hz}: {} {}", allowed[b], energy[b]);
    }
}
