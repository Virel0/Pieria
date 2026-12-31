//! Decoding luma alone.

use pieria_core::{Limits, Threads};

use super::streams;
use crate::{decode_threaded, synth};

/// The luma and the colour difference samples of each picture of `units`.
fn samples(units: &[Vec<u8>], threads: usize, luma_only: bool) -> Vec<[Vec<u8>; 2]> {
    let mut all = Vec::new();
    decode_threaded(Threads::new(threads), Limits::default(), |d| {
        d.set_luma_only(luma_only);
        let mut sink = |p: &crate::Picture<'_>| {
            let plane = |i| p.lines(i).collect::<Vec<_>>().concat();
            all.push([plane(0), [plane(1), plane(2)].concat()]);
        };
        for unit in units {
            d.push(unit, &mut sink).unwrap();
        }
        d.finish(&mut sink).unwrap();
    })
    .unwrap();
    all
}

#[test]
fn luma_alone_is_the_same_and_the_rest_mid_grey() {
    for (name, config, pictures) in streams() {
        let units = synth::stream(&config, &pictures);
        let mut whole = samples(&units, 1, false);
        whole.iter_mut().for_each(|[_, chroma]| chroma.fill(128));
        for threads in [1, 3] {
            let luma = samples(&units, threads, true);
            assert!(luma == whole, "{name} on {threads} threads");
        }
    }
}
