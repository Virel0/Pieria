//! Transport streams and AVI files as sources: the pictures and times other containers of the
//! same streams give, on the file's own timeline.

use pieria_ts::{Codec as TsCodec, Frame, StreamSetup, Writer};

use super::*;
use crate::gpu_decode::container::tests::crcs;
use crate::testing::saved;

fn files() -> std::path::PathBuf {
    std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/files")
}

#[test]
fn decodes_transport_streams_at_their_own_times() {
    for (name, crc) in [
        ("h264-pyramid-176x144.ts", "h264-pyramid-176x144.crc"),
        ("h264-pyramid-176x144.m2ts", "h264-pyramid-176x144.crc"),
        ("hevc-open-gop-176x144.ts", "hevc-open-gop-176x144.crc"),
    ] {
        let (got, _, ended) = decoded_on_the_processor(&files().join(name));
        assert_eq!(ended, Ok(24), "{name}");
        let (times, frames): (Vec<i64>, Vec<u32>) = got.into_iter().unzip();
        assert_eq!(frames, crcs(&files().join(crc)), "{name}");
        // ffprobe gives the first picture 1.483 s (133,470 ticks), the clock ffmpeg starts at
        // and two frames' delay; each next one is a frame later, in Matroska's milliseconds.
        assert_eq!(times[0], 1_483_000_000, "{name}");
        for (n, t) in (0..).zip(&times) {
            let want = 1_483_000_000 + n * 1_000_000_000 / 24;
            assert!((t - want).abs() <= 1_000_000, "{name}: {n}: {t}");
        }
    }
}

#[test]
fn decodes_avi_files_in_the_order_theyre_shown() {
    for (name, crc) in [
        ("h264-pyramid-176x144.avi", "h264-pyramid-176x144.crc"),
        ("hevc-open-gop-176x144.avi", "hevc-open-gop-176x144.crc"),
    ] {
        let (got, _, ended) = decoded_on_the_processor(&files().join(name));
        assert_eq!(ended, Ok(24), "{name}");
        let (times, frames): (Vec<i64>, Vec<u32>) = got.into_iter().unzip();
        assert_eq!(frames, crcs(&files().join(crc)), "{name}");
        for pair in times.windows(2) {
            let step = pair[1] - pair[0];
            assert!((step - 41_666_667).abs() <= 1, "{name}: {step}");
        }
    }
}

#[test]
fn a_run_from_a_later_segment_reads_from_the_keyframe_before_it() {
    // H.264's keyframes are every 12 pictures, H.265's every 8.
    for (name, every) in [
        ("h264-pyramid-176x144.ts", 12),
        ("h264-pyramid-176x144.m2ts", 12),
        ("h264-pyramid-176x144.avi", 12),
        ("hevc-open-gop-176x144.ts", 8),
    ] {
        let path = files().join(name);
        let (full, ..) = decoded_on_the_processor(&path);
        for n in [3, 7, 8, 11, 12, 13, 17, 23] {
            let (later, _, ended) = decoded_from(&path, Some(full[n].0));
            assert!(ended.is_ok(), "{name}, from picture {n}: {ended:?}");
            // From the keyframe on: the open groups' leading pictures are left out, so what
            // comes out before it isn't there.
            let from = n / every * every;
            assert_eq!(later, full[from..], "{name}, from picture {n}");
        }
    }
}

#[test]
fn the_audio_of_a_transport_stream_starts_at_its_own_first_time() {
    let path = files().join("h264-pyramid-176x144.ts");
    let source = std::fs::File::open(&path).unwrap();
    let limits = Limits::default();
    let report = pieria_probe::probe(&source, &limits).unwrap();
    let ts = pieria_ts::read(&source, &limits).unwrap();
    let args = "in out --video 0 --starts 0 --codec h264 --audio 1";
    let args: Vec<OsString> = args.split(' ').map(OsString::from).collect();
    let o = options::options(&args).unwrap();
    let zero = audio_zero(&source, &File::Ts(&ts), &report, &o).unwrap();
    // ffprobe: 1.561667 s.
    assert!((zero - 1_561_666_667).abs() <= 1_000, "{zero}");
}

#[test]
fn audio_that_cant_be_taken_is_refused_before_anything_is_written() {
    for (name, codec, why) in [
        ("h264-pyramid-176x144.ts", "copy", "transport stream"),
        ("h264-pyramid-176x144.avi", "aac", "AVI file's audio"),
        ("h264-pyramid-176x144.avi", "flac", "AVI file's audio"),
    ] {
        let folder = format!("pieria-sources-{}-{name}-{codec}", std::process::id());
        let out = std::env::temp_dir().join(folder);
        let text = format!(
            "--video 0 --starts 0 --codec h264 --format fmp4 --offset-ms 10000 --audio 1 \
             --audio-codec {codec}"
        );
        let args: Vec<OsString> = [files().join(name).into(), out.clone().into()]
            .into_iter()
            .chain(text.split(' ').map(OsString::from))
            .collect();
        let refused = transcode(&options::options(&args).unwrap()).unwrap_err();
        assert_eq!(refused.code, 4, "{name}, {codec}");
        assert!(refused.message.contains(why), "{}", refused.message);
        assert!(!out.exists(), "{name}, {codec}");
    }
}

/// The committed H.264 stream in a transport stream of our own, `per_packet` pictures to a PES
/// packet, the first one's time given.
fn packed(per_packet: usize) -> Vec<u8> {
    let limits = Limits::default();
    let source = std::fs::File::open(files().join("h264-pyramid-176x144.mkv")).unwrap();
    let mkv = pieria_mkv::read(&source, &limits).unwrap();
    let mut frames = Vec::new();
    pieria_mkv::each_frame(&source, &mkv, &[1], None, &limits, |f| {
        frames.push((f.timestamp * 90 + 9000, f.data));
        Ok(std::ops::ControlFlow::Continue(()))
    })
    .unwrap();
    let codec = TsCodec::H264 {
        record: mkv.tracks[0].codec_private.clone(),
    };
    let setup = StreamSetup {
        pid: 0x100,
        codec,
        language: None,
    };
    let mut writer = Writer::new(&[setup]).unwrap();
    let mut out = Vec::new();
    writer.start_chunk(&mut out);
    for (n, together) in frames.chunks(per_packet).enumerate() {
        let data: Vec<u8> = together.iter().flat_map(|(_, d)| d.clone()).collect();
        let frame = Frame {
            stream: 0,
            pts: together[0].0,
            dts: together[0].0.min(n as i64 * 3750),
            keyframe: n == 0,
            data: &data,
        };
        writer.write_frame(&frame, &mut out).unwrap();
    }
    writer.end_chunk(&mut out);
    out
}

#[test]
fn several_pictures_to_a_packet_are_refused_with_status_4() {
    let one = saved("one-picture-packets.ts", &packed(1));
    let (got, _, ended) = decoded_on_the_processor(std::path::Path::new(&*one));
    assert_eq!((got.len(), ended), (24, Ok(24)));
    let two = saved("two-picture-packets.ts", &packed(2));
    let (_, _, ended) = decoded_on_the_processor(std::path::Path::new(&*two));
    let (code, message) = ended.unwrap_err();
    assert_eq!(code, 4);
    assert!(message.contains("several pictures"), "{message}");
}
