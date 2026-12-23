use super::*;
use crate::Decoder;
use crate::bits::Bits;
use pieria_headers::aac::parse_adts;

/// A test signal: a tone and noise, quiet for its first third, then a click; in a surround bed's
/// low-frequency channel, a 50 Hz tone alone.
fn signal(len: usize, rate: u32, channels: usize) -> Vec<f32> {
    let mut x = 0x1234_5678u32;
    let mut out = vec![0.0f32; len * channels];
    for c in 0..channels {
        for n in 0..len {
            x ^= x << 13;
            x ^= x >> 17;
            x ^= x << 5;
            let noise = (x >> 8) as f32 / (1u32 << 24) as f32 - 0.5;
            let t = n as f32 / rate as f32;
            let tone = (std::f32::consts::TAU * (440.0 + 110.0 * c as f32) * t).sin();
            let level = if n < len / 3 { 0.001 } else { 1.0 };
            let click = if n == 2 * len / 3 { 0.9 } else { 0.0 };
            out[c * len + n] = if matches!(channels, 6 | 8) && c + 1 == channels {
                level * 0.5 * (std::f32::consts::TAU * 50.0 * t).sin()
            } else {
                level * (0.3 * tone + 0.1 * noise) + click
            };
        }
    }
    out
}

/// Encodes planar `x` in blocks of `chunk` samples on `threads` threads.
fn encode(settings: Settings, x: &[f32], chunk: usize, threads: usize) -> Vec<Vec<u8>> {
    let channels = usize::from(settings.channels);
    let len = x.len() / channels;
    let mut encoder =
        Encoder::with_threads(settings, &Limits::default(), Threads::new(threads)).unwrap();
    let mut frames: Vec<Vec<u8>> = Vec::new();
    let mut at = 0;
    while at < len {
        let take = chunk.min(len - at);
        let block: Vec<f32> = (0..channels)
            .flat_map(|c| x[c * len + at..c * len + at + take].iter().copied())
            .collect();
        let block = FloatBlock {
            sample_rate: settings.sample_rate,
            channels: settings.channels,
            len: take,
            samples: &block,
        };
        encoder
            .push(&block, |f| {
                frames.push(f.to_vec());
                Ok(())
            })
            .unwrap();
        at += take;
    }
    let summary = encoder
        .finish(|f| {
            frames.push(f.to_vec());
            Ok(())
        })
        .unwrap();
    assert_eq!(summary.frames as usize, frames.len());
    assert_eq!(summary.samples as usize, len);
    assert_eq!(frames.len(), (len + DELAY).div_ceil(1024));
    frames
}

/// Decodes frames with the crate's decoder, planar.
fn decode(settings: &Settings, frames: &[Vec<u8>]) -> Vec<Vec<f32>> {
    let mut decoder =
        Decoder::from_audio_specific_config(&settings.audio_specific_config()).unwrap();
    let channels = usize::from(settings.channels);
    let mut out = vec![Vec::new(); channels];
    for f in frames {
        let b = decoder.decode(f).unwrap();
        assert_eq!(usize::from(b.channels), channels);
        for (c, o) in out.iter_mut().enumerate() {
            o.extend_from_slice(b.channel(c).unwrap());
        }
    }
    out
}

/// The SNR of the decoded stream against the input, over the samples after the first third.
fn snr(x: &[f32], y: &[Vec<f32>]) -> f64 {
    let channels = y.len();
    let len = x.len() / channels;
    let (mut signal, mut noise) = (0.0f64, 0.0f64);
    for (c, y) in y.iter().enumerate() {
        for n in len / 3..len {
            let a = f64::from(x[c * len + n]);
            let b = f64::from(y[n + DELAY]);
            signal += a * a;
            noise += (a - b) * (a - b);
        }
    }
    10.0 * (signal / noise.max(1e-30)).log10()
}

/// The first element of a raw data block: its type, its window sequence and, for a pair, its
/// M/S mask field.
fn first_element(frame: &[u8]) -> (u32, u32, Option<u32>) {
    let mut r = Bits::new(frame);
    let id = r.read(3).unwrap();
    r.read(4).unwrap();
    if id == 1 {
        assert_eq!(r.read(1).unwrap(), 1, "a common window");
        r.read(1).unwrap();
        let sequence = r.read(2).unwrap();
        r.read(1).unwrap();
        r.read(if sequence == 2 { 4 + 7 } else { 6 + 1 }).unwrap();
        (id, sequence, Some(r.read(2).unwrap()))
    } else {
        r.read(8 + 1).unwrap();
        (id, r.read(2).unwrap(), None)
    }
}

