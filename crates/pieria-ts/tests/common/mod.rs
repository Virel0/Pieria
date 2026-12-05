//! Frames from a small MP4 file, as the writer takes them, and chunks written from them as
//! Melete's copy job has ffmpeg write them: a chunk per video keyframe, frames in decode order.
//! Shared by the file tests and the `hls_chunks` example.

#![allow(
    dead_code,
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "test support: a test stops at the first surprise"
)]

use pieria_core::Limits;
use pieria_headers::esds;
use pieria_mp4::{Language, Track, samples};
use pieria_ts::{Codec, Frame, StreamSetup, Writer};

/// A frame read from the file, its times in 90 kHz ticks after the track's edit.
pub struct Owned {
    pub stream: usize,
    pub pts: i64,
    pub dts: i64,
    pub keyframe: bool,
    pub data: Vec<u8>,
}

/// The streams and frames of the MP4 file `bytes`: its H.264 track and an audio track, if any.
pub fn read_mp4(bytes: &[u8]) -> (Vec<StreamSetup>, Vec<Owned>) {
    let movie = pieria_mp4::read(bytes, &Limits::default()).unwrap();
    let mut setups = Vec::new();
    let mut frames = Vec::new();
    for track in &movie.tracks {
        let Some(codec) = codec(track) else { continue };
        let stream = setups.len();
        let pid = 0x100 + u16::try_from(stream).unwrap();
        let language = match (&track.language, &codec) {
            (_, Codec::H264 { .. }) => None,
            (Language::Iso639(code), _) => Some(code.as_bytes().try_into().unwrap()),
            _ => None,
        };
        setups.push(StreamSetup {
            pid,
            codec,
            language,
        });
        // ffmpeg starts the track where its first edit does, as Melete's copy job sees it.
        let shift = track.edits.iter().find_map(|e| e.media_time).unwrap_or(0);
        let scale = i64::from(track.timescale);
        // Rescaled to the nearest tick, halves away from zero, as ffmpeg's times come out.
        let ticks = |t: i64| {
            let t = (t - i64::try_from(shift).unwrap()) * 90_000;
            (t + t.signum() * scale / 2) / scale
        };
        for s in samples(&track.sample_tables).unwrap() {
            let s = s.unwrap();
            let at = usize::try_from(s.offset).unwrap();
            frames.push(Owned {
                stream,
                pts: ticks(s.presentation_time),
                dts: ticks(i64::try_from(s.decode_time).unwrap()),
                keyframe: s.sync,
                data: bytes[at..at + usize::try_from(s.size).unwrap()].to_vec(),
            });
        }
    }
    // ffmpeg interleaves by decode time, the earlier stream first at a tie.
    frames.sort_by_key(|f| (f.dts, f.stream));
    (setups, frames)
}

fn codec(track: &Track) -> Option<Codec> {
    let entry = track.entries.first()?;
    Some(match &entry.format.0 {
        b"avc1" => Codec::H264 {
            record: entry.atom(b"avcC")?.to_vec(),
        },
        b"mp4a" => {
            let es = esds::parse_esds(entry.atom(b"esds")?).ok()?;
            match es.object_type {
                0x40 => Codec::Aac {
                    config: es.decoder_specific_info?,
                },
                0x69 | 0x6B => Codec::Mp3 {
                    sample_rate: track.timescale,
                },
                _ => return None,
            }
        }
        b"ac-3" => Codec::Ac3,
        b"ec-3" => Codec::Eac3,
        _ => return None,
    })
}

/// The chunks Melete's copy job would get: a new one at each video keyframe after the first.
pub fn write_chunks(setups: &[StreamSetup], frames: &[Owned]) -> Vec<Vec<u8>> {
    let mut writer = Writer::new(setups).unwrap();
    let mut chunks = Vec::new();
    let mut out = Vec::new();
    writer.start_chunk(&mut out);
    let mut first = true;
    for f in frames {
        let video = matches!(setups[f.stream].codec, Codec::H264 { .. });
        if video && f.keyframe && !first {
            writer.end_chunk(&mut out);
            chunks.push(std::mem::take(&mut out));
            writer.start_chunk(&mut out);
        }
        first &= !video;
        let frame = Frame {
            stream: f.stream,
            pts: f.pts,
            dts: f.dts,
            keyframe: f.keyframe,
            data: &f.data,
        };
        writer.write_frame(&frame, &mut out).unwrap();
    }
    writer.end_chunk(&mut out);
    chunks.push(out);
    chunks
}

/// `chunk` without its service description table's packets (packet ID 0x11), which ffmpeg
/// writes and the writer doesn't.
pub fn without_service_table(chunk: &[u8]) -> Vec<u8> {
    chunk
        .chunks(188)
        .filter(|p| u16::from_be_bytes([p[1] & 0x1F, p[2]]) != 0x11)
        .flatten()
        .copied()
        .collect()
}
