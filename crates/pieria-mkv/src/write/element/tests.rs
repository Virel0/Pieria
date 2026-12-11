use super::*;

#[test]
fn elements_are_coded_as_rfc_8794_says() {
    let coded = |f: &dyn Fn(&mut Vec<u8>) -> Result<(), Error>| {
        let mut out = Vec::new();
        f(&mut out).unwrap();
        out
    };
    // A size of 127 would be all ones in one byte, which means unknown: it takes two.
    assert_eq!(coded(&|o| number(o, 126)), [0xFE]);
    assert_eq!(coded(&|o| number(o, 127)), [0x40, 0x7F]);
    assert_eq!(coded(&|o| number(o, 0)), [0x80]);
    assert_eq!(fixed_size(5).unwrap(), [1, 0, 0, 0, 0, 0, 0, 5]);
    assert!(fixed_size(1 << 56).is_err());
    assert_eq!(coded(&|o| uint(o, 0xD7, 0)), [0xD7, 0x81, 0]);
    assert_eq!(coded(&|o| uint(o, 0xD7, 256)), [0xD7, 0x82, 1, 0]);
    for (value, bytes) in [
        (0i64, &[0u8][..]),
        (127, &[0x7F]),
        (128, &[0, 0x80]),
        (-1, &[0xFF]),
        (-128, &[0x80]),
        (-129, &[0xFF, 0x7F]),
        (i64::MIN, &[0x80, 0, 0, 0, 0, 0, 0, 0]),
    ] {
        let out = coded(&|o| sint(o, 0xFB, value));
        assert_eq!(&out[2..], bytes, "{value}");
        assert_eq!(crate::ebml::sint(&out[2..], 0), Ok(value));
    }
    // A void element fills exactly the room asked for, its size as wide as that needs.
    for total in [2u64, 3, 128, 129, 131, 20_000] {
        let out = coded(&|o| void(o, total));
        assert_eq!(out.len() as u64, total);
        let header = crate::ebml::read_header(&out[..], 0).unwrap();
        assert_eq!(header.id, crate::ids::VOID);
        assert_eq!(header.end(), Some(total));
    }
    assert!(void(&mut Vec::new(), 1).is_err());
}
