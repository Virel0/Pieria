//! A black 128x192 Main 10 picture and the next two predicted pictures,
//! encoded with three slices, closed groups and repeated HDR10 headers.
use super::*;

const IDR: &[u8] = &[
    0, 0, 0, 1, 70, 1, 16, 0, 0, 0, 1, 64, 1, 12, 1, 255, 255, 2, 32, 0, 0, 3, 0, 144, 0, 0, 3, 0,
    0, 3, 0, 60, 186, 2, 64, 0, 0, 0, 1, 66, 1, 1, 2, 32, 0, 0, 3, 0, 144, 0, 0, 3, 0, 0, 3, 0, 60,
    160, 16, 32, 48, 77, 150, 233, 41, 48, 188, 5, 168, 72, 128, 72, 32, 0, 0, 3, 0, 32, 0, 0, 3,
    3, 1, 0, 0, 0, 1, 68, 1, 192, 115, 193, 9, 0, 0, 0, 1, 78, 1, 144, 4, 3, 232, 1, 144, 128, 0,
    0, 0, 1, 78, 1, 137, 24, 51, 194, 134, 196, 29, 76, 11, 184, 132, 208, 62, 128, 61, 19, 64, 66,
    0, 152, 150, 128, 0, 0, 3, 0, 50, 128, 0, 0, 0, 1, 40, 1, 172, 114, 35, 192, 3, 95, 255, 228,
    97, 109, 72, 160, 18, 22, 43, 224, 0, 0, 0, 1, 40, 1, 40, 99, 145, 30, 3, 95, 255, 228, 97,
    109, 72, 160, 18, 22, 43, 224, 0, 0, 0, 1, 40, 1, 48, 99, 145, 30, 3, 95, 255, 228, 97, 109,
    72, 160, 18, 22, 43, 224,
];
const P: &[u8] = &[
    0, 0, 0, 1, 70, 1, 48, 0, 0, 0, 1, 2, 1, 208, 9, 120, 131, 146, 96, 159, 132, 34, 160, 0, 0, 0,
    1, 2, 1, 80, 128, 75, 196, 28, 147, 159, 132, 34, 160, 0, 0, 0, 1, 2, 1, 96, 128, 75, 196, 28,
    147, 159, 132, 34, 160,
];
const NEXT: &[u8] = &[
    0, 0, 0, 1, 70, 1, 48, 0, 0, 0, 1, 2, 1, 208, 17, 254, 32, 228, 152, 159, 132, 34, 160, 0, 0,
    0, 1, 2, 1, 80, 128, 143, 241, 7, 36, 192, 159, 132, 34, 160, 0, 0, 0, 1, 2, 1, 96, 128, 143,
    241, 7, 36, 192, 159, 132, 34, 160,
];

fn join(units: &[&[u8]]) -> Vec<u8> {
    let mut data = Vec::new();
    for unit in units {
        data.extend_from_slice(&[0, 0, 0, 1]);
        data.extend_from_slice(unit);
    }
    data
}

#[test]
fn keep_every_slice_in_one_sample_with_its_prefix_messages() {
    let limits = Limits::default();
    let config = Config::new(IDR, &limits).unwrap();
    for (data, skip, key) in [(IDR, 4, true), (P, 1, false), (NEXT, 1, false)] {
        let (idr, sample) = config.picture(data, &limits).unwrap();
        assert_eq!(idr, key);
        assert_eq!(
            nal::length_prefixed(&sample, 4).unwrap(),
            nal::annex_b(data)[skip..]
        );
    }
}

#[test]
fn reject_mixed_or_unordered_slices() {
    let limits = Limits::default();
    let config = Config::new(IDR, &limits).unwrap();
    let units = nal::annex_b(P);
    let [aud, a, b, c] = units[..] else { panic!() };
    let next = nal::annex_b(NEXT);
    for bad in [
        vec![aud, b, c],
        vec![aud, a, b],
        vec![aud, a, c],
        vec![aud, a, a, c],
        vec![aud, a, b, b],
        vec![aud, a, c, b],
        vec![aud, a, next[2], c],
        vec![aud, a, &b[..4], c],
        vec![aud, a, aud, b, c],
    ] {
        assert!(config.picture(&join(&bad), &limits).is_err());
    }
    let header = hevc::parse_slice_header(b, &config.sps, &config.pps, None, &limits).unwrap();
    let header_only = &b[..header.data_offset as usize];
    assert!(
        config
            .picture(&join(&[aud, a, header_only, c]), &limits)
            .is_err()
    );
    let mut idr = nal::annex_b(IDR);
    idr.push(b);
    assert!(config.picture(&join(&idr), &limits).is_err());
}

#[test]
fn bound_the_opening_layout_and_require_increasing_addresses() {
    let limits = Limits::default();
    let mut units = nal::annex_b(IDR);
    let second = units[7];
    units.swap(7, 8);
    assert!(Config::new(&join(&units), &limits).is_err());
    units.swap(7, 8);
    units[8] = second;
    assert!(Config::new(&join(&units), &limits).is_err());

    // Exercise only the layout check. These 24 coding tree blocks
    // need five address bits after the first flag and PPS number.
    let config = Config::new(IDR, &limits).unwrap();
    let units = nal::annex_b(P);
    let mut copies: Vec<Vec<u8>> = vec![units[2].to_vec(); 16];
    for (i, block) in copies.iter_mut().enumerate() {
        block[2] = 0x40 | ((i as u8 + 1) << 1);
    }
    let mut slices = vec![units[1]];
    slices.extend(copies.iter().map(Vec::as_slice));
    let check = |s: &[&[u8]]| layout(s, &config.sps, &config.pps, &limits);
    assert_eq!(check(&slices[..16]).unwrap(), (1..16).collect::<Vec<_>>());
    assert!(check(&slices).is_err());
}
