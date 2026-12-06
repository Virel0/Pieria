use super::*;
use crate::{Decoder, Layout, Options};

/// A deterministic generator of numbers from −1 to 1.
pub(crate) struct Noise(u32);

impl Noise {
    pub(crate) fn new(seed: u32) -> Self {
        Self(seed | 1)
    }

    pub(crate) fn next(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        self.0 as f32 / u32::MAX as f32 * 2.0 - 1.0
    }
}

/// Planar test audio for `layout`: each full-bandwidth channel a tone of its own with some
/// noise, quiet for the first third and with a click every 10,000 samples; the LFE channel a
/// 60 Hz tone.
pub(crate) fn audio(layout: Layout, len: usize, rate: u32, seed: u32) -> Vec<f32> {
    let mut noise = Noise::new(seed);
    let mut out = vec![0f32; layout.channels() * len];
    for (c, channel) in out.chunks_exact_mut(len).enumerate() {
        let lfe = c == layout.full_bandwidth();
        let f = if lfe { 60.0 } else { 220.0 * (c + 1) as f32 } / rate as f32;
        for (i, s) in channel.iter_mut().enumerate() {
            let tone = 0.4 * (std::f32::consts::TAU * f * i as f32).sin();
            let click = if i % 10_000 < 40 { 0.5 } else { 0.0 };
            let level = if i < len / 3 { 0.01 } else { 1.0 };
            let extra = if lfe {
                0.0
            } else {
                0.05 * noise.next() + click * noise.next()
            };
            *s = level * (tone + extra);
        }
    }
    out
}

/// Encodes `samples` (planar, `len` per channel) and gives the frames.
pub(crate) fn encode(
    settings: Settings,
    samples: &[f32],
    len: usize,
    chunk: usize,
) -> Vec<Vec<u8>> {
    encode_on(settings, samples, len, chunk, Threads::ONE)
}

/// [`encode`] on `threads` threads.
pub(crate) fn encode_on(
    settings: Settings,
    samples: &[f32],
    len: usize,
    chunk: usize,
    threads: Threads,
) -> Vec<Vec<u8>> {
    let mut encoder = Encoder::with_threads(settings, &Limits::default(), threads).unwrap();
    let channels = settings.layout.channels();
    let mut frames = Vec::new();
    let mut at = 0;
    while at < len {
        let n = chunk.min(len - at);
        let mut part = Vec::with_capacity(n * channels);
        for c in 0..channels {
            part.extend_from_slice(&samples[c * len + at..c * len + at + n]);
        }
        let block = FloatBlock {
            sample_rate: settings.sample_rate,
            channels: channels as u8,
            len: n,
            samples: &part,
        };
        encoder
            .push(&block, |f| {
                frames.push(f.to_vec());
                Ok(())
            })
            .unwrap();
        at += n;
    }
    let count = encoder
        .finish(|f| {
            frames.push(f.to_vec());
            Ok(())
        })
        .unwrap();
    assert_eq!(count, frames.len() as u64);
    frames
}

/// Decodes every frame with dither off, checking each is whole and of the settings' layout,
/// and gives the planar audio.
pub(crate) fn decode(settings: &Settings, frames: &[Vec<u8>]) -> Vec<Vec<f32>> {
    let options = Options {
        dither: false,
        ..Options::default()
    };
    let mut decoder = Decoder::new(options);
    let channels = settings.layout.channels();
    let mut out = vec![Vec::new(); channels];
    for (i, frame) in frames.iter().enumerate() {
        assert_eq!(frame.len(), settings.frame_words(i as u64) * 2, "frame {i}");
        let (decoded, used) = decoder
            .decode(frame)
            .unwrap_or_else(|e| panic!("{settings:?} frame {i}: {e}"));
        assert_eq!(used, frame.len());
        assert_eq!(decoded.layout, settings.layout);
        assert_eq!(decoded.dialnorm, settings.dialnorm);
        for (c, o) in out.iter_mut().enumerate() {
            o.extend_from_slice(decoded.audio.channel(c).unwrap());
        }
    }
    out
}

/// The SNR in dB of `decoded` against `samples`, in the first `len` samples after the priming.
pub(crate) fn snr(samples: &[f32], len: usize, decoded: &[Vec<f32>]) -> f64 {
    let (mut signal, mut error) = (0f64, 0f64);
    for (c, d) in decoded.iter().enumerate() {
        let original = &samples[c * len..(c + 1) * len];
        for (a, b) in original.iter().zip(&d[PRIMING..]) {
            signal += f64::from(*a).powi(2);
            error += f64::from(a - b).powi(2);
        }
    }
    10.0 * (signal / error.max(1e-30)).log10()
}

fn settings(kind: Kind, rate: u32, acmod: u8, lfe: bool, bit_rate: u32) -> Settings {
    let mut s = Settings::new(kind, rate, Layout { acmod, lfe });
    s.bit_rate = bit_rate;
    s
}

