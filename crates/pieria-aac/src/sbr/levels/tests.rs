use super::*;
use crate::sbr::{BandSettings, Bands, Grid, Header};

fn setup(three_db: bool) -> Setup {
    let bands = BandSettings {
        start: 8,
        stop: 8,
        crossover: 0,
        frequency_scale: 2,
        alter_scale: true,
        noise_bands: 1,
    };
    Setup {
        header: Header {
            three_db,
            bands,
            adjust: crate::sbr::AdjustSettings::default(),
        },
        bands: Bands::new(6, &bands).unwrap(),
    }
}

/// A step across time from a low-resolution envelope starts from the low band holding the
/// high band; from a high-resolution one, from the high band at the low band's lower edge.
#[test]
fn steps_across_resolutions() {
    let s = setup(true);
    let (high, low) = (s.bands.high(), s.bands.low());
    let mut first = Channel {
        grid: Grid {
            envelopes: 1,
            ..Grid::default()
        },
        ..Channel::default()
    };
    for (b, v) in first.envelopes[0]
        .iter_mut()
        .enumerate()
        .take(low.len() - 1)
    {
        *v = if b == 0 { 10 } else { 1 };
    }
    let mut previous = Previous::default();
    let low_values = previous.decode(&first, &s.bands).envelopes[0];
    let mut second = Channel {
        grid: Grid {
            envelopes: 1,
            high_resolution: [true; MAX_ENVELOPES],
            ..Grid::default()
        },
        ..Channel::default()
    };
    second.envelope_time[0] = true;
    let high_values = previous.decode(&second, &s.bands).envelopes[0];
    for (b, w) in high.windows(2).enumerate() {
        let l = low
            .windows(2)
            .position(|x| x[0] <= w[0] && w[0] < x[1])
            .unwrap();
        assert_eq!(high_values[b], low_values[l]);
    }
}

/// A coupled pair's channels share twice the level, 2^pan apart.
#[test]
fn coupled_shares() {
    let s = setup(true);
    let mut channel = Channel::default();
    channel.grid.envelopes = 2;
    let (mut first, mut second) = (Values::default(), Values::default());
    first.envelopes[0][0] = 20;
    second.envelopes[0][0] = 7;
    first.noise[0][0] = 6;
    second.noise[0][0] = 6;
    let left = coupled(&first, &second, 0, &channel, &s);
    let right = coupled(&first, &second, 1, &channel, &s);
    let e = envelope_energy(20, true);
    assert!((left.energies[0][0] - 2.0 * e * 0.8).abs() < 1e-12);
    assert!((right.energies[0][0] - 2.0 * e * 0.2).abs() < 1e-12);
    assert_eq!(left.ratios[0][0], right.ratios[0][0]);
    assert_eq!(left.ratios[0][0], noise_ratio(6));
}

/// A coupled pair's level overflows as a single channel's does, at twice the energy before
/// the balance shares it: at 1.5 dB a level of 118 passes and 119 overflows, at 3 dB 59 passes
/// and 60 overflows, as ffmpeg's output showed. An overflowing level takes the energy floor,
/// shared out by the balance (here the centre, half each).
#[test]
fn coupled_overflow() {
    let mut channel = Channel::default();
    channel.grid.envelopes = 2;
    for (three_db, fits, overflows) in [(false, 118, 119), (true, 59, 60), (true, 127, 127)] {
        let s = setup(three_db);
        let (mut first, mut second) = (Values::default(), Values::default());
        second.envelopes[0][0] = if three_db { 6 } else { 12 };
        first.envelopes[0][0] = fits;
        if fits != overflows {
            assert!(coupled(&first, &second, 0, &channel, &s).energies[0][0] > 1.0);
        }
        first.envelopes[0][0] = overflows;
        for c in 0..2 {
            let e = coupled(&first, &second, c, &channel, &s).energies[0][0];
            assert!(
                (e - 0.5 * SBR_ENERGY_FLOOR).abs() < 1e-6 * SBR_ENERGY_FLOOR,
                "{e}"
            );
        }
    }
    // A single channel's at 121 and 61.
    let one = Channel::default();
    let mut values = Values::default();
    values.envelopes[0][0] = 61;
    assert_eq!(
        own(&values, &one, &setup(true)).energies[0][0],
        SBR_ENERGY_FLOOR
    );
}
