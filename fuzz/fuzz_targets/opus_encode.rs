//! Encodes any bytes as float PCM with `pieria-opus`'s encoder, at settings the first bytes
//! choose (mono or stereo, a bit rate from 6 to 510 kbit/s, how the input is cut into blocks,
//! and whether runs of it are silent or repeat with a period the pre-filter can take), and
//! decodes every packet with the crate's decoder: nothing panics, there are as many packets as
//! the samples and the delay need, every packet decodes to 960 finite samples per channel and
//! ends on the encoder's final range, and the packets don't depend on how the input was cut.

#![no_main]

use libfuzzer_sys::fuzz_target;
use pieria_core::Limits;
use pieria_core::audio::FloatBlock;
use pieria_opus::encoder::{DELAY, PACKET_SAMPLES, Settings};
use pieria_opus::{Decoder, Encoder};

/// Encodes planar `samples` of `len` per channel in blocks of `chunk`; gives the packets, and
/// each one's final range where a block gave one packet.
fn encode(settings: Settings, samples: &[f32], len: usize, chunk: usize) -> Vec<(Vec<u8>, Option<u32>)> {
    let channels = usize::from(settings.channels);
    let mut encoder = Encoder::new(settings, &Limits::default()).unwrap();
    let mut packets = Vec::new();
    let mut at = 0;
    while at < len {
        let take = chunk.min(len - at);
        let block: Vec<f32> = (0..channels)
            .flat_map(|c| samples[c * len + at..c * len + at + take].iter().copied())
            .collect();
        let block = FloatBlock {
            sample_rate: 48_000,
            channels: settings.channels,
            len: take,
            samples: &block,
        };
        let mut got = Vec::new();
        encoder
            .push(&block, |p| {
                got.push(p.to_vec());
                Ok(())
            })
            .unwrap();
        let one = got.len() == 1;
        packets.extend(got.into_iter().map(|p| (p, one.then(|| encoder.final_range()))));
        at += take;
    }
    let summary = encoder
        .finish(|p| {
            packets.push((p.to_vec(), None));
            Ok(())
        })
        .unwrap();
    assert_eq!(summary.packets as usize, packets.len());
    assert_eq!(summary.samples as usize, len);
    packets
}

fuzz_target!(|data: &[u8]| {
    let Some((&[a, b, c, d], pcm)) = data.split_first_chunk::<4>() else {
        return;
    };
    let channels = 1 + a % 2;
    let step = u64::from(a / 2) << 8 | u64::from(b);
    let bitrate = 6_000 + (step * 504_000 / 32_767) as u32;
    let settings = Settings { channels, bitrate };
    let chunk = 1 + usize::from(c) * 23;
    let ch = usize::from(channels);
    // Each sample from two bytes, now and then far past full scale or not a number; with d's
    // low bit, runs of 2,000 samples are silent; with the next, every sample repeats the one
    // a period of 100 to 355 samples before it.
    let mut interleaved: Vec<f32> = pcm
        .as_chunks::<2>()
        .0
        .iter()
        .map(|&s| match i16::from_le_bytes(s) {
            i16::MIN => f32::NAN,
            i16::MAX => 1e9,
            v => f32::from(v) / 32768.0,
        })
        .collect();
    let len = interleaved.len() / ch;
    interleaved.truncate(len * ch);
    let period = 100 + usize::from(d >> 2);
    for i in 0..interleaved.len() {
        if d & 1 == 1 && (i / ch / 2_000) % 2 == 1 {
            interleaved[i] = 0.0;
        } else if d & 2 == 2 && i >= period * ch {
            interleaved[i] = interleaved[i - period * ch];
        }
    }
    let samples: Vec<f32> = (0..ch)
        .flat_map(|c| interleaved.iter().skip(c).step_by(ch).copied())
        .collect();
    let packets = encode(settings, &samples, len, PACKET_SAMPLES);
    assert_eq!(packets.len(), (len + DELAY).div_ceil(PACKET_SAMPLES));
    let cut = encode(settings, &samples, len, chunk);
    assert!(packets.iter().map(|p| &p.0).eq(cut.iter().map(|p| &p.0)));
    let mut decoder = Decoder::new(channels).unwrap();
    for (packet, range) in &packets {
        assert!(packet.len() <= 1276);
        let block = decoder.decode(packet).unwrap();
        assert_eq!(block.len, PACKET_SAMPLES);
        assert!(block.samples.iter().all(|s| s.is_finite()));
        if let Some(range) = range {
            assert_eq!(decoder.final_range(), *range);
        }
    }
});