#[test]
fn round_trips_through_the_decoder() {
    for kind in [Kind::Ac3, Kind::Eac3] {
        for (acmod, lfe, bit_rate) in [(1, false, 96_000), (2, false, 192_000), (7, true, 448_000)]
        {
            let s = settings(kind, 48_000, acmod, lfe, bit_rate);
            let len = 30_000;
            let samples = audio(s.layout, len, 48_000, 5);
            let frames = encode(s, &samples, len, 1000);
            assert_eq!(frames.len(), (len + PRIMING).div_ceil(FRAME_SAMPLES));
            let decoded = decode(&s, &frames);
            let snr = snr(&samples, len, &decoded);
            assert!(snr > 20.0, "{kind:?} {acmod} {snr}");
        }
    }
}

/// Every layout, sample rate and bit rate from the lowest to the highest gives frames that
/// decode, of the size the bit rate gives.
#[test]
fn every_layout_rate_and_bit_rate_decodes() {
    for kind in [Kind::Ac3, Kind::Eac3] {
        for rate in [32_000, 44_100, 48_000] {
            for acmod in 1..=7 {
                for lfe in [false, true] {
                    let top = match (kind, rate) {
                        (Kind::Ac3, _) => 640_000,
                        (Kind::Eac3, 32_000) => 680_000,
                        (Kind::Eac3, 44_100) => 940_000,
                        (Kind::Eac3, _) => 1_024_000,
                    };
                    for bit_rate in [MIN_BIT_RATE, 96_000, top] {
                        let s = settings(kind, rate, acmod, lfe, bit_rate);
                        let len = 5000;
                        let samples = audio(s.layout, len, rate, u32::from(acmod));
                        let frames = encode(s, &samples, len, 4096);
                        decode(&s, &frames);
                    }
                }
            }
        }
    }
}

#[test]
fn refuses_what_the_syntax_cannot_carry() {
    let limits = Limits::default();
    let bad = [
        settings(Kind::Ac3, 22_050, 2, false, 192_000),
        settings(Kind::Ac3, 48_000, 2, false, 100_000),
        settings(Kind::Ac3, 48_000, 0, false, 192_000),
        settings(Kind::Eac3, 48_000, 2, false, 31_999),
        settings(Kind::Eac3, 48_000, 2, false, 1_025_000),
    ];
    for s in bad {
        assert!(Encoder::new(s, &limits).is_err(), "{s:?}");
    }
    let mut s = settings(Kind::Eac3, 48_000, 2, false, 192_000);
    s.dialnorm = 0;
    assert!(Encoder::new(s, &limits).is_err());
    let mut encoder =
        Encoder::new(settings(Kind::Ac3, 48_000, 2, false, 192_000), &limits).unwrap();
    let block = FloatBlock {
        sample_rate: 48_000,
        channels: 1,
        len: 1,
        samples: &[0.0],
    };
    assert!(encoder.push(&block, |_| Ok(())).is_err());
}

/// The bytes don't depend on how the input was cut into blocks.
#[test]
fn blocks_of_any_length_give_the_same_frames() {
    let s = settings(Kind::Eac3, 44_100, 7, true, 448_000);
    let len = 20_000;
    let samples = audio(s.layout, len, 44_100, 9);
    let whole = encode(s, &samples, len, len);
    for chunk in [1, 1535, 1536, 1537, 7000] {
        assert_eq!(encode(s, &samples, len, chunk), whole, "{chunk}");
    }
}

/// Silence, full-scale square waves and samples that aren't numbers all make valid frames.
#[test]
fn extreme_input_makes_valid_frames() {
    let len = 8000;
    for kind in [Kind::Ac3, Kind::Eac3] {
        let s = settings(kind, 48_000, 7, true, MIN_BIT_RATE);
        let silence = vec![0f32; 6 * len];
        let square: Vec<f32> = (0..6 * len)
            .map(|i| if i / 37 % 2 == 0 { 1.0 } else { -1.0 })
            .collect();
        let odd: Vec<f32> = (0..6 * len)
            .map(|i| [f32::NAN, f32::INFINITY, -f32::INFINITY, 3.0, -1e30][i % 5])
            .collect();
        for samples in [silence, square, odd] {
            decode(&s, &encode(s, &samples, len, len));
        }
    }
}

/// Every thread count gives the same frames as one thread, however the input is cut.
#[test]
fn threads_give_the_same_frames() {
    let s = settings(Kind::Eac3, 48_000, 7, true, 448_000);
    let len = 3 * 32 * FRAME_SAMPLES + 700;
    let samples = audio(s.layout, len, 48_000, 4);
    let one = encode(s, &samples, len, 4096);
    for threads in [2, 3, 4, 7] {
        for chunk in [1000, 50_000] {
            let many = encode_on(s, &samples, len, chunk, Threads::new(threads));
            assert_eq!(many, one, "{threads} {chunk}");
        }
    }
}
