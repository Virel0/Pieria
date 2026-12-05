use super::*;

const NO_DELTA: Delta = Delta {
    segments: 0,
    offset: [0; 8],
    len: [0; 8],
    ba: [0; 8],
};

fn params() -> Params {
    // ffmpeg's encoder and the specification's typical codes: sdcycod 2, fdcycod 1, sgaincod 1,
    // dbpbcod 2, floorcod 7 at 48 kHz.
    Params::new([2, 1, 1, 2, 7], 0)
}

fn channel<'a>(exponents: &'a [u8; BINS], end: usize, snr: i32) -> Channel<'a> {
    Channel {
        exponents,
        start: 0,
        end,
        fast_gain: FAST_GAIN_4,
        snr_offset: snr,
        leak: None,
        delta: &NO_DELTA,
    }
}

const FAST_GAIN_4: i32 = 0x280;

#[test]
fn log_addition() {
    assert_eq!(log_add(1000, 1000), 1064);
    assert_eq!(log_add(1000, 0), 1000);
    assert_eq!(log_add(0, 1000), 1000);
    assert_eq!(log_add(100, 120), 120 + LOG_ADD[10]);
}

#[test]
fn low_frequency_compensation() {
    assert_eq!(low_compensation(0, 100, 356, 3), 384);
    assert_eq!(low_compensation(0, 100, 356, 10), 320);
    assert_eq!(low_compensation(200, 300, 100, 3), 136);
    assert_eq!(low_compensation(30, 300, 100, 3), 0);
    assert_eq!(low_compensation(200, 100, 300, 3), 200);
    assert_eq!(low_compensation(200, 0, 0, 20), 72);
}

#[test]
fn silence_gets_no_bits_and_loud_bins_get_many() {
    let quiet = [24u8; BINS];
    let mut bap = [9u8; BINS];
    allocate(&params(), &channel(&quiet, 253, 0), &mut bap).unwrap();
    assert!(bap[..253].iter().all(|&b| b == 0));
    assert!(
        bap[253..].iter().all(|&b| b == 9),
        "bins past the end are left alone"
    );

    let mut loud = [24u8; BINS];
    loud[100] = 0;
    allocate(&params(), &channel(&loud, 253, 0), &mut bap).unwrap();
    assert!(
        bap[100] >= 5 && bap[100] > bap[90] && bap[100] > bap[110],
        "{}",
        bap[100]
    );
    // A higher SNR offset only adds bits.
    let mut more = [0u8; BINS];
    allocate(&params(), &channel(&loud, 253, 400), &mut more).unwrap();
    assert!(more[..253].iter().zip(&bap[..253]).all(|(m, b)| m >= b));
}

#[test]
fn delta_moves_the_mask_by_six_db_steps() {
    let mut mask = [0i32; BANDS];
    let delta = Delta {
        segments: 2,
        offset: [3, 1, 0, 0, 0, 0, 0, 0],
        len: [2, 1, 0, 0, 0, 0, 0, 0],
        ba: [7, 0, 0, 0, 0, 0, 0, 0],
    };
    apply_delta(&delta, &mut mask).unwrap();
    assert_eq!(&mask[..8], &[0, 0, 0, 512, 512, 0, -512, 0]);
    let past = Delta {
        segments: 1,
        offset: [40, 0, 0, 0, 0, 0, 0, 0],
        len: [15, 0, 0, 0, 0, 0, 0, 0],
        ba: [4, 0, 0, 0, 0, 0, 0, 0],
    };
    let mut mask = [0i32; BANDS];
    assert_eq!(apply_delta(&past, &mut mask), Err(DELTA_PAST_BANDS));
}

#[test]
fn an_lfe_channel_and_a_coupling_channel_allocate() {
    let mut exps = [24u8; BINS];
    exps[..7].copy_from_slice(&[2, 3, 3, 4, 6, 8, 9]);
    let mut bap = [0u8; BINS];
    allocate(&params(), &channel(&exps, 7, 0), &mut bap).unwrap();
    assert!(bap[0] > 0 && bap[7..].iter().all(|&b| b == 0));

    exps[37..253].fill(5);
    let cpl = Channel {
        start: 37,
        leak: Some((768, 768)),
        ..channel(&exps, 253, 0)
    };
    let mut bap = [0u8; BINS];
    allocate(&params(), &cpl, &mut bap).unwrap();
    assert!(bap[..37].iter().all(|&b| b == 0) && bap[37..253].iter().all(|&b| b > 0));
}
