use super::*;

#[test]
fn lacing_reads_back_through_the_reader() {
    let frame = |data: Vec<u8>| Frame {
        track: 1,
        timestamp: 0,
        keyframe: true,
        duration: None,
        lace: crate::Lace { index: 0, count: 1 },
        discard_padding: None,
        additions: Vec::new(),
        data,
    };
    for sizes in [
        &[5usize, 5, 5][..],
        &[1, 300, 2, 70_000, 0, 9],
        &[20_000_000, 1],
        &[0, 0],
    ] {
        let frames: Vec<Frame> = sizes.iter().map(|&n| frame(vec![3; n])).collect();
        let mut out = Vec::new();
        header(&mut out, &frames, -2, true).unwrap();
        let lacing = (out[3] >> 1) & 3;
        assert_eq!(
            lacing,
            if sizes.iter().all(|&s| s == sizes[0]) {
                2
            } else {
                3
            }
        );
        for f in &frames {
            out.extend_from_slice(&f.data);
        }
        // The lace count and sizes start after the track number, the time and the flags.
        let laced = crate::blocks::frames(&out[4..], lacing, 0);
        let got: Vec<usize> = laced.unwrap().iter().map(|f| f.len()).collect();
        assert_eq!(got, sizes, "{sizes:?}");
        assert_eq!(i16::from_be_bytes([out[1], out[2]]), -2);
    }
    let too_many: Vec<Frame> = (0..257).map(|_| frame(Vec::new())).collect();
    assert!(header(&mut Vec::new(), &too_many, 0, true).is_err());
}