/// Bit rates as Constant, per channel, for each rate index: enough for 12 dB everywhere.
fn per_channel(rate: u32) -> u32 {
    if rate < 16_000 { 24_000 } else { 48_000 }
}

#[test]
fn every_rate_and_channel_count_decodes_to_the_input() {
    for &rate in &psycho::RATES {
        for channels in [1u8, 2, 3, 5, 6, 8] {
            let mut settings = Settings::new(rate, channels);
            settings.rate = Rate::Constant(per_channel(rate) * u32::from(channels));
            let len = 6 * 1024;
            let x = signal(len, rate, usize::from(channels));
            let frames = encode(settings, &x, 4096, 1);
            let y = decode(&settings, &frames);
            assert_eq!(y[0].len(), frames.len() * 1024);
            let snr = snr(&x, &y);
            assert!(snr > 12.0, "{rate} {channels}: {snr}");
            for f in &frames {
                assert!(8 * f.len() <= 6144 * usize::from(channels));
            }
        }
    }
}

#[test]
fn constant_bit_rates_keep_their_bits_and_average_ones_stay_under() {
    let x = signal(44_100, 44_100, 2);
    for kbps in [32, 128, 320] {
        for constant in [true, false] {
            let mut settings = Settings::new(44_100, 2);
            settings.rate = if constant {
                Rate::Constant(kbps * 1000)
            } else {
                Rate::Average(kbps * 1000)
            };
            let frames = encode(settings, &x, 4096, 1);
            let bits: u64 = frames.iter().map(|f| 8 * f.len() as u64).sum();
            let own: u64 = (0..frames.len() as u64)
                .map(|i| u64::from(settings.frame_bits(i)))
                .sum();
            // What the decoder's buffer keeps at the end is all that's short of the bit rate.
            let keep = u64::from(settings.most_bits() - settings.frame_bits(0));
            assert!(bits <= own, "{kbps} {constant}: {bits} {own}");
            if constant {
                assert!(bits + keep >= own, "{kbps}: {bits} {own}");
            }
        }
    }
}

#[test]
fn average_bit_rates_spend_their_bits() {
    // Steered towards a part-full buffer, frames take what the bit rate gives rather than
    // leaving it to a full buffer that can't keep it: the stream ends short of its bits by less
    // than half the buffer.
    let x = signal(6 * 44_100, 44_100, 2);
    for kbps in [64, 128, 192] {
        let mut settings = Settings::new(44_100, 2);
        settings.rate = Rate::Average(kbps * 1000);
        let frames = encode(settings, &x, 4096, 1);
        let bits: u64 = frames.iter().map(|f| 8 * f.len() as u64).sum();
        let own: u64 = (0..frames.len() as u64)
            .map(|i| u64::from(settings.frame_bits(i)))
            .sum();
        // All but what the buffer is steered to keep, and less than half of what it can.
        let keep = u64::from(settings.most_bits() - settings.frame_bits(0));
        assert!(
            bits <= own && own - bits < keep / 2,
            "{kbps}: {bits} {own} {keep}"
        );
    }
}

#[test]
fn higher_bit_rates_and_qualities_sound_closer() {
    let x = signal(44_100, 44_100, 2);
    let mut last = 0.0;
    for kbps in [48, 128, 256] {
        let mut settings = Settings::new(44_100, 2);
        settings.rate = Rate::Average(kbps * 1000);
        let snr = snr(&x, &decode(&settings, &encode(settings, &x, 4096, 1)));
        assert!(snr > last, "{kbps}: {snr} after {last}");
        last = snr;
    }
    let mut bytes = Vec::new();
    for quality in [0, 4, 9] {
        let mut settings = Settings::new(44_100, 2);
        settings.rate = Rate::Quality(quality);
        let frames = encode(settings, &x, 4096, 1);
        assert!(snr(&x, &decode(&settings, &frames)) > 10.0);
        bytes.push(frames.iter().map(Vec::len).sum::<usize>());
    }
    assert!(bytes[0] > bytes[1] && bytes[1] > bytes[2], "{bytes:?}");
}

