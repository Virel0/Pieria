use super::*;

#[test]
fn a_silent_frame_decodes_to_silence() {
    // A first symbol of 1 with probability 2^-15 marks the frame silent; 0xff bytes code it.
    let mut celt = CeltDecoder::new(2);
    let mut out = vec![1.0; 2 * 480];
    let mut rd = RangeDecoder::new(&[0xff, 0xff]);
    celt.decode(&mut rd, 480, &mut out, 480);
    assert!(out.iter().all(|&s| s == 0.0));
    assert!(celt.energy.iter().flatten().all(|&e| e == SILENT));
}

#[test]
fn the_time_frequency_changes_follow_table_60() {
    // With no bits to read, every band keeps its default: 0 for long frames, and the transient
    // row's for short blocks (tf_select 0, flag 0).
    let mut rd = RangeDecoder::new(&[]);
    rd.skip_to_end();
    assert_eq!(tf_decode(&mut rd, (0, BANDS), false, 3), [0; BANDS]);
    assert_eq!(tf_decode(&mut rd, (0, BANDS), true, 3), [3; BANDS]);
}

#[test]
fn hostile_frames_decode_to_bounded_audio() {
    let mut seed = 7u32;
    let mut celt = CeltDecoder::new(2);
    let mut out = vec![0.0; 2 * MAX_FRAME];
    for round in 0..300 {
        let len = 2 + round % 200;
        let frame: Vec<u8> = (0..len)
            .map(|_| {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                (seed >> 24) as u8
            })
            .collect();
        let n = [120, 240, 480, 960][round % 4];
        celt.set_stream_channels(1 + round % 2);
        celt.end = [13, 17, 19, 21][round % 4];
        let mut rd = RangeDecoder::new(&frame);
        celt.decode(&mut rd, n, &mut out, MAX_FRAME);
        assert!(out.iter().all(|s| s.is_finite()), "round {round}");
    }
}
