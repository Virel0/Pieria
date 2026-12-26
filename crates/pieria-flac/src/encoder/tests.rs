use super::*;

/// A few seconds of two tones, planar, `len` samples per channel.
fn stereo(len: usize) -> Vec<i32> {
    let tone = |f: f64| {
        (0..len)
            .map(move |i| (9000.0 * (f * i as f64 / 44100.0 * std::f64::consts::TAU).sin()) as i32)
    };
    tone(440.0).chain(tone(554.0)).collect()
}

fn block(samples: &[i32], len: usize) -> Block<'_> {
    Block {
        sample_rate: 44_100,
        bits_per_sample: 16,
        channels: 2,
        len,
        samples,
    }
}

/// Every frame `encoder` hands out for `blocks`, and the final STREAMINFO.
fn encode(settings: Settings, blocks: &[Vec<i32>]) -> Encoded {
    encode_on(settings, blocks, Threads::ONE)
}

/// Frames, each with its first sample and its length, and the final STREAMINFO.
type Encoded = (Vec<(Vec<u8>, u64, u32)>, StreamInfo);

/// [`encode`] on `threads` threads.
fn encode_on(settings: Settings, blocks: &[Vec<i32>], threads: Threads) -> Encoded {
    let mut encoder = Encoder::with_threads(settings, &Limits::default(), threads).unwrap();
    let mut frames = Vec::new();
    let mut keep = |f: Frame<'_>| {
        frames.push((f.data.to_vec(), f.first_sample, f.samples));
        Ok(())
    };
    for b in blocks {
        encoder.push(&block(b, b.len() / 2), &mut keep).unwrap();
    }
    let info = encoder.finish(&mut keep).unwrap();
    (frames, info)
}

/// `samples`, planar, cut into blocks of `len` per channel.
fn cut(samples: &[i32], len: usize) -> Vec<Vec<i32>> {
    let (left, right) = samples.split_at(samples.len() / 2);
    left.chunks(len)
        .zip(right.chunks(len))
        .map(|(l, r)| [l, r].concat())
        .collect()
}

#[test]
fn blocks_of_any_length_make_the_same_frames() {
    let audio = stereo(10_000);
    let settings = Settings::new(44_100, 2, 16);
    let whole = encode(settings, std::slice::from_ref(&audio));
    for len in [1, 100, 4095, 4096, 4097, 9999] {
        assert_eq!(
            encode(settings, &cut(&audio, len)),
            whole,
            "blocks of {len}"
        );
    }
    let (frames, info) = whole;
    let numbers: Vec<_> = frames.iter().map(|(_, first, n)| (*first, *n)).collect();
    assert_eq!(numbers, [(0, 4096), (4096, 4096), (8192, 1808)]);
    let sizes = frames.iter().map(|(f, _, _)| f.len() as u32);
    assert_eq!(info.min_frame_size, sizes.clone().min());
    assert_eq!(info.max_frame_size, sizes.max());
    assert_eq!(info.total_samples, Some(10_000));
    assert_eq!((info.min_block_size, info.max_block_size), (4096, 4096));
}

#[test]
fn the_md5_covers_the_audio_as_rfc_9639_says() {
    let audio = stereo(5000);
    let (_, info) = encode(Settings::new(44_100, 2, 16), std::slice::from_ref(&audio));
    let mut md5 = Md5::new();
    let mut bytes = Vec::new();
    for i in 0..5000 {
        bytes.extend_from_slice(&(audio[i] as i16).to_le_bytes());
        bytes.extend_from_slice(&(audio[5000 + i] as i16).to_le_bytes());
    }
    md5.update(&bytes);
    assert_eq!(info.md5, md5.finish());
}

#[test]
fn nothing_encoded_gives_no_frames() {
    let (frames, info) = encode(Settings::new(44_100, 2, 16), &[]);
    assert!(frames.is_empty());
    assert_eq!((info.total_samples, info.min_frame_size), (None, None));
    assert_eq!(info.md5, Md5::new().finish());
}

#[test]
fn blocks_that_dont_match_are_refused() {
    let mut encoder = Encoder::new(Settings::new(44_100, 2, 16), &Limits::default()).unwrap();
    let samples = [0i32; 20];
    let none = |_: Frame<'_>| Ok(());
    let mut b = block(&samples, 10);
    b.sample_rate = 48_000;
    assert!(encoder.push(&b, none).is_err());
    let mut b = block(&samples, 10);
    b.bits_per_sample = 24;
    assert!(encoder.push(&b, none).is_err());
    // Says more samples than it holds.
    assert!(encoder.push(&block(&samples, 11), none).is_err());
    let loud = [0, 0, 0, 1 << 15];
    assert!(encoder.push(&block(&loud, 2), none).is_err());
    let quiet = [0, 0, 0, -(1 << 15)];
    assert!(encoder.push(&block(&quiet, 2), none).is_ok());
}

#[test]
fn bad_settings_and_tight_limits_are_refused() {
    let tight = Limits {
        max_allocation: 1000,
        ..Limits::default()
    };
    assert!(Encoder::new(Settings::new(44_100, 2, 16), &tight).is_err());
    assert!(Encoder::new(Settings::new(44_100, 9, 16), &Limits::default()).is_err());
}

#[test]
fn an_error_from_the_caller_stops_the_push() {
    let mut encoder = Encoder::new(Settings::new(44_100, 2, 16), &Limits::default()).unwrap();
    let audio = stereo(5000);
    let refuse = |_: Frame<'_>| {
        Err(Error::Read {
            at: 0,
            kind: std::io::ErrorKind::Other,
        })
    };
    assert!(encoder.push(&block(&audio, 5000), refuse).is_err());
}

#[test]
fn an_encoder_numbered_from_a_later_frame_makes_the_whole_streams_frames() {
    let samples = stereo(10 * 4096 + 100);
    let settings = Settings::new(44_100, 2, 16);
    let (whole, _) = encode(settings, std::slice::from_ref(&samples));
    let len = samples.len() / 2;
    let from = 7;
    let rest: Vec<i32> = samples
        .chunks(len)
        .flat_map(|c| c[from * 4096..].to_vec())
        .collect();
    let mut frames = Vec::new();
    let mut keep = |f: Frame<'_>| {
        frames.push(f.data.to_vec());
        Ok(())
    };
    let mut encoder = Encoder::new(settings, &Limits::default())
        .unwrap()
        .numbered_from(from as u32);
    encoder
        .push(&block(&rest, rest.len() / 2), &mut keep)
        .unwrap();
    encoder.finish(&mut keep).unwrap();
    let whole: Vec<Vec<u8>> = whole.into_iter().map(|(data, ..)| data).collect();
    assert!(frames == whole[from..]);
    assert!(frames[0] != whole[0]);
}

#[test]
fn threads_give_the_same_frames_and_streaminfo() {
    let settings = Settings::new(44_100, 2, 16);
    for len in [0, 1, 4096, 4097, 3 * 4096 * 8 + 5, 70 * 4096] {
        let blocks = cut(&stereo(len), 10_000);
        let one = encode(settings, &blocks);
        for threads in [2, 3, 4, 40] {
            let many = encode_on(settings, &blocks, Threads::new(threads));
            assert!(many == one, "{threads} threads, {len} samples");
        }
    }
}

#[test]
fn eight_threads_of_stereo_ask_for_under_8_mib() {
    let limits = Limits {
        max_allocation: 8 << 20,
        ..Limits::default()
    };
    let settings = Settings::new(44_100, 2, 24);
    assert!(Encoder::with_threads(settings, &limits, Threads::new(8)).is_ok());
}