#[test]
fn blocks_of_any_length_and_any_threads_make_the_same_bytes() {
    let x = signal(30_000, 48_000, 2);
    let settings = Settings::new(48_000, 2);
    let whole = encode(settings, &x, 30_000, 1);
    assert_eq!(encode(settings, &x, 1, 1), whole);
    assert_eq!(encode(settings, &x, 777, 3), whole);
    assert_eq!(encode(settings, &x, 4096, 8), whole);
}

#[test]
fn the_delay_is_what_the_decoder_shows() {
    // A click alone comes out DELAY samples later, at its peak.
    let mut x = vec![0.0f32; 20_000];
    x[5000] = 0.8;
    let settings = Settings::new(44_100, 1);
    let y = decode(&settings, &encode(settings, &x, 4096, 1));
    let peak = (0..y[0].len())
        .max_by(|&a, &b| y[0][a].abs().total_cmp(&y[0][b].abs()))
        .unwrap();
    assert_eq!(peak, 5000 + DELAY);
}

#[test]
fn clicks_switch_to_short_windows_and_tones_dont() {
    let settings = Settings::new(44_100, 1);
    let sequences = |x: &[f32]| -> Vec<u32> {
        encode(settings, x, 4096, 1)
            .iter()
            .map(|f| first_element(f).1)
            .collect()
    };
    // A tone's start from silence is an attack; nothing after it is.
    let tone: Vec<f32> = (0..20_000).map(|n| 0.3 * (n as f32 * 0.03).sin()).collect();
    assert!(sequences(&tone)[4..].iter().all(|&s| s == 0));
    let mut click = vec![0.0001f32; 20_000];
    click[10_000] = 0.9;
    let s = sequences(&click);
    let short = s.iter().position(|&q| q == 2).unwrap();
    assert_eq!(s[short - 1], 1);
    assert!(s[short..].contains(&3));
}

#[test]
fn equal_channels_code_as_mid_and_side() {
    let settings = Settings::new(44_100, 2);
    let tone: Vec<f32> = (0..20_000).map(|n| 0.3 * (n as f32 * 0.03).sin()).collect();
    let both: Vec<f32> = tone.iter().chain(&tone).copied().collect();
    let frames = encode(settings, &both, 4096, 1);
    // Past the first frame, every band is mid and side.
    assert!(frames[2..].iter().all(|f| first_element(f).2 == Some(2)));
    let x = signal(20_000, 44_100, 2);
    let frames = encode(settings, &x, 4096, 1);
    assert!(frames.iter().any(|f| first_element(f).2 != Some(2)));
}

#[test]
fn silence_overloads_and_nonsense_decode() {
    let len = 20_000;
    let mut x = vec![0.0f32; 2 * len];
    for (i, v) in x.iter_mut().enumerate().skip(len / 2) {
        *v = match i % 7 {
            0 => f32::NAN,
            1 => f32::INFINITY,
            2 => -1e9,
            _ => {
                if (i / 40) % 2 == 0 {
                    1.0
                } else {
                    -1.0
                }
            }
        };
    }
    for rate in [
        Rate::Constant(16_000),
        Rate::Constant(529_000),
        Rate::Quality(0),
    ] {
        let mut settings = Settings::new(44_100, 2);
        settings.rate = rate;
        let y = decode(&settings, &encode(settings, &x, 4096, 2));
        assert!(y.iter().flatten().all(|s| s.is_finite()));
    }
    // Silence alone: a few bytes a frame.
    let mut settings = Settings::new(44_100, 2);
    settings.rate = Rate::Quality(4);
    let frames = encode(settings, &vec![0.0; 2 * len], 4096, 1);
    assert!(
        frames.iter().all(|f| f.len() < 16),
        "{:?}",
        frames.iter().map(Vec::len).collect::<Vec<_>>()
    );
}

