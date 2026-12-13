use super::{codable, estimate_bits, write};
use crate::cdf::{Cdfs, MvCdfs, at};
use crate::ec::SymbolWriter;
use crate::ec::tests::{Lcg, SymbolReader};
use crate::frame::Mv;

/// `read_mv_component( comp )` (5.11.32) with `force_integer_mv` 0, as a decoder reads it.
fn read_component(r: &mut SymbolReader<'_>, c: &mut MvCdfs, comp: usize, hp: bool) -> i32 {
    let sign = r.symbol(at(&mut c.sign, comp, 3).unwrap());
    let class = r.symbol(at(&mut c.class, comp, 12).unwrap()) as u32;
    let mag = if class == 0 {
        let bit = r.symbol(at(&mut c.class0_bit, comp, 3).unwrap()) as u32;
        let fr = r.symbol(at(&mut c.class0_fr, comp * 2 + bit as usize, 5).unwrap()) as u32;
        let h = if hp {
            r.symbol(at(&mut c.class0_hp, comp, 3).unwrap()) as u32
        } else {
            1
        };
        ((bit << 3) | (fr << 1) | h) + 1
    } else {
        let mut d = 0;
        for i in 0..class {
            d |= (r.symbol(at(&mut c.bit, comp * 10 + i as usize, 3).unwrap()) as u32) << i;
        }
        let fr = r.symbol(at(&mut c.fr, comp, 5).unwrap()) as u32;
        let h = if hp {
            r.symbol(at(&mut c.hp, comp, 3).unwrap()) as u32
        } else {
            1
        };
        (2 << (class + 2)) + ((d << 3) | (fr << 1) | h) + 1
    };
    if sign == 1 { -(mag as i32) } else { mag as i32 }
}

/// `read_mv( )` (5.11.31): the difference only.
fn read(r: &mut SymbolReader<'_>, c: &mut MvCdfs, hp: bool) -> Mv {
    let joint = r.symbol(&mut c.joint);
    let row = if joint & 2 != 0 {
        read_component(r, c, 0, hp)
    } else {
        0
    };
    let col = if joint & 1 != 0 {
        read_component(r, c, 1, hp)
    } else {
        0
    };
    [row, col]
}

#[test]
fn differences_round_trip_through_the_specification_reader() {
    for hp in [false, true] {
        let mut rng = Lcg(11);
        let mut diffs: Vec<Mv> = vec![[0, 0], [2, 0], [0, -2], [16, -18], [-16382, 16382]];
        for _ in 0..400 {
            let class = rng.below(12);
            let mut v = rng.below(1 << (class + 3)) as i32;
            if !hp {
                v &= !1;
            }
            let v = if rng.below(2) == 1 { -v } else { v };
            let other = (rng.below(64) as i32 - 32) & if hp { !0 } else { !1 };
            diffs.push(if rng.below(2) == 1 {
                [v, other]
            } else {
                [other, v]
            });
        }
        let diffs: Vec<Mv> = diffs
            .into_iter()
            .filter(|d| d.iter().all(|&v| codable(v, hp)))
            .collect();
        let mut w = SymbolWriter::new(true, usize::MAX);
        let mut cdfs = Cdfs::new(100).inter.mv;
        for &d in &diffs {
            write(&mut w, &mut cdfs, d, hp).unwrap();
        }
        let bytes = w.finish().unwrap();
        let mut r = SymbolReader::new(&bytes, true);
        let mut cdfs = Cdfs::new(100).inter.mv;
        for &d in &diffs {
            assert_eq!(read(&mut r, &mut cdfs, hp), d, "hp {hp}");
        }
    }
}

#[test]
fn only_reachable_differences_are_codable() {
    // The largest magnitude is CLASS0_SIZE << (MV_CLASSES + 2) = 16384, less one step.
    assert!(codable(16382, false) && codable(-16383, true));
    assert!(!codable(16384, true) && !codable(-16384, true));
    // Without high precision the implied last bit makes every magnitude even.
    assert!(!codable(3, false) && codable(3, true));
    let mut w = SymbolWriter::new(true, usize::MAX);
    let mut cdfs = Cdfs::new(100).inter.mv;
    assert!(write(&mut w, &mut cdfs, [3, 0], false).is_err());
}

#[test]
fn bigger_differences_are_guessed_to_cost_more() {
    assert!(estimate_bits([0, 0]) < estimate_bits([0, 2]));
    assert!(estimate_bits([0, 2]) < estimate_bits([0, 200]));
    assert!(estimate_bits([0, 200]) < estimate_bits([200, 200]));
}
