//! The bytes here are taken from the files observed (`docs/observations/aac-setup-data.md`).

use super::*;

fn hex(s: &str) -> Vec<u8> {
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap())
        .collect()
}

#[test]
fn reads_ffmpegs_esds() {
    let e = parse_esds(&hex("000000000380808025000100048080801740150000000001\
         1ab500011ab50580808005118856e500068080800102"))
    .unwrap();
    assert_eq!((e.es_id, e.object_type, e.stream_type), (1, 0x40, 5));
    assert_eq!(
        (e.buffer_size, e.max_bit_rate, e.avg_bit_rate),
        (0, 72_373, 72_373)
    );
    assert_eq!(e.decoder_specific_info, Some(hex("118856e500")));
}

#[test]
fn reads_apples_esds() {
    let e = parse_esds(&hex(
        "00000000038080802500000004808080174014001800000000d00000fa00\
         0580808005131056e598068080800102",
    ))
    .unwrap();
    assert_eq!((e.es_id, e.object_type, e.stream_type), (0, 0x40, 5));
    assert_eq!((e.buffer_size, e.avg_bit_rate), (6144, 64_000));
    assert_eq!(e.decoder_specific_info, Some(hex("131056e598")));
}

#[test]
fn reads_one_byte_sizes_and_configs_without_setup_data() {
    // MP3 (0x6B) carries no decoder-specific info. One-byte sizes: 0x15 bytes of ES descriptor,
    // 0x0D of decoder configuration, 1 of SL configuration.
    let e = parse_esds(&hex(
        "000000000315000100040d6b150000000000000000000000060102",
    ))
    .unwrap();
    assert_eq!((e.object_type, e.decoder_specific_info), (0x6B, None));
}

#[test]
fn refuses_what_wasnt_observed_and_what_doesnt_fit() {
    assert!(matches!(
        parse_esds(&hex("01000000030500010004")),
        Err(Error::Unsupported { .. })
    ));
    assert!(
        matches!(
            parse_esds(&hex("0000000003050001800400")),
            Err(Error::Unsupported { .. })
        ),
        "ES descriptor flags"
    );
    assert!(
        parse_esds(&hex("00000000032000010004")).is_err(),
        "a size past the end"
    );
    assert!(
        parse_esds(&hex("000000000380808080800100")).is_err(),
        "a five-byte size"
    );
    assert!(
        parse_esds(&hex("0000000006010203050001000000")).is_err(),
        "no ES descriptor"
    );
}