#[test]
fn adts_frames_carry_their_headers() {
    let settings = Settings::new(22_050, 2);
    let x = signal(10_000, 22_050, 2);
    let raw = encode(settings, &x, 4096, 1);
    let mut encoder = Encoder::new(settings, &Limits::default()).unwrap().adts();
    let mut frames = Vec::new();
    let block = FloatBlock {
        sample_rate: 22_050,
        channels: 2,
        len: 10_000,
        samples: &x,
    };
    encoder
        .push(&block, |f| {
            frames.push(f.to_vec());
            Ok(())
        })
        .unwrap();
    encoder
        .finish(|f| {
            frames.push(f.to_vec());
            Ok(())
        })
        .unwrap();
    assert_eq!(frames.len(), raw.len());
    for (f, r) in frames.iter().zip(&raw) {
        let h = parse_adts(f).unwrap();
        assert_eq!(h.frame_length, f.len());
        assert_eq!((h.sample_rate, h.channel_configuration), (22_050, 2));
        assert_eq!(&f[7..], &r[..]);
    }
}

#[test]
fn settings_the_encoder_cant_make_are_refused() {
    let limits = Limits::default();
    let mut s = Settings::new(44_100, 2);
    s.rate = Rate::Constant(600_000);
    assert!(Encoder::new(s, &limits).is_err());
    s.rate = Rate::Quality(10);
    assert!(Encoder::new(s, &limits).is_err());
    assert!(Encoder::new(Settings::new(44_000, 2), &limits).is_err());
    assert!(Encoder::new(Settings::new(44_100, 4), &limits).is_err());
    let tiny = Limits {
        max_allocation: 1000,
        ..Limits::default()
    };
    assert!(Encoder::new(Settings::new(44_100, 2), &tiny).is_err());
    let mut encoder = Encoder::new(Settings::new(44_100, 2), &limits).unwrap();
    let mono = FloatBlock {
        sample_rate: 44_100,
        channels: 1,
        len: 10,
        samples: &[0.0; 10],
    };
    assert!(encoder.push(&mono, |_| Ok(())).is_err());
}

#[test]
fn the_decoders_buffer_never_runs_dry() {
    // A square wave at low bit rates, which took the buffer 5 bits below empty when frames were
    // planned to the bit and written to the byte.
    let square: Vec<f32> = (0..44_100)
        .map(|n| if n / 200 % 2 == 0 { 0.8 } else { -0.8 })
        .collect();
    for (rate, constant) in [
        (8000, true),
        (16_000, true),
        (16_000, false),
        (64_000, true),
    ] {
        let mut settings = Settings::new(44_100, 1);
        settings.rate = if constant {
            Rate::Constant(rate)
        } else {
            Rate::Average(rate)
        };
        let keep = i64::from(settings.most_bits()) - i64::from(settings.frame_bits(0));
        let mut saved = 0i64;
        for (i, f) in encode(settings, &square, 4096, 1).iter().enumerate() {
            saved += i64::from(settings.frame_bits(i as u64)) - 8 * f.len() as i64;
            assert!(saved >= 0, "{rate} {constant}: frame {i} leaves {saved}");
            saved = saved.min(keep);
        }
    }
}

#[test]
fn a_block_whose_length_overflows_is_refused() {
    let mut encoder = Encoder::new(Settings::new(44_100, 2), &Limits::default()).unwrap();
    let block = FloatBlock {
        sample_rate: 44_100,
        channels: 2,
        len: usize::MAX / 2 + 1,
        samples: &[0.0; 4],
    };
    assert!(encoder.push(&block, |_| Ok(())).is_err());
}

/// Decaying bursts of noise, a new one every `period` samples, each falling by e every `decay`:
/// frames whose temporal noise shaping pays.
fn bursts(len: usize, channels: usize, period: usize, decay: f32) -> Vec<f32> {
    let mut x = 0x2468_ace1u32;
    let mut out = vec![0.0f32; len * channels];
    for c in 0..channels {
        for n in 0..len {
            x ^= x << 13;
            x ^= x >> 17;
            x ^= x << 5;
            let noise = (x >> 8) as f32 / (1u32 << 24) as f32 - 0.5;
            let at = (n + 211 * c) % period;
            out[c * len + n] = 1.6 * noise * (-(at as f32) / decay).exp();
        }
    }
    out
}

