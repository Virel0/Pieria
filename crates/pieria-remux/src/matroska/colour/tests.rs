use pieria_mp4::{EntryKind, ExtraAtom, FourCc};

use super::*;

fn entry(atoms: &[(&[u8; 4], Vec<u8>)]) -> Entry {
    Entry {
        format: FourCc(*b"hvc1"),
        data_reference_index: 1,
        kind: EntryKind::Video {
            width: 64,
            height: 48,
            compressor: None,
            depth: 24,
        },
        extra: atoms
            .iter()
            .map(|(kind, data)| ExtraAtom {
                kind: FourCc(**kind),
                data: data.clone(),
            })
            .collect(),
    }
}

/// An `nclx` colour atom for BT.2020 with PQ, its range full or not.
fn nclx(full: bool) -> Vec<u8> {
    [
        b"nclx".as_slice(),
        &[0, 9, 0, 16, 0, 9, if full { 0x80 } else { 0 }],
    ]
    .concat()
}

#[test]
fn reads_colr_codes_and_range() {
    let c = colour(&entry(&[(b"colr", nclx(true))]), None).unwrap();
    assert_eq!(
        (
            c.primaries,
            c.transfer_characteristics,
            c.matrix_coefficients
        ),
        (9, 16, 9)
    );
    assert_eq!(c.range, FULL);
    let limited = colour(&entry(&[(b"colr", nclx(false))]), None).unwrap();
    assert_eq!(limited.range, LIMITED);
    // QuickTime's `nclc` says nothing of the range.
    let nclc = [b"nclc".as_slice(), &[0, 1, 0, 1, 0, 1]].concat();
    let c = colour(&entry(&[(b"colr", nclc)]), None).unwrap();
    assert_eq!((c.primaries, c.range), (1, 0));
}

#[test]
fn the_streams_description_stands_in_for_a_missing_colr() {
    let stream = pieria_probe::Colour {
        primaries: 1,
        transfer: 1,
        matrix: 1,
        full_range: Some(false),
    };
    let c = colour(&entry(&[]), Some(&stream)).unwrap();
    assert_eq!(
        (c.primaries, c.matrix_coefficients, c.range),
        (1, 1, LIMITED)
    );
    // The container's `colr` wins over the stream's.
    let c = colour(&entry(&[(b"colr", nclx(true))]), Some(&stream)).unwrap();
    assert_eq!(c.primaries, 9);
}

#[test]
fn reads_mastering_display_and_light_levels() {
    // As ffmpeg wrote them for BT.2020 primaries, D65 and 1000 to 0.0001 cd/m2: green, blue,
    // red, white in steps of 0.00002, luminances in 0.0001 cd/m2.
    let mdcv = [13250u16, 34500, 7500, 3000, 34000, 16000, 15635, 16450]
        .iter()
        .flat_map(|v| v.to_be_bytes())
        .chain(10_000_000u32.to_be_bytes())
        .chain(1u32.to_be_bytes())
        .collect();
    let clli = [0x03, 0xE8, 0x01, 0x90];
    let c = colour(&entry(&[(b"mdcv", mdcv), (b"clli", clli.to_vec())]), None).unwrap();
    assert_eq!((c.max_cll, c.max_fall), (Some(1000), Some(400)));
    let m = c.mastering.unwrap();
    assert_eq!((m.red_x, m.red_y), (Some(0.68), Some(0.32)));
    assert_eq!((m.green_x, m.green_y), (Some(0.265), Some(0.69)));
    assert_eq!((m.blue_x, m.blue_y), (Some(0.15), Some(0.06)));
    assert_eq!((m.white_x, m.white_y), (Some(0.3127), Some(0.329)));
    assert_eq!(
        (m.luminance_max, m.luminance_min),
        (Some(1000.0), Some(0.0001))
    );
    // Unspecified code points without a `colr`.
    assert_eq!(c.primaries, UNSPECIFIED);
}

#[test]
fn atoms_cut_short_or_of_other_types_say_nothing() {
    assert_eq!(colour(&entry(&[]), None), None);
    let icc = [b"prof".as_slice(), &[0; 16]].concat();
    for atoms in [
        vec![(b"colr", icc)],
        vec![(b"colr", b"nclx\0\x09\0".to_vec())],
        vec![(b"mdcv", vec![0; 23])],
        vec![(b"clli", vec![0; 3])],
    ] {
        assert_eq!(colour(&entry(&atoms), None), None, "{atoms:?}");
    }
}
