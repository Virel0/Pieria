use super::*;
use crate::sbr::BandSettings;

fn bands(rate: usize, start: u8, stop: u8, frequency_scale: u8) -> Bands {
    let s = BandSettings {
        start,
        stop,
        crossover: 0,
        frequency_scale,
        alter_scale: true,
        noise_bands: 2,
    };
    Bands::new(rate, &s).unwrap()
}

fn copies(p: &Patches) -> Vec<(u8, u8, u8)> {
    p.as_slice()
        .iter()
        .map(|c| (c.start, c.end, c.source))
        .collect()
}

/// The header `docs/observations/aac-sbr-qmf.md` read the copies of, at a 24000 Hz core: 16
/// to 29 from 2, 30 to 40 from 4.
#[test]
fn the_first_header_measured() {
    let p = Patches::new(6, &bands(6, 8, 8, 2)).unwrap();
    assert_eq!(copies(&p), [(16, 30, 2), (30, 41, 4)]);
    assert_eq!(p.source(16), Some(2));
    assert_eq!(p.source(40), Some(14));
}

/// A last copy of fewer than three subbands is left out, leaving the top of the range
/// without one: 11 to 19 from 1, and 20 and 21 empty.
#[test]
fn a_short_last_copy_is_left_out() {
    let p = Patches::new(6, &bands(6, 3, 14, 2)).unwrap();
    assert_eq!(copies(&p), [(11, 20, 1)]);
    assert_eq!(p.source(20), None);
}

/// ffmpeg refuses a range of seven copies.
#[test]
fn too_many_copies_are_refused() {
    assert!(Patches::new(8, &bands(8, 0, 9, 3)).is_err());
}

/// After a crossover that leaves no copy room below the master table's start, the copies draw
/// on sources below the range's start: at a 48000 Hz core, frequency scale 0, start 0, stop 1
/// and crossover 4, both decoders copy 1 to 4 into 11 to 14; with stop 0 and crossover 3, 3
/// and 4 into 11 and 12.
#[test]
fn a_crossover_past_the_copies() {
    let s = BandSettings {
        start: 0,
        stop: 1,
        crossover: 4,
        frequency_scale: 0,
        alter_scale: true,
        noise_bands: 0,
    };
    let b = Bands::new(3, &s).unwrap();
    assert_eq!(copies(&Patches::new(3, &b).unwrap()), [(11, 15, 1)]);
    let s = BandSettings {
        start: 0,
        stop: 0,
        crossover: 3,
        frequency_scale: 0,
        alter_scale: true,
        noise_bands: 0,
    };
    let b = Bands::new(3, &s).unwrap();
    let p = Patches::new(3, &b).unwrap();
    assert_eq!((p.source(11), p.source(12)), (Some(3), Some(4)));
}

/// At every core rate and every header the bands rules take, the copies run from the start
/// of the range up, each from sources at or above 1 and below the start of the range,
/// shifted by an even number of subbands.
#[test]
fn every_header_copies_soundly() {
    let mut taken = 0;
    for rate in 0..13 {
        for start in 0..16 {
            for stop in 0..16 {
                for crossover in 0..8 {
                    for frequency_scale in 0..4 {
                        for alter_scale in [false, true] {
                            let s = BandSettings {
                                start,
                                stop,
                                crossover,
                                frequency_scale,
                                alter_scale,
                                noise_bands: 0,
                            };
                            let Ok(b) = Bands::new(rate, &s) else {
                                continue;
                            };
                            let Ok(p) = Patches::new(rate, &b) else {
                                continue;
                            };
                            taken += 1;
                            let k0 = b.master()[0];
                            let mut at = b.first();
                            for c in p.as_slice() {
                                assert_eq!(
                                    c.start,
                                    at,
                                    "{rate} {s:?} {:?} {:?}",
                                    b.master(),
                                    p.as_slice()
                                );
                                assert!(c.end > c.start && c.end <= b.end());
                                assert!(c.source >= 1);
                                assert!(c.source + (c.end - c.start) <= k0);
                                assert_eq!((c.start - c.source) % 2, 0);
                                at = c.end;
                            }
                        }
                    }
                }
            }
        }
    }
    assert!(taken > 10_000, "{taken}");
}

/// Every set of copies in `measured.txt`, AudioToolbox's as `sbr_patch_measure.py` read
/// them; subbands no copy names were read empty.
#[test]
fn every_measured_set_of_copies() {
    let mut count = 0;
    for line in include_str!("measured.txt").lines() {
        if line.starts_with('#') {
            continue;
        }
        let (head, list) = line.split_once(':').unwrap();
        let f: Vec<u8> = head.split(' ').map(|v| v.parse().unwrap()).collect();
        let s = BandSettings {
            start: f[1],
            stop: f[2],
            crossover: f[3],
            frequency_scale: f[4],
            alter_scale: f[5] == 1,
            noise_bands: 0,
        };
        let rate = usize::from(f[0]);
        let b = Bands::new(rate, &s).unwrap();
        let p = Patches::new(rate, &b).unwrap();
        let mut want = [None; 64];
        for copy in list.split(',') {
            let c: Vec<u8> = copy
                .split_whitespace()
                .map(|v| v.parse().unwrap())
                .collect();
            for t in c[0]..c[1] {
                want[usize::from(t)] = Some(c[2] + t - c[0]);
            }
        }
        for t in b.first()..b.end() {
            assert_eq!(p.source(t), want[usize::from(t)], "{line}: {t}");
        }
        count += 1;
    }
    assert!(count > 1000, "{count}");
}
