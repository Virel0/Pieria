use super::*;
use crate::bits::Bits;
use crate::side::Granule;
use crate::spectrum::{Bands, huffman};
use crate::tables::scale::LONG_EDGES;

/// Values shaped like a spectrum: large at the bottom, falling off, ones and zeros at the top.
fn spectrum(seed: u32, top: f64) -> [i32; 576] {
    let mut x = seed.wrapping_mul(2_654_435_761).max(1);
    let mut v = [0i32; 576];
    for (i, slot) in v.iter_mut().enumerate() {
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        let scale = top * (-(i as f64) / 60.0).exp();
        let m = ((x >> 8) % 1000) as f64 / 1000.0 * scale;
        let m = if i > 400 + (seed as usize % 100) {
            0
        } else {
            m.round().min(8206.0) as i32
        };
        *slot = if x & 64 == 0 { m } else { -m };
    }
    v
}

fn round_trip(values: &[i32; 576], block_type: u8, switched: Option<usize>) {
    let edges = &LONG_EDGES[0];
    let part = plan(values, edges, switched, None);
    let quick = plan(
        values,
        edges,
        switched,
        Some((part.region0_count, part.region1_count)),
    );
    assert!(quick.bits >= part.bits);
    let coded = Coded {
        values: *values,
        block_type,
        big_values: part.big_values,
        count1_end: part.count1_end,
        tables: part.tables,
        region0_count: part.region0_count,
        region1_count: part.region1_count,
        count1_table: part.count1_table,
        part3: part.bits,
        ..Coded::default()
    };
    let mut w = Writer::default();
    write(&mut w, &coded, edges, switched);
    assert_eq!(w.len() as u32, part.bits);
    let bytes = w.finish();
    let g = Granule {
        part2_3_length: part.bits as u16,
        big_values: part.big_values,
        block_type,
        tables: part.tables,
        region0_count: if switched.is_some() {
            7
        } else {
            part.region0_count
        },
        region1_count: if switched.is_some() {
            20
        } else {
            part.region1_count
        },
        count1_table: part.count1_table,
        ..Granule::default()
    };
    let mut out = [0i32; 576];
    let mut bits = Bits::new(&bytes, 0);
    huffman(&mut bits, part.bits as usize, &g, &Bands::of(0), &mut out).unwrap();
    assert_eq!(out, *values);
}

#[test]
fn long_layouts_decode_to_the_values() {
    for seed in 1..40 {
        let top = [0.4, 1.4, 3.0, 9.0, 30.0, 400.0, 9000.0][seed as usize % 7];
        round_trip(&spectrum(seed, top), 0, None);
    }
}

#[test]
fn switched_layouts_decode_to_the_values() {
    for seed in 1..20 {
        round_trip(&spectrum(seed, 20.0), 2, Some(36));
        round_trip(&spectrum(seed, 3.0), 1, Some(36));
    }
}

#[test]
fn edge_cases_decode() {
    round_trip(&[0; 576], 0, None);
    let mut v = [0i32; 576];
    v[575] = 1;
    round_trip(&v, 0, None);
    v[573] = -2;
    round_trip(&v, 0, None);
    let mut all = [1i32; 576];
    all[0] = 8206;
    round_trip(&all, 0, None);
}

#[test]
fn the_searched_cut_is_never_worse_than_any_other() {
    let edges = &LONG_EDGES[0];
    for seed in 1..30 {
        let top = [0.4, 1.4, 3.0, 9.0, 30.0, 400.0][seed as usize % 6];
        let v = spectrum(seed, top);
        let best = plan(&v, edges, None, None);
        for r0 in 0..16 {
            for r1 in 0..8 {
                let other = plan(&v, edges, None, Some((r0, r1)));
                assert!(
                    other.bits >= best.bits,
                    "{seed} {r0} {r1}: {} < {}",
                    other.bits,
                    best.bits
                );
            }
        }
    }
}
