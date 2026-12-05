use super::*;

fn request(fs_khz: i32, payload_ms: usize, channels: usize) -> Request {
    Request {
        fs_khz,
        payload_ms,
        stream_channels: channels,
        api_channels: 2,
    }
}

#[test]
fn hostile_frames_decode_to_frames_of_the_right_length() {
    let mut seed = 11u32;
    let mut silk = SilkDecoder::default();
    let mut out = [vec![0i16; 2880], vec![0i16; 2880]];
    for round in 0..200 {
        let frame: Vec<u8> = (0..1 + round % 120)
            .map(|_| {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                (seed >> 24) as u8
            })
            .collect();
        let fs = [8, 12, 16][round % 3];
        let ms = [10, 20, 40, 60][round % 4];
        let req = request(fs, ms, 1 + round % 2);
        let mut rd = RangeDecoder::new(&frame);
        let mut done = 0;
        while done < ms * 48 {
            let [a, b] = &mut out;
            let n = silk.decode(
                &mut rd,
                &req,
                done == 0,
                round % 9 == 8,
                [&mut a[done..], &mut b[done..]],
            );
            assert_eq!(n, ms.min(20) * 48, "round {round}");
            done += n;
        }
    }
}

#[test]
fn a_reset_keeps_the_channel_counts() {
    let mut silk = SilkDecoder::default();
    let mut out = [vec![0i16; 960], vec![0i16; 960]];
    let [a, b] = &mut out;
    silk.decode(
        &mut RangeDecoder::new(&[0x55; 40]),
        &request(16, 20, 2),
        true,
        false,
        [a, b],
    );
    silk.reset();
    assert_eq!((silk.api_channels, silk.internal_channels), (2, 2));
    assert!(silk.channels.iter().all(|c| c.fs_khz == 0));
}
