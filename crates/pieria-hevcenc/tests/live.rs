//! Streams made as fast as they are played: they decode to the encoder's reconstruction on any
//! number of threads, a decoder's buffer doesn't run empty on them, no settings trip them up, and
//! the usual speed stays as it was.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    reason = "a test stops at the first surprise"
)]

mod common;

use common::{decoded, joined, moving};
use pieria_core::{Error, Limits, Threads};
use pieria_hevcenc::{Coded, Frame, Rate, Settings, Speed, encode};

fn settings(size: [u32; 2], depth: u8, [target, most, buffer]: [u64; 3]) -> Settings {
    Settings {
        width: size[0],
        height: size[1],
        bit_depth: depth,
        frame_rate: (25, 1),
        rate: Rate::Bits {
            target,
            most,
            buffer,
        },
        between: 3,
        reconstruction: true,
        sample_aspect_ratio: None,
    }
}

/// Every frame of `raw` coded on `threads` threads at `speed`, if one is set.
fn encoded(
    settings: Settings,
    speed: Option<Speed>,
    threads: usize,
    raw: &[u8],
) -> Result<Vec<Coded>, Error> {
    let bytes = if settings.bit_depth > 8 { 2 } else { 1 };
    let luma = (settings.width * settings.height) as usize * bytes;
    let (threads, limits) = (Threads::new(threads), Limits::default());
    let mut coded = Vec::new();
    encode(settings, threads, &limits, |encoder| {
        if let Some(speed) = speed {
            encoder.set_speed(speed)?;
        }
        for frame in raw.chunks_exact(luma * 3 / 2) {
            let (y, uv) = frame.split_at(luma);
            encoder.push(&Frame { y, uv }, false)?;
            coded.extend(std::iter::from_fn(|| encoder.take()));
        }
        encoder.finish()?;
        coded.extend(std::iter::from_fn(|| encoder.take()));
        Ok(())
    })?;
    Ok(coded)
}

/// `raw` coded live, once it decodes to what the encoder says and is the same on other threads.
fn live(settings: Settings, raw: &[u8], what: &str) -> Vec<Coded> {
    let coded = encoded(settings, Some(Speed::Live), 1, raw).unwrap();
    let (stream, frames) = joined(&coded);
    assert!(decoded(&stream) == frames, "{what}: the decoder differs");
    for threads in [2, 7] {
        let other = encoded(settings, Some(Speed::Live), threads, raw).unwrap();
        assert!(other == coded, "{what} on {threads} threads");
    }
    coded
}

/// The least a decoder's buffer holds over `coded`, in bits: it takes in `most` bits a second
/// up to `buffer`, starts nine tenths full, and gives up each picture's bits as it is decoded
/// (ITU-T H.265, annex C, for a stream of a constant frame rate).
fn least_held(coded: &[Coded], [most, buffer]: [u64; 2], fps: f64) -> f64 {
    let (mut held, mut least) = (0.9 * buffer as f64, f64::MAX);
    for c in coded {
        held -= 8.0 * c.data.len() as f64;
        least = least.min(held);
        held = (held.max(0.0) + most as f64 / fps).min(buffer as f64);
    }
    least
}

#[test]
fn live_streams_decode_as_reconstructed_on_any_number_of_threads() {
    let cases = [
        ("pan", [96, 64], 8, 40_000),
        ("cuts", [96, 64], 8, 120_000),
        ("noise", [64, 48], 8, 30_000),
        ("fast", [136, 72], 8, 400_000),
        ("parts", [72, 136], 10, 80_000),
        ("pan", [200, 88], 10, 900_000),
    ];
    for (kind, size, depth, target) in cases {
        let s = settings(size, depth, [target, 2 * target, 2 * target]);
        let coded = live(s, &moving(kind, size, depth, 14), kind);
        assert_eq!(coded.len(), 14);
    }
}

