use super::*;

/// The first frame of a stereo test file, ffmpeg's encoder's.
fn frame() -> Vec<u8> {
    let data = include_bytes!("../../tests/files/stereo-48k.dts");
    let size = parse_core(data).unwrap().size;
    data[..size].to_vec()
}

/// Sets the `bits`-bit field at bit `at` to `value`.
fn set(data: &mut [u8], at: usize, bits: usize, value: u32) {
    for i in 0..bits {
        let bit = (value >> (bits - 1 - i)) & 1;
        let (byte, shift) = ((at + i) / 8, 7 - (at + i) % 8);
        data[byte] = data[byte] & !(1 << shift) | (bit as u8) << shift;
    }
}

fn read(data: &[u8]) -> Result<Header, Error> {
    Header::read(data, &mut Bits::new(data))
}

#[test]
fn reads_what_ffmpegs_encoder_writes() {
    let h = read(&frame()).unwrap();
    assert_eq!((h.blocks, h.subframes, h.channels, h.lff), (16, 1, 2, 0));
    assert_eq!(
        (&h.subbands[..2], &h.vq_start[..2]),
        (&[32, 32][..], &[32, 32][..])
    );
    assert_eq!((h.shuff[0], h.bhuff[0], h.joint[0]), (6, 6, None));
    assert!(!h.perfect && !h.sum_front && !h.dynamic_range && !h.crc_present);
    // SEL for ABITS 1 to 10, and an adjustment for each Huffman book chosen; ffmpeg's encoder
    // sends ADJ 0, a factor of 1.
    assert_eq!(h.sel[0], [0, 3, 3, 0, 3, 7, 4, 7, 4, 0]);
    assert_eq!(h.adjust[0], [1.0; SELECTED]);
}

#[test]
fn sum_and_difference_arrangement_decodes_the_front_pair() {
    // AMODE 3, (L + R) and (L − R), needs C.3.5's decoding whatever SUMF says.
    let mut data = frame();
    set(&mut data, 60, 6, 3);
    assert!(read(&data).unwrap().sum_front);
}

#[test]
fn dialogue_normalisation_by_revision() {
    // Table 5-20: VERNUM 7 gives DIALNORM dB, 6 gives 16 more; others carry none.
    let mut data = frame();
    set(&mut data, 100, 4, 9);
    assert_eq!(read(&data).unwrap().dialnorm, 9);
    set(&mut data, 89, 4, 6);
    assert_eq!(read(&data).unwrap().dialnorm, 25);
    set(&mut data, 89, 4, 5);
    assert_eq!(read(&data).unwrap().dialnorm, 0);
}

#[test]
fn reads_where_vector_quantization_starts() {
    // VQSUB 20: the first channel's subbands from 21 on are vector-quantized.
    let mut data = frame();
    set(&mut data, 121, 5, 20);
    assert_eq!(read(&data).unwrap().vq_start[..2], [21, 32]);
}

#[test]
fn refuses_what_it_cant_decode() {
    let unsupported = |at, bits, value| {
        let mut data = frame();
        set(&mut data, at, bits, value);
        matches!(read(&data), Err(Error::Unsupported { .. }))
    };
    let invalid = |at, bits, value| {
        let mut data = frame();
        set(&mut data, at, bits, value);
        matches!(read(&data), Err(Error::Invalid { .. }))
    };
    assert!(unsupported(89, 4, 8), "an encoder revision past 7");
    assert!(unsupported(60, 6, 10), "six channels and more");
    assert!(
        invalid(108, 3, 0),
        "a channel count the arrangement doesn't have"
    );
    assert!(invalid(141, 3, 7), "SHUFF 7");
    assert!(invalid(150, 3, 7), "BHUFF 7");
    assert!(invalid(131, 3, 1), "a channel as its own joint source");
    assert!(invalid(134, 3, 3), "a joint source past the channels");
}
