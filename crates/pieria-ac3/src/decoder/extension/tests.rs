#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "a test stops at the first surprise"
)]

use super::*;
use crate::allocation::BINS;
use crate::bits::{Bits, PADDING};
use crate::bsi::Header;
use crate::decoder::{BLOCKS, Options};
use crate::eac3::aht::Planes;
use crate::eac3::{Audfrm, Extra};
use crate::layout::Layout;
use crate::mantissa::Dither;
use crate::state::{SETS, State};

#[test]
fn enhanced_coupling_scales_the_coupling_channel_by_each_bands_amplitude() {
    let options = Options {
        dither: false,
        ..Options::default()
    };
    let header = Header {
        size: 0,
        sample_rate: 48_000,
        fscod: 0,
        layout: Layout {
            acmod: 2,
            lfe: false,
        },
        dialnorm: [31; 2],
        compr: [None; 2],
    };
    let audfrm = Audfrm::default();
    let mut extra = Extra::default();
    let mut state = State::default();
    // ecplbegf 1 (bin 25) to ecplendf 0 (up to bin 73): sub-bands 2 to 6, a band each.
    let fields: [(u32, u32); 3] = [(1, 4), (0, 4), (0, 1)];
    let mut bits: Vec<bool> = fields
        .iter()
        .flat_map(|&(v, n)| (0..n).rev().map(move |i| v >> i & 1 == 1))
        .collect();
    bits.resize(16, false);
    let mut data: Vec<u8> = bits
        .chunks(8)
        .map(|c| c.iter().fold(0, |b, &v| b << 1 | u8::from(v)))
        .collect();
    data.extend_from_slice(&[0; PADDING]);
    let mut r = Bits::new(&data, 2);
    let c = &mut state.coupling;
    extra.ecpl.strategy(&mut r, c, &extra.spx).unwrap();
    assert_eq!(c.enhanced, Some((25, 73)));
    (c.in_use, c.channels) = (true, [true, true, false, false, false]);
    state.sets[CPL].bap.fill(3);
    let mut coefficients = [[0f32; BINS]; SETS];
    for (bin, v) in coefficients[CPL].iter_mut().enumerate() {
        *v = bin as f32;
    }
    coefficients[0][..25].fill(-1.0);
    let mut planes: [Planes; SETS] = [[[0.0; BINS]; 6]; SETS];
    let mut blocks = Blocks {
        options: &options,
        header: &header,
        eac3: Some((&audfrm, extra)),
        state: &mut state,
        coefficients: &mut coefficients,
        planes: &mut planes,
        dither: Dither::new(1),
        imposed: None,
        applied: [[1.0; 2]; BLOCKS],
    };
    // A reserved bit; channel 0's amplitudes 0 dB, −6 dB, −12 dB, silence, 0 dB; channel 1's
    // all −6 dB, then its reserved fields.
    let mut fields = vec![(0, 1)];
    fields.extend([0, 4, 8, 31, 0].map(|a| (a, 5)));
    fields.extend([4; 5].map(|a| (a, 5)));
    fields.extend([(0, 9), (0, 9), (0, 9), (0, 9), (0, 1)]);
    let mut bits: Vec<bool> = fields
        .iter()
        .flat_map(|&(v, n): &(u32, u32)| (0..n).rev().map(move |i| v >> i & 1 == 1))
        .collect();
    bits.resize(bits.len().div_ceil(8) * 8, false);
    let mut data: Vec<u8> = bits
        .chunks(8)
        .map(|c| c.iter().fold(0, |b, &v| b << 1 | u8::from(v)))
        .collect();
    data.extend_from_slice(&[0; PADDING]);
    let mut r = Bits::new(&data, data.len() - PADDING);
    let cx = Context {
        block: 0,
        acmod: 2,
        full: 2,
        lfe: false,
        fscod: 0,
    };
    if let Some((_, x)) = &mut blocks.eac3 {
        let first = &mut x.first_coordinates;
        x.ecpl
            .coordinates(&mut r, &blocks.state.coupling, first, &cx)
            .unwrap();
    }
    blocks.enhanced_decouple(&cx);
    // Sub-bands 2 and 3 are 6 bins each, 4 to 6 are 12.
    for (bin, (&left, &right)) in coefficients[0].iter().zip(&coefficients[1]).enumerate() {
        if !(25..73).contains(&bin) {
            continue;
        }
        let amplitude = match bin {
            25..31 | 61..73 => 1.0,
            31..37 => 0.5,
            37..49 => 0.25,
            _ => 0.0,
        };
        assert_eq!(left, bin as f32 * amplitude, "bin {bin}");
        assert_eq!(right, bin as f32 * 0.5, "bin {bin}");
    }
    // Below coupling, the channel's own bins stay.
    assert!(coefficients[0][..25].iter().all(|&v| v == -1.0));
}