#[test]
fn bursts_decode_with_their_noise_shaped() {
    // The filters' data must go out with the lines they shaped: written without it, the decoder
    // takes what the prediction left for the lines, and the SNR falls to 2.5 dB at 44.1 kHz and
    // 3.9 dB at 8 kHz.
    for (rate, kbps, period, decay, floor) in
        [(44_100, 128, 3000, 60.0, 4.0), (8_000, 48, 1500, 40.0, 9.0)]
    {
        let mut settings = Settings::new(rate, 2);
        settings.rate = Rate::Average(kbps * 1000);
        let x = bursts(rate as usize * 2, 2, period, decay);
        let snr = snr(&x, &decode(&settings, &encode(settings, &x, 4096, 1)));
        assert!(snr > floor, "{rate}: {snr}");
    }
}

#[test]
fn starved_frames_carry_no_filter_above_their_bands() {
    // 8 kbit/s at 96 kHz gives a frame 85 bits on average, and a short frame's filters can take
    // 312. A filter the decoder stops at max_sfb before its first band filters nothing, so it
    // isn't written; frames that fit their budget never take the buffer below empty. At 64
    // kbit/s some frames keep their filters.
    let x = bursts(96_000, 1, 1500, 40.0);
    let rate = crate::ics::Rate::new(0).unwrap();
    let mut filtered = [0; 2];
    for (kbps, filtered) in [8, 64].into_iter().zip(&mut filtered) {
        let mut settings = Settings::new(96_000, 1);
        settings.rate = Rate::Constant(kbps * 1000);
        let keep = i64::from(settings.most_bits()) - i64::from(settings.frame_bits(0));
        let mut saved = 0i64;
        for (i, f) in encode(settings, &x, 4096, 1).iter().enumerate() {
            saved += i64::from(settings.frame_bits(i as u64)) - 8 * f.len() as i64;
            assert!(saved >= 0, "{kbps}: frame {i} leaves {saved}");
            saved = saved.min(keep);
            let mut bits = Bits::new(f);
            assert_eq!(bits.read(3).unwrap(), 0);
            bits.read(4).unwrap();
            let mut channel = crate::ics::Channel::default();
            channel.read(&mut bits, &rate, None).unwrap();
            let bands = channel.info.bands(&rate).len() - 1;
            for start in channel.tns.starts(bands) {
                let top = channel.info.max_sfb;
                assert!(start < top, "{kbps}: frame {i}: {start} {top}");
                *filtered += 1;
            }
        }
    }
    assert!(filtered[1] > 0, "{filtered:?}");
}

/// A sung vowel's harmonics of 140 Hz with vibrato up to 3.9 kHz, the same in both channels,
/// over noise falling 6 dB an octave from 300 Hz, from a source of `noise` amplitude shared by
/// the channels and half that in each alone: breath, and music's highs.
fn vowel(len: usize, rate: u32, noise: f32) -> Vec<f32> {
    let mut x = 0x0bad_5eedu32;
    let mut next = move || {
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        (x >> 8) as f32 / (1u32 << 24) as f32 - 0.5
    };
    let tau = std::f32::consts::TAU;
    let mut out = vec![0.0f32; 2 * len];
    let (mut shared, mut owns) = (0.0f32, [0.0f32; 2]);
    for n in 0..len {
        let t = n as f32 / rate as f32;
        // Vibrato: 5 Hz, 2% either way.
        let phase = tau * 140.0 * (t - 0.02 / (tau * 5.0) * (tau * 5.0 * t).cos());
        let sung: f32 = (1..=28)
            .map(|h| 0.15 / (h as f32).sqrt() * (phase * h as f32 + h as f32).sin())
            .sum();
        shared = 0.96 * shared + noise * next();
        for (c, own) in owns.iter_mut().enumerate() {
            *own = 0.96 * *own + 0.5 * noise * next();
            out[c * len + n] = sung + shared + *own;
        }
    }
    out
}

