use super::*;
use crate::bits::Bits;
use crate::scalefactors::{self, ScaleFactors};
use crate::side::Granule;

fn granule(coded: &Coded) -> Granule {
    Granule {
        scalefac_compress: coded.scalefac_compress,
        block_type: coded.block_type,
        preflag: coded.preflag,
        ..Granule::default()
    }
}

fn long(seed: u8, most: [u8; 2]) -> Coded {
    let mut c = Coded::default();
    for (b, v) in c.long.iter_mut().take(21).enumerate() {
        let m = if b < 11 { most[0] } else { most[1] };
        *v = (seed.wrapping_mul(37).wrapping_add(b as u8 * 11)) % (m + 1);
    }
    c
}

#[test]
fn mpeg1_long_and_short_scale_factors_read_back() {
    for (most, short) in [
        ([15, 7], false),
        ([3, 1], false),
        ([0, 0], false),
        ([15, 7], true),
        ([2, 5], true),
    ] {
        let mut c = long(5, most);
        if short {
            c.block_type = 2;
            for (b, w) in c.short.iter_mut().take(12).enumerate() {
                for (i, v) in w.iter_mut().enumerate() {
                    let m = if b < 6 { most[0] } else { most[1] };
                    *v = ((b * 3 + i) as u8 * 7) % (m + 1);
                }
            }
        }
        mpeg1(&mut c, 0);
        let mut w = Writer::default();
        write(&mut w, &c, 0, false);
        assert_eq!(w.len() as u32, c.part2);
        let bytes = w.finish();
        let sf = scalefactors::mpeg1(
            &mut Bits::new(&bytes, 0),
            &granule(&c),
            None,
            &ScaleFactors::default(),
        );
        if short {
            assert_eq!(sf.short[..12], c.short[..12]);
        } else {
            assert_eq!(sf.long[..21], c.long[..21]);
        }
    }
}

#[test]
fn shared_groups_are_left_out_and_taken_from_the_first_granule() {
    let first = long(9, [15, 7]);
    let mut second = first.clone();
    second.long[0] = (second.long[0] + 1) % 16;
    // Groups 2 to 4 shared: bits 0b0111.
    mpeg1(&mut second, 0b0111);
    let mut w = Writer::default();
    write(&mut w, &second, 0b0111, false);
    assert_eq!(w.len() as u32, second.part2);
    let bytes = w.finish();
    let previous = ScaleFactors {
        long: first.long,
        ..ScaleFactors::default()
    };
    let sf = scalefactors::mpeg1(
        &mut Bits::new(&bytes, 0),
        &granule(&second),
        Some(0b0111),
        &previous,
    );
    assert_eq!(sf.long[..21], second.long[..21]);
}

#[test]
fn lsf_scale_factors_read_back() {
    for (short, preflag) in [(false, false), (false, true), (true, false)] {
        let mut c = long(3, [15, 7]);
        c.preflag = preflag;
        if short {
            c.block_type = 2;
            for (b, w) in c.short.iter_mut().take(12).enumerate() {
                for (i, v) in w.iter_mut().enumerate() {
                    *v = ((b + i) % 3) as u8;
                }
            }
        }
        lsf(&mut c);
        let mut w = Writer::default();
        write(&mut w, &c, 0, true);
        assert_eq!(w.len() as u32, c.part2);
        let bytes = w.finish();
        let sf = scalefactors::lsf(&mut Bits::new(&bytes, 0), &granule(&c), false, 6);
        assert_eq!(sf.preflag, preflag);
        if short {
            assert_eq!(sf.short[..12], c.short[..12]);
        } else {
            assert_eq!(sf.long[..21], c.long[..21]);
        }
    }
}
