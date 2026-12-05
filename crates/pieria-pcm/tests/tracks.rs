//! PCM from Matroska, QuickTime and Blu-ray transport streams, read with Pieria's container
//! readers and decoded frame by frame, checked against ffmpeg's decode of each file, byte for
//! byte, through the MD5 that make.sh recorded in expected-tracks.txt.

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::panic,
    reason = "a test stops at the first surprise"
)]

use std::ops::ControlFlow;

use pieria_core::Limits;
use pieria_flac::Md5;
use pieria_mp4::EntryKind;
use pieria_pcm::tracks::{BluRayDecoder, matroska, quicktime};
use pieria_pcm::{Audio, Decoder, Encoding};

fn bytes(name: &str) -> Vec<u8> {
    std::fs::read(format!("{}/tests/files/{name}", env!("CARGO_MANIFEST_DIR"))).unwrap()
}

/// What ffmpeg writes with `-f s32le` or `-f f32le`, appended to `out`.
fn as_ffmpeg_writes(block: &Audio, out: &mut Vec<u8>) {
    match block {
        Audio::Int(block) => {
            let mut samples = Vec::new();
            block.interleave(&mut samples);
            let shift = 32 - u32::from(block.bits_per_sample);
            out.extend(samples.iter().flat_map(|s| (s << shift).to_le_bytes()));
        }
        Audio::Float(block) => {
            let mut samples = Vec::new();
            block.interleave(&mut samples);
            out.extend(samples.iter().flat_map(|s| s.to_le_bytes()));
        }
    }
}

/// The decode of every frame of a Matroska file's first track.
fn from_matroska(data: &[u8]) -> (Encoding, Vec<u8>) {
    let limits = Limits::default();
    let mkv = pieria_mkv::read(data, &limits).unwrap();
    let track = &mkv.tracks[0];
    let audio = track.audio.as_ref().unwrap();
    let encoding = matroska(&track.codec_id, audio.bit_depth.unwrap()).unwrap();
    let channels = u8::try_from(audio.channels).unwrap();
    let rate = audio.sampling_frequency as u32;
    let mut decoder = Decoder::new(encoding, channels, rate, limits);
    let mut out = Vec::new();
    pieria_mkv::each_frame(data, &mkv, &[track.number], None, &limits, |f| {
        as_ffmpeg_writes(&decoder.decode(&f.data)?, &mut out);
        Ok(ControlFlow::Continue(()))
    })
    .unwrap();
    (encoding, out)
}

/// The decode of every sample of a QuickTime file's first track, the samples joined first, as
/// each holds one frame.
fn from_quicktime(data: &[u8]) -> (Encoding, Vec<u8>) {
    let limits = Limits::default();
    let movie = pieria_mp4::read(data, &limits).unwrap();
    let track = &movie.tracks[0];
    let entry = &track.entries[0];
    let EntryKind::Audio {
        channels,
        sample_size,
        sample_rate,
    } = entry.kind
    else {
        panic!("not audio");
    };
    let little = entry
        .atom(b"enda")
        .is_some_and(|d| d.iter().any(|&b| b != 0));
    let encoding = quicktime(entry.format.0, sample_size, little)
        .unwrap_or_else(|| panic!("{:?} {sample_size}", entry.format));
    let mut joined = Vec::new();
    pieria_mp4::each_sample(data, &movie, &[track.id], None, &limits, |s| {
        joined.extend(s.data);
        Ok(ControlFlow::Continue(()))
    })
    .unwrap();
    let channels = u8::try_from(channels).unwrap();
    let mut decoder = Decoder::new(encoding, channels, sample_rate, limits);
    let mut out = Vec::new();
    as_ffmpeg_writes(&decoder.decode(&joined).unwrap(), &mut out);
    (encoding, out)
}

/// The decode of every LPCM packet of a Blu-ray transport stream.
fn from_bluray(data: &[u8]) -> Vec<u8> {
    let limits = Limits::default();
    let ts = pieria_ts::read(data, &limits).unwrap();
    let pid = ts.programs[0]
        .streams
        .iter()
        .find(|s| s.stream_type == 0x80)
        .unwrap()
        .pid;
    let packets = pieria_ts::first_payloads(data, &ts, usize::MAX, &limits).unwrap();
    let mut decoder = BluRayDecoder::new(limits);
    let mut out = Vec::new();
    for packet in packets.iter().filter(|p| p.pid == pid) {
        as_ffmpeg_writes(&Audio::Int(decoder.decode(&packet.data).unwrap()), &mut out);
    }
    out
}

fn hex(out: &[u8]) -> String {
    let mut md5 = Md5::new();
    md5.update(out);
    md5.finish().iter().map(|b| format!("{b:02x}")).collect()
}

#[test]
fn every_track_decodes_as_ffmpeg_decodes_it() {
    let expected = std::fs::read_to_string(format!(
        "{}/tests/files/expected-tracks.txt",
        env!("CARGO_MANIFEST_DIR")
    ))
    .unwrap();
    let mut checked = 0;
    for line in expected.lines() {
        let [name, format, frames, sum] = line.split(' ').collect::<Vec<_>>()[..] else {
            panic!("{line}");
        };
        let data = bytes(name);
        let (float, out) = match name.rsplit('.').next() {
            Some("mkv") => {
                let (encoding, out) = from_matroska(&data);
                (encoding.is_float(), out)
            }
            Some("mov") => {
                let (encoding, out) = from_quicktime(&data);
                (encoding.is_float(), out)
            }
            _ => (false, from_bluray(&data)),
        };
        assert_eq!(float, format == "f32le", "{name}");
        let channels = out.len() / 4 / frames.parse::<usize>().unwrap();
        assert_eq!(
            out.len(),
            channels * 4 * frames.parse::<usize>().unwrap(),
            "{name}"
        );
        assert_eq!(hex(&out), sum, "{name}");
        checked += 1;
    }
    assert_eq!(checked, 17);
}
