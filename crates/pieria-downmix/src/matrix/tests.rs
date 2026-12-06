use std::f64::consts::FRAC_1_SQRT_2 as HALF;

use super::*;

fn rows(speakers: &[u32], to: Layout, levels: Levels, normalize: bool) -> Vec<Vec<f64>> {
    let w = weights(speakers, to, levels, normalize).unwrap();
    w.chunks(speakers.len())
        .map(|r| r.iter().map(|c| (c * 1e5).round() / 1e5).collect())
        .collect()
}

#[test]
fn stereo_takes_the_centre_and_surrounds_3_db_down() {
    let five_one = [L, R, C, LFE1, LSR, RSR];
    let h = (HALF * 1e5).round() / 1e5;
    assert_eq!(
        rows(&five_one, Layout::Stereo, Levels::DEFAULT, false),
        [[1.0, 0.0, h, 0.0, h, 0.0], [0.0, 1.0, h, 0.0, 0.0, h]]
    );
    // Scaled so a row adds up to 1, as ffmpeg's integer output is.
    let scaled = rows(&five_one, Layout::Stereo, Levels::DEFAULT, true);
    assert_eq!(scaled[0][0], 0.41421);
}

#[test]
fn meletes_levels_split_the_low_frequency_channel() {
    let levels = Levels {
        centre: 1.0,
        surround: 0.707,
        lfe: 0.316,
    };
    let r = rows(&[L, R, C, LFE1, LSS, RSS], Layout::Stereo, levels, true);
    // ffmpeg's: 0.34125, 0.34125, 0.07625, 0.24126 for 5.1.
    assert_eq!(r[0], [0.34125, 0.0, 0.34125, 0.07625, 0.24126, 0.0]);
}

#[test]
fn surround_51_takes_side_pairs_into_the_back() {
    let r = rows(
        &[L, R, C, LFE1, LSR, RSR, LSS, RSS],
        Layout::Surround51,
        Levels::DEFAULT,
        false,
    );
    let h = (HALF * 1e5).round() / 1e5;
    assert_eq!(r[4], [0.0, 0.0, 0.0, 0.0, 1.0, 0.0, h, 0.0]);
    let r = rows(
        &[L, R, C, LFE1, CS, LSS, RSS],
        Layout::Surround51,
        Levels::DEFAULT,
        false,
    );
    assert_eq!(r[4], [0.0, 0.0, 0.0, 0.0, h, 1.0, 0.0]);
}

#[test]
fn refuses_speakers_it_doesnt_place() {
    use pieria_headers::dts_uhd::channel::LH;
    assert!(weights(&[L, R, LH], Layout::Stereo, Levels::DEFAULT, false).is_err());
    assert!(assumed(3).is_none());
}

#[test]
fn the_side_layouts_take_back_pairs_into_the_sides() {
    let h = (HALF * 1e5).round() / 1e5;
    // ffmpeg's fold of 7.1 into E-AC-3's 5.1 (side): the back pair at 3 dB down.
    let r = rows(
        &[L, R, C, LFE1, LSR, RSR, LSS, RSS],
        Layout::Side51,
        Levels::DEFAULT,
        false,
    );
    assert_eq!(r[4], [0.0, 0.0, 0.0, 0.0, h, 0.0, 1.0, 0.0]);
    // 6.1: the back centre into both sides.
    let r = rows(
        &[L, R, C, LFE1, CS, LSS, RSS],
        Layout::Side51,
        Levels::DEFAULT,
        false,
    );
    assert_eq!(r[5], [0.0, 0.0, 0.0, 0.0, h, 0.0, 1.0]);
    // 7.0 into 5.0 (side).
    let r = rows(
        &[L, R, C, LSR, RSR, LSS, RSS],
        Layout::Side50,
        Levels::DEFAULT,
        false,
    );
    assert_eq!(r.len(), 5);
    assert_eq!(r[3], [0.0, 0.0, 0.0, h, 0.0, 1.0, 0.0]);
}
