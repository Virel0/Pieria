use super::*;
use crate::encoder::{Encoder, Rate, Settings};
use crate::{Header, Info};
use pieria_core::Limits;
use pieria_core::audio::FloatBlock;

fn stream(settings: Settings, samples: usize) -> Stream {
    let x: Vec<f32> = (0..samples * usize::from(settings.channels))
        .map(|n| ((n as f32) * 0.01).sin() * 0.3)
        .collect();
    let mut encoder = Encoder::new(settings, &Limits::default()).unwrap();
    let mut frames = Vec::new();
    let block = FloatBlock {
        sample_rate: settings.sample_rate,
        channels: settings.channels,
        len: samples,
        samples: &x,
    };
    encoder
        .push(&block, |f| {
            frames.push(f.len() as u32);
            Ok(())
        })
        .unwrap();
    encoder
        .finish(|f| {
            frames.push(f.len() as u32);
            Ok(())
        })
        .unwrap();
    Stream {
        frames,
        samples: samples as u64,
    }
}

#[test]
fn the_decoders_reader_trims_back_to_the_input() {
    for (rate, channels, kind) in [
        (44_100, 2, Rate::Constant(320_000)),
        (44_100, 2, Rate::Constant(32_000)),
        (8000, 1, Rate::Constant(8000)),
        (22_050, 2, Rate::Quality(4)),
    ] {
        let mut settings = Settings::new(rate, channels);
        settings.rate = kind;
        let stream = stream(settings, 12_345);
        let info = frame(&settings, &stream);
        assert_eq!(info.len(), length(&settings));
        let header = Header::parse(&info).unwrap();
        assert_eq!(header.frame_length(), info.len());
        assert_eq!(header.sample_rate(), rate);
        let read = Info::parse(&info).unwrap();
        assert_eq!(read.frames, Some(stream.frames.len() as u32));
        let (delay, _) = read.gapless.unwrap();
        assert_eq!(delay as usize, ENCODER_DELAY);
        let step = settings.frame_samples() as u64;
        let (skip, keep) = read.trim(stream.frames.len() as u64, step).unwrap();
        assert_eq!(skip as usize, DELAY);
        assert_eq!(keep, 12_345);
        let tag = &info[4 + settings.side_bytes()..];
        let name = if kind == Rate::Quality(4) {
            b"Xing"
        } else {
            b"Info"
        };
        assert_eq!(&tag[..4], name);
        let bytes = u32::from_be_bytes(tag[12..16].try_into().unwrap());
        assert_eq!(bytes, info.len() as u32 + stream.frames.iter().sum::<u32>());
    }
}

#[test]
fn the_seek_table_rises_through_the_stream() {
    let table = seek_table(100, &[10; 50], 600);
    assert_eq!(table[0], 42);
    assert!(table.windows(2).all(|w| w[0] <= w[1]));
    assert_eq!(table[99], (256 * (100 + 10 * 49) / 600) as u8);
}