/// The share of (frame, band) cells from `from` to `to` hertz, of a long transform every 1024
/// samples after the first half second, where decoded `y` falls 8 dB or more below input `x`.
fn lost(x: &[f32], y: &[Vec<f32>], rate: u32, (from, to): (f64, f64)) -> f64 {
    let len = x.len() / y.len();
    let index = psycho::RATES.iter().position(|&r| r == rate).unwrap();
    let line = |hz: f64| (hz / (f64::from(rate) / 2.0) * 1024.0) as usize;
    let bands: Vec<(usize, usize)> = psycho::model(index)
        .long
        .ranges
        .iter()
        .copied()
        .filter(|&(lo, hi)| lo >= line(from) && hi <= line(to))
        .collect();
    assert!(bands.len() >= 3);
    let mut transform = Transform::default();
    let (mut a, mut b) = ([0.0f32; 1024], [0.0f32; 1024]);
    let (mut cells, mut holes) = (0, 0);
    for (c, y) in y.iter().enumerate() {
        let x = &x[c * len..(c + 1) * len];
        for start in (rate as usize / 2..len - 2048).step_by(1024) {
            transform.long(&x[start..start + 2048], LONG, &mut a);
            transform.long(&y[start + DELAY..start + DELAY + 2048], LONG, &mut b);
            for &(lo, hi) in &bands {
                let e = |v: &[f32]| v[lo..hi].iter().map(|v| v * v).sum::<f32>();
                cells += 1;
                holes += usize::from(e(&b) < e(&a) * 10f32.powf(-0.8));
            }
        }
    }
    holes as f64 / cells as f64
}

#[test]
fn breath_above_a_sung_vowel_keeps_its_level_at_64_kbits() {
    // Coded rather than sent as noise bands, the bands from 4 to 11 kHz fell 8 dB or more below
    // the input in 25% and 31% of frames (from 8 kHz, 82% and 89%).
    for noise in [0.2, 0.4] {
        let mut settings = Settings::new(48_000, 2);
        settings.rate = Rate::Average(64_000);
        let x = vowel(3 * 48_000, 48_000, noise);
        let y = decode(&settings, &encode(settings, &x, 4096, 1));
        let share = lost(&x, &y, 48_000, (4000.0, 11_000.0));
        assert!(share < 0.05, "{noise}: {share}");
    }
}

#[test]
fn average_bit_rates_end_with_their_buffer_spent() {
    // Steered to keep 30% of what it can, the buffer used to end the stream that far short of
    // its bits; the last frames now share out what it saved.
    let x = signal(6 * 44_100, 44_100, 2);
    for kbps in [64, 128, 192] {
        let mut settings = Settings::new(44_100, 2);
        settings.rate = Rate::Average(kbps * 1000);
        let frames = encode(settings, &x, 4096, 1);
        let bits: u64 = frames.iter().map(|f| 8 * f.len() as u64).sum();
        let own: u64 = (0..frames.len() as u64)
            .map(|i| u64::from(settings.frame_bits(i)))
            .sum();
        let keep = u64::from(settings.most_bits() - settings.frame_bits(0));
        assert!(
            bits <= own && own - bits < keep / 10,
            "{kbps}: {bits} {own} {keep}"
        );
    }
}

/// A raw data block's channel pair, read back as the decoder's reader leaves it: both channels,
/// their book, scale factor or noise energy of each band in place.
fn read_pair(frame: &[u8], rate: &crate::ics::Rate) -> [crate::ics::Channel; 2] {
    let mut bits = Bits::new(frame);
    assert_eq!(bits.read(3).unwrap(), 1, "a channel pair");
    bits.read(4).unwrap();
    assert!(bits.bit().unwrap(), "a common window");
    let info = crate::ics::Info::read(&mut bits, rate).unwrap();
    if bits.read(2).unwrap() == 1 {
        bits.skip(info.group_count * info.max_sfb).unwrap();
    }
    let mut pair = [
        crate::ics::Channel::default(),
        crate::ics::Channel::default(),
    ];
    for c in &mut pair {
        c.read(&mut bits, rate, Some(info)).unwrap();
    }
    pair
}

