//! `--deinterlace marked`: interlaced pictures made whole between decoder and encoder.

use super::*;

const INTERLACED: &str = "mpeg2-interlaced-176x144.mkv";

/// The time and bytes of each picture `input` comes to as an MP4 of H.264 near to lossless.
fn through(name: &str, input: &str, extra: &str) -> Vec<(i64, Vec<u8>)> {
    let name = format!("{name}.mp4");
    let (out, done) = run(&name, input, &format!("--format mp4 --qp 2 {extra}"));
    assert!(done.is_ok(), "{name}");
    let got = pictures(&out);
    let _ = std::fs::remove_file(out);
    got
}

/// How far each line is from the mean of those beside it, over the luma of every picture.
fn combing(pictures: &[(i64, Vec<u8>)], [w, h]: [usize; 2]) -> f64 {
    let mut sum = 0.0;
    for (_, data) in pictures {
        for y in 1..h - 1 {
            for x in 0..w {
                let at = |y: usize| f64::from(data[y * w + x]);
                sum += (at(y) - (at(y - 1) + at(y + 1)) / 2.0).abs();
            }
        }
    }
    sum / (pictures.len() * w * (h - 2)) as f64
}

#[test]
fn interlaced_pictures_come_out_whole_at_their_times() {
    let woven = through("woven", INTERLACED, "");
    let whole = through("whole", INTERLACED, "--deinterlace marked");
    assert_eq!(whole.len(), 24);
    assert!(whole.iter().map(|p| p.0).eq(woven.iter().map(|p| p.0)));
    let (was, is) = (combing(&woven, [176, 144]), combing(&whole, [176, 144]));
    assert!(is < was, "{is} of {was}");
}

#[test]
fn whole_frames_pass_unchanged() {
    for input in [PYRAMID, "mpeg4-96x64.mkv", "hevc-open-gop-176x144.mkv"] {
        let plain = through("plain", input, "");
        assert!(
            through("asked", input, "--deinterlace marked") == plain,
            "{input}"
        );
    }
}

/// The times of segment `n`'s pictures in `dir`, and the bytes of each it decodes to.
fn shown(dir: &Path, n: usize) -> (Vec<i64>, Vec<Vec<u8>>) {
    let coded = segment(dir, n);
    let mut decoder = pieria_h264::Decoder::new(&Limits::default());
    let mut frames = Vec::new();
    let mut sink = |f: &pieria_h264::Frame<'_>| {
        frames.push(f.data.to_vec());
        Ok(())
    };
    for unit in coded.iter().flat_map(|p| &p.units) {
        decoder.push(unit, &mut sink).unwrap();
    }
    decoder.finish(&mut sink).unwrap();
    (in_order(&coded), frames)
}

#[test]
fn a_later_run_codes_the_pictures_a_whole_run_does() {
    let extra = format!("{STARTS} --qp 2 --deinterlace marked");
    let (whole, done) = run("deinterlaced", INTERLACED, &extra);
    assert_eq!(done.unwrap().segments, 3);
    for from in [1, 2] {
        let extra = format!("{extra} --from {from}");
        let (later, done) = run("deinterlaced-later", INTERLACED, &extra);
        assert_eq!(done.unwrap().segments, 3 - from as u64);
        for n in from..3 {
            let (times, frames) = shown(&later, n);
            assert!(times.len() == frames.len() && !frames.is_empty());
            assert!((times, frames) == shown(&whole, n), "{n} from {from}");
        }
        let _ = std::fs::remove_dir_all(later);
    }
    let _ = std::fs::remove_dir_all(whole);
}

#[test]
fn a_gpu_isnt_asked_to() {
    let args = "in out --video 0 --starts 0 --codec h264 --qp 30 --deinterlace";
    let parsed = |extra: &str| {
        let args = format!("{args} {extra}");
        let args: Vec<OsString> = args.split(' ').map(OsString::from).collect();
        options::options(&args)
    };
    let marked = parsed("marked").unwrap();
    assert!(marked.processing.deinterlace);
    // Nor is a VA-API driver, which would decode MPEG-2 beside its encoder.
    assert!(!crate::gpu_decode::vaapi::plain(&marked.processing));
    for not in ["all", "", "marked --deinterlace"] {
        assert!(parsed(not).is_none(), "{not}");
    }
    for api in ["vulkan", "nvdec"] {
        let folder = std::env::temp_dir().join("pieria-never-made");
        let mut args = vec![file(INTERLACED), folder.into_os_string()];
        let flags =
            format!("--video 0 --starts 0 --codec h264 --qp 30 --deinterlace marked --api {api}");
        args.extend(flags.split(' ').map(OsString::from));
        let refused = transcode(&options::options(&args).unwrap())
            .map(|_| ())
            .unwrap_err();
        assert_eq!(refused.code, 4, "{api}");
        assert!(
            refused.message.contains("--deinterlace"),
            "{}",
            refused.message
        );
    }
}
