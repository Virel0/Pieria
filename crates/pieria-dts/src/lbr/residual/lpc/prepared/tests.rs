//! Tests for the prepared coefficients and the drifts' lanes.

use super::*;

/// Code sets from a generator: `n` of them, any code from 0 to 15.
fn random_sets(n: usize, mut state: u32) -> Vec<[u8; ORDER]> {
    (0..n)
        .map(|_| {
            std::array::from_fn(|_| {
                state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                (state >> 28) as u8
            })
        })
        .collect()
}

/// The sets the drift tests measure, every code alone in all eight places, and sets that
/// diverge, then random ones.
fn sets() -> Vec<[u8; ORDER]> {
    let mut sets: Vec<[u8; ORDER]> = (0..16).map(|c| [c; ORDER]).collect();
    sets.push([4, 12, 7, 11, 10, 9, 11, 9]);
    sets.push([0, 0, 0, 0, 15, 15, 15, 15]);
    sets.extend(random_sets(600, 7));
    sets
}

/// Each lane's drift is [`drift`]'s, bit for bit, in either number of lanes and with the lanes
/// full or not: for the coefficients of code sets, which are all stable in exact arithmetic, and
/// for coefficients that diverge, which give infinity.
#[test]
fn drifts_in_lanes_are_drift_bit_for_bit() {
    let mut arrays: Vec<[f64; ORDER]> = sets().iter().map(exact).collect();
    for (i, a) in [2.0, 1.0, -1.5, 1.0 + 1e-3].into_iter().enumerate() {
        let mut raw = [0.0; ORDER];
        raw[0] = a;
        raw[i + 1] = 1.0;
        arrays.insert(5 * i, raw);
    }
    let want: Vec<f64> = arrays.iter().map(drift).collect();
    assert!(want.iter().any(|d| d.is_infinite()));
    assert!(want.iter().any(|&d| d > 1.0 && d.is_finite()));
    assert!(want.contains(&0.0));
    fn check<const L: usize>(arrays: &[[f64; ORDER]], want: &[f64], take: usize) {
        for (chunk, want) in arrays.chunks(take).zip(want.chunks(take)) {
            let mut a = [[0.0f64; ORDER]; L];
            for (lane, set) in a.iter_mut().zip(chunk) {
                *lane = *set;
            }
            let got = drifts(&a);
            for ((g, w), set) in got.iter().zip(want).zip(chunk) {
                assert_eq!(g.to_bits(), w.to_bits(), "{set:?}: {g} against {w}");
            }
        }
    }
    for take in 1..=FEW {
        check::<FEW>(&arrays, &want, take);
    }
    for take in [1, 5, MOST] {
        check::<MOST>(&arrays, &want, take);
    }
}

/// A frame's prepared rows are each set's coefficients and drift as worked out alone, for sets
/// repeated within the frame, for any number of them up to the most a frame holds, and for a set
/// asked for that wasn't prepared.
#[test]
fn prepared_rows_are_each_sets_own() {
    let sets = sets();
    let mut at = 0;
    for n in (0..=MOST).cycle().take(400) {
        let mut frame: Vec<[u8; ORDER]> = sets.iter().cycle().skip(at).take(n).copied().collect();
        at += n;
        if let Some(&first) = frame.first() {
            frame.push(first);
        }
        let prepared = Prepared::of(frame.iter().copied());
        assert!(prepared.len <= MOST);
        for codes in frame.iter().chain([&[3, 3, 13, 13, 8, 8, 1, 1]]) {
            let row = prepared.row(codes);
            assert_eq!(row.fused.map(f32::to_bits), direct(codes).map(f32::to_bits));
            assert_eq!(
                row.plain.map(f32::to_bits),
                direct_plain(codes).map(f32::to_bits)
            );
            assert_eq!(row.exact.map(f64::to_bits), exact(codes).map(f64::to_bits));
            assert_eq!(
                row.drift.to_bits(),
                drift(&exact(codes)).to_bits(),
                "{codes:?}"
            );
        }
    }
}

/// A set repeated in a frame is worked out once.
#[test]
fn repeated_sets_are_prepared_once() {
    let codes = [[8; ORDER], [7; ORDER], [8; ORDER], [7; ORDER], [8; ORDER]];
    assert_eq!(Prepared::of(codes).len, 2);
}
