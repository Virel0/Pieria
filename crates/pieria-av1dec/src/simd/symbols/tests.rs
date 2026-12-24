//! Symbols of four against the twin's.

use pieria_av1_tables::COEFF_DEFAULTS;

use super::*;
use crate::simd::tests::Random;

/// Reads with `cdf` once for each window and range, and gives the parts and the CDF after.
struct Each<'a> {
    cdf: Cdf4,
    from: &'a [(u64, u32)],
    adapting: bool,
}

impl Job for Each<'_> {
    type Out = (Vec<Part>, Cdf4);

    fn run<F: Four>(mut self, four: F) -> Self::Out {
        let read = |&(window, range)| four.read(&mut self.cdf, window, range, self.adapting);
        let parts = self.from.iter().map(read).collect();
        (parts, self.cdf)
    }
}

/// Four symbols' CDF, its entries often as near to each other and to either end as they get.
fn any_cdf(random: &mut Random) -> Cdf4 {
    let mut entry = || match random.below(6) {
        0 => 1,
        1 => 32767,
        2 => 32767 - random.below(80) as u16,
        3 => 1 + random.below(80) as u16,
        _ => 1 + random.below(32767) as u16,
    };
    let mut entries = [entry(), entry(), entry()];
    entries.sort_unstable();
    let [a, b, c] = entries;
    [a, b, c, 32768, random.below(33) as u16]
}

#[test]
fn a_symbol_of_four_is_the_twins() {
    let mut random = Random(0x510e_527f_ade6_82d1);
    let mut seen = [0; 4];
    for _ in 0..if cfg!(miri) { 40 } else { 40_000 } {
        let cdf = any_cdf(&mut random);
        let from: Vec<(u64, u32)> = (0..6)
            .map(|_| {
                let range = match random.below(4) {
                    0 => 32768,
                    1 => 65535,
                    _ => 32768 + random.below(32768) as u32,
                };
                let value = match random.below(4) {
                    0 => u64::from(range) - 1 - random.below(16),
                    1 => random.below(16),
                    _ => random.below(range.into()),
                };
                (value << 48 | random.below(1 << 48), range)
            })
            .collect();
        for adapting in [false, true] {
            let each = || Each {
                cdf,
                from: &from,
                adapting,
            };
            let (parts, after) = run(each());
            assert_eq!((&parts, after), (&each().run(Twin).0, each().run(Twin).1));
            for part in parts {
                seen[part.symbol as usize] += 1;
            }
        }
    }
    assert!(seen.iter().all(|&n| n > 10), "{seen:?}");
}

#[test]
fn adapting_is_one_shift() {
    for count in 0..=32 {
        let (shift, add) = rate(count);
        assert_eq!(shift, 3 + u32::from(count > 15) + u32::from(count > 31) + 2);
        for c in 1..=32768u16 {
            let up = c.wrapping_add(add as u16) as i16 >> shift;
            assert_eq!(c.wrapping_sub(up as u16), c + ((32768 - c) >> shift));
        }
    }
}

#[test]
fn no_default_is_at_an_end() {
    for defaults in &COEFF_DEFAULTS {
        for table in [defaults.coeff_base, defaults.coeff_br] {
            for cdf in table.as_chunks::<5>().0 {
                assert!(
                    cdf[..3].iter().all(|&c| c > 0 && c < 32768) && cdf[3] == 32768,
                    "{cdf:?}"
                );
            }
        }
    }
}
