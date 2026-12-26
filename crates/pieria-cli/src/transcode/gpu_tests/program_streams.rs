//! MPEG-2 from program streams, decoded, scaled and encoded by one VA-API driver.

use super::super::tests::decoded_through;
use super::super::tests::program_streams::{file as packed, long, sound};
use super::*;
use crate::gpu_decode::nvdec::Api;
use crate::testing::saved;

/// Two seconds of video that a third of the packets give no time for, with AC-3 beside it.
fn made() -> crate::testing::Saved {
    let packs = [long(2, 0), sound(40, 0..0, 0)].concat();
    saved("program-vaapi.vob", &packed(packs))
}

/// Each segment's video times and audio, in a run of `input`.
type Segments = Vec<(Vec<(i64, bool)>, Vec<(i64, Vec<u8>)>)>;

/// Runs `input` into two segments, or from the second, and gives them.
fn segments(input: &str, starts: &str, args: &[&str]) -> (Segments, Summary) {
    let (dir, summary) = run("program", input, starts, args);
    let (hevc, limits) = (args.contains(&"h265"), Limits::default());
    let read = |n: usize| {
        let path = dir.join(format!("seg{n}.ts"));
        let data = std::fs::read(&path).unwrap();
        let ts = pieria_ts::read(&data, &limits).unwrap();
        let mut audio = Vec::new();
        if args.contains(&"--audio") {
            pieria_ts::each_payload(&data, &ts, 0x101, &limits, |p| {
                audio.push((p.pts.unwrap() as i64, p.data.clone()));
                Ok(ControlFlow::Continue(()))
            })
            .unwrap();
        }
        (ts_pictures(&path, hevc), audio)
    };
    let first = usize::from(args.contains(&"--from"));
    let read = (first..2).map(read).collect();
    let _ = std::fs::remove_dir_all(dir);
    (read, summary)
}

/// The pictures, their times, the segments' cuts and the sound are the ones a run with the
/// processor's decoder gives: at the stream's size, scaled, in 10 bits, and from a later segment.
#[test]
#[ignore = "needs a GPU whose VA-API driver decodes MPEG-2, encodes H.264 and H.265 Main 10 and \
            processes video, and Vulkan"]
fn transcodes_program_streams_through_vaapi_as_the_processor_does() {
    let made = made();
    let made = made.to_str().unwrap();
    let vob = "mpeg2-open-gop-176x144.vob";
    let sound = ["--audio", "1"];
    for (input, starts, sound, pictures) in [
        (vob, "0,900000000", &[][..], 24),
        (made, "0,1100000000", &[][..], 48),
        (made, "0,1100000000", &sound[..], 48),
    ] {
        let args = [
            &["--qp", "30", "--encoder", "vaapi", "--format", "ts"],
            sound,
        ]
        .concat();
        // The processor's pictures at their own size: how they're changed leaves their times be.
        let cpu = [&args[..], &["--codec", "h264", "--api", "cpu"]].concat();
        let (want, summary) = segments(input, starts, &cpu);
        assert_eq!((summary.decode_api, summary.pictures), ("cpu", pictures));
        assert!(
            want.iter()
                .all(|s| s.0[0].1 && s.1.is_empty() == sound.is_empty())
        );
        for how in [
            &["--codec", "h264"][..],
            &["--codec", "h264", "--height", "72"],
            &["--codec", "h265", "--depth", "10"],
            &["--codec", "h265", "--depth", "10", "--height", "216"],
        ] {
            let args = [&args[..], how].concat();
            let (whole, summary) = segments(input, starts, &args);
            assert_eq!((summary.decode_api, summary.pictures), ("vaapi", pictures));
            assert!(
                whole == want,
                "{input} {args:?}: other times, cuts or sound"
            );
            let later = [&args[..], &["--from", "1"]].concat();
            let (later, summary) = segments(input, starts, &later);
            assert_eq!(summary.decode_api, "vaapi");
            assert!(
                later[0].0 == whole[1].0,
                "{input} {args:?}: other times later"
            );
        }
    }
}

/// Each time has the processor's picture, but for how an inverse DCT rounds: by up to 3 on the driver
/// tried, and by less than 0.01 in the mean (docs/observations/vaapi-mpeg2.md).
#[test]
#[ignore = "needs a GPU whose VA-API driver decodes MPEG-2"]
fn decodes_program_streams_as_the_processor_does() {
    let made = made();
    let vob = file("mpeg2-open-gop-176x144.vob");
    for path in [std::path::Path::new(&vob), std::path::Path::new(&*made)] {
        for at in [None, Some(1_100 * MS)] {
            let decoded = |api| {
                let mut frames = Vec::new();
                let mut out = |f: &pieria_gpu::decode::Frame<'_>, ns| {
                    frames.push((ns, f.size, f.data.to_vec()));
                };
                let (told, ended) = decoded_through(api, (path, at), None, &mut out);
                assert_eq!(ended, Ok(frames.len() as u64));
                (frames, told[0].api)
            };
            let ((got, gpu), (want, cpu)) = (decoded(Api::Vaapi), decoded(Api::Cpu));
            assert_eq!((gpu, cpu, got.len()), ("vaapi", "cpu", want.len()));
            for (got, want) in got.iter().zip(&want) {
                assert_eq!((got.0, got.1), (want.0, want.1));
                assert_eq!(got.2.len(), want.2.len());
                let off = || got.2.iter().zip(&want.2).map(|(a, b)| a.abs_diff(*b));
                let (most, sum) = (off().max(), off().map(u64::from).sum::<u64>());
                assert!(most <= Some(3), "at {} ns: {most:?}", got.0);
                assert!(sum * 100 < got.2.len() as u64, "at {} ns: {sum}", got.0);
            }
        }
    }
}
