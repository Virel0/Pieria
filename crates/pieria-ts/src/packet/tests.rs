use super::*;
use crate::testing::packet as build;

#[test]
fn reads_a_packets_header_and_random_access_flag() {
    let data = build(0x100, true, true, &[1, 2, 3]);
    let p = parse(&data, 0).unwrap();
    assert_eq!(
        (p.pid, p.unit_start, p.scrambled, p.random_access),
        (0x100, true, false, true)
    );
    assert_eq!(p.payload, [1, 2, 3]);
    let plain = build(0x1FFF, false, false, &[7; 184]);
    let p = parse(&plain, 0).unwrap();
    assert_eq!(
        (p.pid, p.unit_start, p.random_access, p.payload.len()),
        (0x1FFF, false, false, 184)
    );
}

#[test]
fn knows_a_scrambled_packet_and_refuses_a_broken_one() {
    let mut scrambled = build(0x100, false, false, &[0; 184]);
    scrambled[3] |= 0x80;
    assert!(parse(&scrambled, 0).unwrap().scrambled);
    let mut no_sync = build(0x100, false, false, &[0; 184]);
    no_sync[0] = 0x48;
    assert!(matches!(
        parse(&no_sync, 9),
        Err(Error::Invalid { at: 9, .. })
    ));
    let mut long_field = build(0x100, false, true, &[0; 10]);
    long_field[4] = 200;
    assert!(parse(&long_field, 0).is_err());
}

#[test]
fn tells_188_byte_packets_from_192_byte_ones() {
    let ts: Vec<u8> = (0..3)
        .flat_map(|_| build(0, false, false, &[0; 184]))
        .collect();
    assert_eq!(framing(&ts), Some((188, 0)));
    let m2ts: Vec<u8> = (0..3)
        .flat_map(|_| [vec![0; 4], build(0, false, false, &[0; 184])].concat())
        .collect();
    assert_eq!(framing(&m2ts), Some((192, 4)));
    assert_eq!(framing(b"RIFF....WAVE"), None);
}
