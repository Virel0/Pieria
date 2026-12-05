#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "a test stops at the first surprise"
)]

use super::*;
use crate::bits::PADDING;

fn pack(fields: &[(u32, u32)]) -> Vec<u8> {
    let mut bits = Vec::new();
    for &(value, n) in fields {
        bits.extend((0..n).rev().map(|i| value >> i & 1 == 1));
    }
    bits.resize(bits.len().div_ceil(8) * 8, false);
    let mut bytes: Vec<u8> = bits
        .chunks(8)
        .map(|c| c.iter().fold(0, |b, &v| b << 1 | u8::from(v)))
        .collect();
    bytes.extend_from_slice(&[0; PADDING]);
    bytes
}

#[test]
fn amplitudes_follow_table_e_2_10() {
    assert_eq!(amplitude(0), 1.0);
    assert_eq!(amplitude(1), 27.0 / 32.0);
    assert_eq!(amplitude(4), 0.5);
    assert_eq!(amplitude(5), 27.0 / 64.0);
    assert_eq!(amplitude(8), 0.25);
    assert_eq!(amplitude(30), 23.0 / 32.0 / 128.0);
    assert_eq!(amplitude(31), 0.0);
    // Codes about 1.5 dB apart, from 0 dB down to −45 dB.
    let db = |c| 20.0 * amplitude(c).log10();
    assert!((db(30) + 45.01).abs() < 0.05);
    assert!((1..=30).all(|c| (db(c - 1) - db(c) - 1.5).abs() < 0.2));
}

#[test]
fn reads_the_strategy_and_its_bands() {
    // ecplbegf 3 (sub-band 5, bin 49), ecplendf 10 (up to sub-band 17, bin 193), a structure for
    // sub-bands 9 to 16: 10, 13 and 16 join the band before. Bands: 5, 6, 7, 8, 9-10, 11, 12-13,
    // 14, 15-16: nine.
    let structure = [
        (0, 1),
        (1, 1),
        (0, 1),
        (0, 1),
        (1, 1),
        (0, 1),
        (0, 1),
        (1, 1),
    ];
    let mut fields = vec![(3, 4), (10, 4), (1, 1)];
    fields.extend(structure);
    let data = pack(&fields);
    let mut r = Bits::new(&data, data.len() - PADDING);
    let mut e = Ecpl::default();
    let mut c = Coupling::default();
    e.strategy(&mut r, &mut c, &Spx::default()).unwrap();
    assert_eq!((e.begin, e.end, e.bands), (5, 17, 9));
    assert_eq!(c.enhanced, Some((49, 193)));
    assert_eq!(e.band_of[5..17], [0, 1, 2, 3, 4, 4, 5, 6, 6, 7, 8, 8]);
    assert_eq!(e.rematrix_bands(), 3);
    let subs: Vec<(usize, usize)> = e.sub_bands(0).map(|(a, b, _)| (a, b)).collect();
    assert_eq!(subs.first(), Some(&(49, 61)));
    assert_eq!(subs.last(), Some(&(181, 193)));
    // The default structure, from ecplbegf 0 (bin 13) to ecplendf 0 (up to sub-band 7, bin 73):
    // sub-bands up to 8 are bands of their own.
    let data = pack(&[(0, 4), (0, 4), (0, 1)]);
    let mut r = Bits::new(&data, data.len() - PADDING);
    let mut e = Ecpl::default();
    e.strategy(&mut r, &mut c, &Spx::default()).unwrap();
    assert_eq!((e.begin, e.end, e.bands, e.rematrix_bands()), (0, 7, 7, 0));
    assert_eq!(c.enhanced, Some((13, 73)));
    // ecplbegf 14 (sub-band 18) past ecplendf 3 (sub-band 10): refused.
    let data = pack(&[(14, 4), (3, 4), (0, 1)]);
    let mut r = Bits::new(&data, data.len() - PADDING);
    assert!(
        Ecpl::default()
            .strategy(&mut r, &mut c, &Spx::default())
            .is_err()
    );
}

#[test]
fn reads_amplitudes_and_steps_over_the_reserved_fields() {
    let data = pack(&[(2, 4), (1, 4), (0, 1)]);
    let mut r = Bits::new(&data, data.len() - PADDING);
    let mut e = Ecpl::default();
    let mut c = Coupling::default();
    e.strategy(&mut r, &mut c, &Spx::default()).unwrap();
    // Sub-bands 4 to 7: four bands.
    assert_eq!(e.bands, 4);
    c.channels = [true, false, true, false, false];
    let cx = Context {
        block: 0,
        acmod: 7,
        full: 5,
        lfe: false,
        fscod: 0,
    };
    // First block: a reserved bit; channel 0's amplitudes; channel 2's, then 9 × 3 reserved
    // bits and one more.
    let mut fields = vec![(0, 1)];
    fields.extend([0, 4, 8, 31].map(|a| (a, 5)));
    fields.extend([1, 2, 3, 30].map(|a| (a, 5)));
    fields.extend([(0x1ff, 9), (0, 9), (0x1ff, 9), (1, 1)]);
    let data = pack(&fields);
    let mut r = Bits::new(&data, data.len() - PADDING);
    let mut first = [true; MAX_FULL];
    e.coordinates(&mut r, &c, &mut first, &cx).unwrap();
    assert_eq!(
        r.position(),
        fields.iter().map(|f| f.1 as usize).sum::<usize>()
    );
    assert_eq!(e.amplitudes[0][..4], [1.0, 0.5, 0.25, 0.0]);
    assert_eq!(e.amplitudes[2][1], amplitude(2));
    assert_eq!(first, [false, true, false, true, true]);
    // A later block: channel 0 keeps its amplitudes, channel 2 sends new ones and no reserved
    // fields.
    let mut fields = vec![(0, 1), (0, 1), (1, 1), (0, 1)];
    fields.extend([5, 5, 5, 5].map(|a| (a, 5)));
    fields.push((0, 1));
    let data = pack(&fields);
    let mut r = Bits::new(&data, data.len() - PADDING);
    e.coordinates(&mut r, &c, &mut first, &Context { block: 1, ..cx })
        .unwrap();
    assert_eq!(
        r.position(),
        fields.iter().map(|f| f.1 as usize).sum::<usize>()
    );
    assert_eq!(
        (e.amplitudes[0][1], e.amplitudes[2][1]),
        (0.5, amplitude(5))
    );
}

#[test]
fn spectral_extension_ends_enhanced_coupling() {
    let mut spx = Spx::default();
    // spxbegf 4: coupling ends at sub-band 9 (bin 97); spxbegf 6, at 12 (bin 133).
    spx.in_use = true;
    for (begf, end) in [(4, 97), (6, 133)] {
        spx.begf = begf;
        let data = pack(&[(0, 4), (0, 1)]);
        let mut r = Bits::new(&data, data.len() - PADDING);
        let mut c = Coupling::default();
        Ecpl::default().strategy(&mut r, &mut c, &spx).unwrap();
        assert_eq!(c.enhanced, Some((13, end)));
        assert_eq!(r.position(), 5);
    }
}