#[test]
fn noise_bands_decode_at_the_energy_of_the_input() {
    // Each noise band from 5 to 8 kHz of a frame of long windows, transformed back from the
    // decoder's output with the frame's window, against the same band of the input's
    // transform: the energy the decoder gives noise energy n, 2^((n - 190) / 2)
    // (`docs/observations/aac-decoding.md`), is the input's, to within half of n's 1.5 dB step.
    // 518 bands came out 0.37 dB off on average, 0.75 at most.
    let mut settings = Settings::new(48_000, 2);
    settings.rate = Rate::Average(64_000);
    // Six seconds: coding more of the highs at 64 kbit/s, the encoder sends fewer of these bands
    // as noise, 286 in three.
    let len = 6 * 48_000;
    // Scaled under full scale, as the encoder clips what's past it.
    let x: Vec<f32> = vowel(len, 48_000, 0.4).iter().map(|v| 0.4 * v).collect();
    let frames = encode(settings, &x, 4096, 1);
    let y = decode(&settings, &frames);
    let rate = crate::ics::Rate::new(3).unwrap();
    let mut transform = Transform::default();
    let (mut a, mut b) = ([0.0f32; 1024], [0.0f32; 1024]);
    let db = |v: f64| 10.0 * v.log10();
    let (mut count, mut error, mut worst) = (0usize, 0.0f64, 0.0f64);
    for (i, frame) in frames.iter().enumerate().skip(1) {
        if i * 1024 + 1024 > len {
            break;
        }
        let pair = read_pair(frame, &rate);
        for (c, channel) in pair.iter().enumerate() {
            if channel.info.short() {
                continue;
            }
            let from = (i - 1) * 1024;
            let sequence = channel.info.sequence;
            transform.long(&x[c * len + from..c * len + from + 2048], sequence, &mut a);
            transform.long(&y[c][from + DELAY..from + DELAY + 2048], sequence, &mut b);
            for band in 0..channel.info.max_sfb {
                let (lo, hi) = (
                    usize::from(rate.long[band]),
                    usize::from(rate.long[band + 1]),
                );
                if channel.books[0][band] != 13 || lo < 214 || hi > 342 {
                    continue;
                }
                let e = |v: &[f32]| v[lo..hi].iter().map(|&v| f64::from(v * v)).sum::<f64>();
                let written = 2f64.powf(f64::from(channel.values[0][band] - 190) / 2.0);
                // The decoder's lines are the ones it was told to make.
                assert!(
                    (db(e(&b)) - db(written)).abs() < 0.01,
                    "frame {i} band {band}"
                );
                let d = db(e(&b)) - db(e(&a));
                (count, error, worst) = (count + 1, error + d.abs(), worst.max(d.abs()));
            }
        }
    }
    assert!(count >= 500, "{count} noise bands");
    let mean = error / count as f64;
    assert!(
        mean < 0.5 && worst <= 0.76,
        "{count}: mean {mean} worst {worst}"
    );
}

/// A bass at 50 Hz, 0.5 of full scale, under a hiss from 4 kHz up whose level pulses 40 times a
/// second, as a voice's sibilants do: white noise twice differenced (rising 12 dB an octave),
/// times sin^4 of the pulse's phase, the same in both channels.
fn bass_and_sibilant(len: usize, rate: u32) -> Vec<f32> {
    let mut x = 0x5eed_1234u32;
    let mut next = move || {
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        (x >> 8) as f32 / (1u32 << 24) as f32 - 0.5
    };
    let tau = std::f32::consts::TAU;
    let mut out = vec![0.0f32; 2 * len];
    let (mut a, mut b) = (0.0f32, 0.0f32);
    for n in 0..len {
        let t = n as f32 / rate as f32;
        let w = next();
        let hiss = w - 2.0 * a + b;
        (b, a) = (a, w);
        let pulse = (tau / 2.0 * 40.0 * t).sin().powi(4);
        let v = 0.5 * (tau * 50.0 * t).sin() + 0.05 * pulse * hiss;
        out[n] = v;
        out[len + n] = v;
    }
    out
}

/// The SNR of decoded `y`'s first channel against input `x`'s over the long-window lines
/// `lines`, every frame after the first half second at 48 kHz, dB.
fn lines_snr(x: &[f32], y: &[Vec<f32>], lines: std::ops::Range<usize>) -> f64 {
    let len = x.len() / y.len();
    let mut transform = Transform::default();
    let (mut a, mut b) = ([0.0f32; 1024], [0.0f32; 1024]);
    let (mut signal, mut noise) = (0.0f64, 0.0f64);
    for start in (24_000..len - 2048).step_by(1024) {
        transform.long(&x[start..start + 2048], LONG, &mut a);
        transform.long(&y[0][start + DELAY..start + DELAY + 2048], LONG, &mut b);
        for l in lines.clone() {
            signal += f64::from(a[l] * a[l]);
            noise += f64::from((a[l] - b[l]) * (a[l] - b[l]));
        }
    }
    10.0 * (signal / noise).log10()
}

