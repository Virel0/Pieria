use super::*;

fn settings(start: u8, stop: u8, frequency_scale: u8, alter_scale: bool) -> BandSettings {
    BandSettings {
        start,
        stop,
        crossover: 0,
        frequency_scale,
        alter_scale,
        noise_bands: 2,
    }
}

/// The header `docs/observations/aac-sbr.md` measured by hand, at a 24000 Hz core.
#[test]
fn the_first_header_measured() {
    let bands = Bands::new(6, &settings(8, 8, 2, true)).unwrap();
    assert_eq!(
        bands.high(),
        [16, 17, 18, 19, 20, 22, 24, 26, 28, 30, 32, 36, 41]
    );
    assert_eq!(bands.low(), [16, 18, 20, 24, 28, 32, 41]);
    assert_eq!(bands.noise(), [16, 20, 28, 41]);
    assert_eq!((bands.first(), bands.end()), (16, 41));
}

/// Stops 14 and 15 are two and three times the start, up to 64.
#[test]
fn stops_14_and_15_multiply_the_start() {
    let two = Bands::new(6, &settings(8, 14, 2, true)).unwrap();
    assert_eq!(two.high(), [16, 17, 18, 19, 20, 22, 24, 26, 28, 30, 32]);
    let three = Bands::new(6, &settings(8, 15, 2, true)).unwrap();
    assert_eq!(three.end(), 48);
    let capped = Bands::new(9, &settings(15, 15, 2, true)).unwrap();
    assert_eq!(capped.end(), 64);
}

/// ffmpeg refuses a range wider than it takes at the core rate, or ending at its start.
#[test]
fn ranges_ffmpeg_refuses_are_refused() {
    // 24000 Hz: start 8 is subband 16, stop 13 would be past 64.
    assert!(Bands::new(6, &settings(8, 13, 2, true)).is_err());
    // 24000 Hz: start 15 (31) and stop 0 (21).
    assert!(Bands::new(6, &settings(15, 0, 2, true)).is_err());
    // 22050 Hz takes 35 subbands, 16000 Hz 48.
    assert!(Bands::new(7, &settings(2, 8, 2, true)).is_ok());
    assert!(Bands::new(8, &settings(1, 12, 2, true)).is_err());
    // 7350 Hz and 64000 Hz were never measured.
    assert!(Bands::new(12, &settings(8, 8, 2, true)).is_err());
    assert!(Bands::new(2, &settings(8, 8, 2, true)).is_err());
}

/// A crossover past the master table's last band leaves nothing, and ffmpeg refuses a range
/// that the crossover starts past subband 32.
#[test]
fn crossovers_ffmpeg_refuses_are_refused() {
    let mut s = settings(8, 0, 2, true);
    s.crossover = 7;
    assert!(Bands::new(6, &s).is_err());
    let mut s = settings(11, 8, 2, true);
    s.crossover = 7;
    assert!(Bands::new(6, &s).is_err());
    s.crossover = 0;
    assert!(Bands::new(6, &s).is_ok());
}

/// Every table in `measured.txt`, which `sbr_freq_measure.py` wrote from what both decoders
/// showed: core rate, start, stop, crossover, frequency scale, alter scale and noise bands,
/// then the high-resolution, low-resolution and noise floor edges.
#[test]
fn every_measured_table() {
    let mut count = 0;
    for line in include_str!("measured.txt").lines() {
        if line.starts_with('#') {
            continue;
        }
        let (head, tables) = line.split_once(':').unwrap();
        let f: Vec<u8> = head.split(' ').map(|v| v.parse().unwrap()).collect();
        let s = BandSettings {
            start: f[1],
            stop: f[2],
            crossover: f[3],
            frequency_scale: f[4],
            alter_scale: f[5] == 1,
            noise_bands: f[6],
        };
        let bands = Bands::new(usize::from(f[0]), &s).unwrap();
        let want: Vec<Vec<u8>> = tables
            .split('|')
            .map(|t| t.split_whitespace().map(|v| v.parse().unwrap()).collect())
            .collect();
        assert_eq!(bands.high(), want[0], "{line}");
        if !want[1].is_empty() {
            assert_eq!(bands.low(), want[1], "{line}");
        }
        if !want[2].is_empty() {
            assert_eq!(bands.noise(), want[2], "{line}");
        }
        count += 1;
    }
    assert!(count > 500, "{count}");
}

/// Every combination of header fields at every core rate index either is refused or gives
/// tables that rise within SBR's 64 subbands, the low-resolution and noise floor tables
/// drawn from the high-resolution one.
#[test]
fn every_header_gives_sound_tables_or_none() {
    let mut taken = 0;
    for rate in 0..16 {
        for start in 0..16 {
            for stop in 0..16 {
                for crossover in 0..8 {
                    for frequency_scale in 0..4 {
                        for alter_scale in [false, true] {
                            for noise_bands in 0..4 {
                                let s = BandSettings {
                                    start,
                                    stop,
                                    crossover,
                                    frequency_scale,
                                    alter_scale,
                                    noise_bands,
                                };
                                let Ok(b) = Bands::new(rate, &s) else {
                                    continue;
                                };
                                taken += 1;
                                let high = b.high();
                                assert!(high.len() >= 2 && high.windows(2).all(|w| w[0] < w[1]));
                                assert!(*high.last().unwrap() <= 64);
                                assert!(b.low().iter().all(|e| high.contains(e)));
                                assert!(b.low().windows(2).all(|w| w[0] < w[1]));
                                assert!(b.noise().iter().all(|e| b.low().contains(e)));
                                assert!(b.noise().windows(2).all(|w| w[0] <= w[1]));
                                assert_eq!(b.noise().last(), high.last());
                            }
                        }
                    }
                }
            }
        }
    }
    assert!(taken > 100_000, "{taken}");
}
