use super::*;

#[test]
fn a_box_counts_its_header_and_nests() {
    let mut w = Writer::default();
    w.boxed(b"moov", |w| {
        w.full(b"mvhd", 1, 0x0203, |w| {
            w.u16(0xABCD);
            Ok(())
        })
    })
    .unwrap();
    assert_eq!(
        w.into_bytes(),
        [
            0, 0, 0, 22, b'm', b'o', b'o', b'v', //
            0, 0, 0, 14, b'm', b'v', b'h', b'd', 1, 0, 2, 3, 0xAB, 0xCD,
        ]
    );
}

#[test]
fn flags_keep_to_24_bits() {
    let mut w = Writer::default();
    w.full(b"tfhd", 0, 0xFF02_0038, |_| Ok(())).unwrap();
    assert_eq!(&w.into_bytes()[8..], [0, 0x02, 0x00, 0x38]);
}

#[test]
fn an_error_inside_a_box_comes_out() {
    let mut w = Writer::default();
    let result = w.boxed(b"moof", |_| Err(too_large()));
    assert_eq!(result, Err(too_large()));
}