#[test]
fn a_decoders_buffer_never_runs_empty_on_a_live_stream() {
    let size = [176, 144];
    for depth in [8, 10] {
        // As `rate.rs` has them: what nothing predicts, new scenes, and noise after stillness.
        let mut late = moving("still", size, depth, 12);
        late.extend(moving("noise", size, depth, 18));
        let clips = [
            ("noise", moving("noise", size, depth, 30), 100_000),
            ("cuts", moving("cuts", size, depth, 30), 100_000),
            ("late noise", late, 400_000),
        ];
        for (kind, raw, rate) in clips {
            let coded = live(settings(size, depth, [rate, rate, 2 * rate]), &raw, kind);
            let least = least_held(&coded, [rate, 2 * rate], 25.0);
            assert!(least >= 0.0, "{kind} at {depth} bits: {least} bits short");
        }
    }
}

#[test]
fn a_live_stream_takes_fades_and_a_dark_scene() {
    let size = [176, 144];
    let mut raw = moving("pan", size, 8, 24);
    for (f, frame) in raw.chunks_mut(176 * 144 * 3 / 2).enumerate() {
        for v in frame {
            *v = (u32::from(*v) * (24 - f as u32) / 24) as u8;
        }
    }
    raw.extend(vec![16; 6 * 176 * 144 * 3 / 2]);
    live(settings(size, 8, [200_000; 3]), &raw, "a fade");
}

#[test]
fn no_settings_trip_a_live_stream_up() {
    let far = 1 << 40;
    let rates = [[1, 1, 1], [1, far, far], [far; 3], [50_000, 50_000, 1]];
    for (size, depth) in [([16, 16], 8), ([18, 66], 10), ([130, 16], 8)] {
        let raw = moving("fast", size, depth, 6);
        for rate in rates {
            for (between, frame_rate) in [(0, (1, 1000)), (1, (240, 1)), (2, (24000, 1001))] {
                let s = Settings {
                    between,
                    frame_rate,
                    ..settings(size, depth, rate)
                };
                // Some are more than any level holds, and refused at either speed.
                let Ok(usual) = encoded(s, None, 2, &raw) else {
                    assert!(encoded(s, Some(Speed::Live), 2, &raw).is_err());
                    continue;
                };
                assert_eq!(live(s, &raw, &format!("{s:?}")).len(), usual.len());
            }
        }
    }
}

#[test]
fn the_usual_speed_is_what_no_speed_is() {
    let size = [136, 72];
    let raw = moving("parts", size, 8, 12);
    let bits = settings(size, 8, [100_000, 100_000, 200_000]);
    let quality = Rate::Quality {
        quality: 24,
        cap: None,
    };
    for rate in [bits.rate, Rate::Quantiser(30), quality] {
        let s = Settings { rate, ..bits };
        let unset = encoded(s, None, 3, &raw).unwrap();
        assert!(unset == encoded(s, Some(Speed::Usual), 3, &raw).unwrap());
    }
    let live = encoded(bits, Some(Speed::Live), 3, &raw).unwrap();
    assert!(live != encoded(bits, None, 3, &raw).unwrap());
}

#[test]
fn a_live_stream_needs_a_bit_rate_and_its_first_picture_to_come() {
    let size = [64, 48];
    let raw = moving("pan", size, 8, 1);
    let bits = settings(size, 8, [100_000, 100_000, 200_000]);
    let quality = Rate::Quality {
        quality: 24,
        cap: None,
    };
    for rate in [Rate::Quantiser(30), quality] {
        let wrong = encoded(Settings { rate, ..bits }, Some(Speed::Live), 1, &raw);
        assert!(matches!(wrong, Err(Error::Invalid { .. })), "{rate:?}");
    }
    let late = encode(bits, Threads::new(1), &Limits::default(), |encoder| {
        let (y, uv) = raw.split_at(64 * 48);
        encoder.push(&Frame { y, uv }, false)?;
        encoder.set_speed(Speed::Live)
    });
    assert!(matches!(late, Err(Error::Invalid { .. })));
}