#[test]
fn highs_over_a_loud_bass_get_their_share_at_64_kbits() {
    // With the masks' full weight and low-band offset, the bass took 26.5 dB of SNR and the
    // hiss from 4 to 11 kHz 3.7 dB, sent mostly as noise bands that lose its pulsing; at half of
    // them, 11.4 and 5.0 dB.
    let mut settings = Settings::new(48_000, 2);
    settings.rate = Rate::Average(64_000);
    let x = bass_and_sibilant(3 * 48_000, 48_000);
    let y = decode(&settings, &encode(settings, &x, 4096, 1));
    let (bass, highs) = (lines_snr(&x, &y, 0..8), lines_snr(&x, &y, 171..469));
    assert!(highs > 4.0 && (8.0..20.0).contains(&bass), "{highs} {bass}");
}

#[test]
fn an_encoder_numbered_from_a_later_frame_writes_the_frames_its_samples_need() {
    let settings = Settings::new(48_000, 2);
    let len = 10_000;
    let x = signal(len, 48_000, 2);
    let block = FloatBlock {
        sample_rate: 48_000,
        channels: 2,
        len,
        samples: &x,
    };
    let mut encoder = Encoder::new(settings, &Limits::default())
        .unwrap()
        .numbered_from(3 * BATCH as u64);
    let mut frames: Vec<Vec<u8>> = Vec::new();
    let mut keep = |f: &[u8]| {
        frames.push(f.to_vec());
        Ok(())
    };
    encoder.push(&block, &mut keep).unwrap();
    let summary = encoder.finish(&mut keep).unwrap();
    // As many as an encoder numbered from 0 writes for them: every sample after the delay.
    assert_eq!(frames.len(), (len + DELAY).div_ceil(1024));
    assert_eq!(summary.frames as usize, frames.len());
    let decoded = decode(&settings, &frames);
    let snr = snr(&x, &decoded);
    assert!(snr > 12.0, "{snr}");
}

#[test]
fn a_numbered_encoder_keeps_its_adts_headers_asked_for_before_or_after() {
    let settings = Settings::new(48_000, 2);
    let x = signal(10_000, 48_000, 2);
    let block = FloatBlock {
        sample_rate: 48_000,
        channels: 2,
        len: 10_000,
        samples: &x,
    };
    let new = || Encoder::new(settings, &Limits::default()).unwrap();
    for encoder in [
        new().adts().numbered_from(32),
        new().numbered_from(32).adts(),
    ] {
        let mut encoder = encoder;
        let mut frames: Vec<Vec<u8>> = Vec::new();
        let mut keep = |f: &[u8]| {
            frames.push(f.to_vec());
            Ok(())
        };
        encoder.push(&block, &mut keep).unwrap();
        encoder.finish(&mut keep).unwrap();
        assert_eq!(frames.len(), (10_000 + DELAY).div_ceil(1024));
        for f in &frames {
            let h = parse_adts(f).unwrap();
            assert_eq!(h.frame_length, f.len());
            assert_eq!((h.sample_rate, h.channel_configuration), (48_000, 2));
        }
    }
}

#[test]
fn a_frame_number_past_any_stream_neither_overflows_nor_panics() {
    // 44.1 kHz at 128 kbit/s: 2,972 or 2,973 bits a frame, whatever its number.
    let mut settings = Settings::new(44_100, 2);
    settings.rate = Rate::Average(128_000);
    for index in [0, 1 << 40, u64::MAX / 1024, u64::MAX / 2, u64::MAX - 1] {
        let bits = settings.frame_bits(index);
        assert!((2_972..=2_973).contains(&bits), "{index}: {bits}");
    }
    let x = signal(3_000, 44_100, 2);
    let block = FloatBlock {
        sample_rate: 44_100,
        channels: 2,
        len: 3_000,
        samples: &x,
    };
    for first in [u64::MAX / 1024, u64::MAX - 2] {
        let mut encoder = Encoder::new(settings, &Limits::default())
            .unwrap()
            .numbered_from(first);
        let mut frames = 0;
        encoder
            .push(&block, |_| {
                frames += 1;
                Ok(())
            })
            .unwrap();
        let summary = encoder
            .finish(|_| {
                frames += 1;
                Ok(())
            })
            .unwrap();
        assert_eq!(summary.frames, frames);
        assert!(frames >= 1, "{first}");
    }
}
