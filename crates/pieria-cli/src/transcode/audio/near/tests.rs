use std::path::Path;
use std::sync::mpsc;

use pieria_mkv::Writer;

use super::*;
use crate::testing::{crates, saved, track};
use crate::transcode::audio::{AudioFrame, Become, Message, encode};
use crate::transcode::tests::lost_audio::ac3;

const MS: i64 = 1_000_000;

fn wanted() -> Wanted {
    Wanted {
        stream: 0,
        codec: Become::Aac,
        channels: 2,
        bit_rate: None,
        levels: None,
        compress: None,
    }
}

/// A run from `later_ms` of a file shown from 0, with a run-in of 16 frames.
fn run(later_ms: i64) -> Run {
    Run {
        run_in: 16,
        ..Run::of(&[0, later_ms * MS], 1)
    }
}

/// Fifteen seconds of `codec` in Matroska, `frames` of `ms` each.
fn long(codec: &str, (frames, ms): (Vec<Vec<u8>>, usize)) -> Vec<u8> {
    let mut sound = track(1, pieria_mkv::TrackKind::Audio, codec, &[]);
    sound.audio = Some(pieria_mkv::Audio {
        sampling_frequency: 48_000.0,
        output_sampling_frequency: None,
        channels: 2,
        bit_depth: None,
    });
    let contents = pieria_mkv::Contents {
        timestamp_scale: 1_000_000,
        title: None,
        date_utc_ns: None,
        duration_ns: None,
        segment_uuid: None,
        prev_uuid: None,
        next_uuid: None,
        tracks: &[sound],
        chapters: &[],
        tags: &[],
    };
    let out = std::io::Cursor::new(Vec::new());
    let mut writer = Writer::new(out, &contents, &Limits::default()).unwrap();
    for n in 0..15_000 / ms {
        let data = frames[n % frames.len()].clone();
        writer
            .frame(crate::testing::frame(1, (n * ms) as i64, None, data))
            .unwrap();
    }
    writer.finish().unwrap().into_inner()
}

/// The first channel of what `read` hands on, and the place of its first sample.
fn first_channel(read: impl FnOnce(&mut Take<'_>)) -> (u64, Vec<f32>) {
    let (mut first, mut all) = (None, Vec::new());
    read(&mut |audio, _, at| {
        first = first.or(at);
        let mut planar = Vec::new();
        crate::transcode::audio::floats(audio, 0, &mut planar);
        all.extend_from_slice(&planar[..planar.len() / usize::from(shape(audio).0)]);
        Ok(ControlFlow::Continue(()))
    });
    (first.unwrap_or(0), all)
}

/// The frames `run` sends of the file `name`.
fn sent(name: &OsString, run: Run) -> Vec<AudioFrame> {
    let (send, receive) = mpsc::sync_channel(10_000);
    encode(name, &wanted(), (run, 0), &send).unwrap();
    drop(send);
    let frames = receive.into_iter().filter_map(|m| match m {
        Message::Frame(f) => Some(f),
        _ => None,
    });
    frames.collect()
}

#[test]
fn a_later_run_to_aac_reads_from_near_its_segment_and_keeps_the_full_runs_places() {
    let files = crates().join("pieria-audio/tests/files");
    let made = saved("near-ac3.mka", &long("A_AC3", (ac3(), 48)));
    let paths = [
        (files.join("window-aac.mka"), [4_000, 4_400, 4_700]),
        (files.join("window-opus.mka"), [4_000, 4_400, 4_700]),
        (Path::new(&*made).to_owned(), [9_000, 11_300, 14_500]),
    ];
    for (name, laters) in paths.map(|(path, laters)| (path.into_os_string(), laters)) {
        let full = sent(&name, Run::of(&[0], 0));
        let whole = first_channel(|block| {
            let mut block = |audio: &Audio<'_>, speakers: &[u32]| block(audio, speakers, None);
            super::super::decoded(&name, (0, 0), true, &mut block).unwrap();
        });
        for later in laters {
            let what = format!("{}, from {later} ms", name.display());
            let near = Near::find(&name, &wanted(), (run(later), 0));
            let near = near.unwrap().unwrap();
            let (at, samples) = first_channel(|block| {
                assert!(near.decoded(&name, 0, block).unwrap(), "{what}");
            });
            assert!(at > 0 && at <= near.cut as u64, "{what}: from {at}");
            // From the first sample the run keeps on, the decoder has settled.
            let from = near.cut as usize;
            let (got, want) = (&samples[from - at as usize..], &whole.1[from..]);
            assert_eq!(got.len(), want.len(), "{what}");
            let power = |s: &mut dyn Iterator<Item = f32>| s.map(|v| f64::from(v * v)).sum::<f64>();
            let off = power(&mut got.iter().zip(want).map(|(a, b)| a - b));
            let loud = power(&mut want.iter().copied());
            assert!(off < loud * 1e-5, "{what}: {off} of {loud}");
            // The full run's frames, as long and at the same places.
            let places = |frames: &[AudioFrame]| {
                let places = frames.iter().map(|f| (f.samples, f.lasts));
                places.collect::<Vec<_>>()
            };
            let late = sent(&name, run(later));
            assert!(late.len() > 10, "{what}");
            assert!(places(&full).ends_with(&places(&late)), "{what}");
        }
    }
}

#[test]
fn only_what_settles_is_read_from_near_a_segment() {
    use Codec::{Aac, Ac3, Flac, Vorbis};
    use Container::{Avi, Matroska, MpegTs};
    for (container, codec, whole, lossy) in [
        (Matroska, Flac, true, true),
        (Matroska, Aac, false, true),
        (Matroska, Vorbis, false, false),
        // AVI doesn't say when a compressed frame is shown, nor do tables in a transport stream.
        (Avi, Ac3, false, false),
        (MpegTs, Ac3, false, false),
    ] {
        assert_eq!(exact(container, &codec), whole, "{container:?} {codec:?}");
        assert_eq!(settled(container, &codec), lossy, "{container:?} {codec:?}");
    }
}
