use super::*;

#[test]
fn refuses_what_isnt_a_sequence_parameter_set() {
    // A video parameter set: type 32.
    assert!(parse_sps(&[0x40, 0x01, 0x0C]).is_err());
    assert!(parse_sps(&[0x42]).is_err(), "no room for the header");
    assert!(parse_sps(&[0x42, 0x01, 0x01]).is_err(), "cut short");
}

#[test]
fn the_conformance_window_counts_chroma_samples() {
    // 1920x1088 4:2:0, four chroma rows (eight lines) off the bottom.
    assert_eq!(conformance(1920, 1088, 1, [0, 0, 0, 4]), Ok((1920, 1080)));
    // 4:2:2: horizontal offsets count two samples, vertical ones one.
    assert_eq!(conformance(64, 48, 2, [1, 1, 2, 2]), Ok((60, 44)));
    assert!(
        conformance(16, 16, 1, [4, 4, 0, 0]).is_err(),
        "nothing left"
    );
}

#[test]
fn tells_keyframes_by_irap_pictures() {
    // CRA (21), IDR_W_RADL (19) and BLA_W_LP (16) are entry points; TRAIL_R (1) isn't.
    for nal_type in [16u8, 19, 21] {
        assert!(starts_keyframe(&[
            0,
            0,
            1,
            0x46,
            1,
            0,
            0,
            1,
            nal_type << 1,
            1,
            0xAF
        ]));
    }
    assert!(!starts_keyframe(&[
        0,
        0,
        1,
        0x46,
        1,
        0,
        0,
        1,
        1 << 1,
        1,
        0xAF
    ]));
    assert!(!starts_keyframe(&[0, 0, 1, 22 << 1, 1]));
}

#[test]
fn reads_nal_unit_headers() {
    // A CRA slice (21) of layer 0, temporal sub-layer 2.
    let h = nal_header(&[21 << 1, 3]).unwrap();
    assert_eq!((h.nal_unit_type, h.nuh_layer_id, h.temporal_id), (21, 0, 2));
    assert!(h.is_irap() && h.is_cra() && h.is_slice() && !h.is_idr());
    // Layer 33 spans both bytes: its top bit in the first.
    let h = nal_header(&[(1 << 1) | 1, (1 << 3) | 1]).unwrap();
    assert_eq!((h.nal_unit_type, h.nuh_layer_id, h.temporal_id), (1, 33, 0));
    assert!(nal_header(&[0x80 | (1 << 1), 1]).is_err(), "forbidden bit");
    assert!(
        nal_header(&[1 << 1, 0]).is_err(),
        "temporal ID plus one of 0"
    );
    assert!(nal_header(&[1 << 1]).is_err(), "cut short");
}

#[test]
fn tells_the_kinds_of_picture_apart() {
    let of = |nal_unit_type| NalHeader {
        nal_unit_type,
        nuh_layer_id: 0,
        temporal_id: 0,
    };
    let kinds = |t: u8| {
        let h = of(t);
        [
            h.is_slice(),
            h.is_irap(),
            h.is_idr(),
            h.is_bla(),
            h.is_rasl(),
            h.is_radl(),
            h.is_sub_layer_non_reference(),
        ]
    };
    assert_eq!(kinds(0), [true, false, false, false, false, false, true]);
    assert_eq!(kinds(1), [true, false, false, false, false, false, false]);
    assert_eq!(kinds(6), [true, false, false, false, false, true, true]);
    assert_eq!(kinds(9), [true, false, false, false, true, false, false]);
    assert_eq!(kinds(12), [false, false, false, false, false, false, true]);
    assert_eq!(kinds(17), [true, true, false, true, false, false, false]);
    assert_eq!(kinds(20), [true, true, true, false, false, false, false]);
    assert_eq!(kinds(22), [false; 7]);
}
