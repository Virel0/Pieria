//! VP8 behind `gpu-decode`: every frame, bit for bit as libvpx decodes it, from IVF and WebM, the
//! summary, and what no GPU is asked to do.

use super::*;
use crate::gpu_decode::Failure;
use crate::gpu_decode::run::Backend;

/// Runs `gpu-decode INPUT -o OUT` with `more`: its summary or its failure, and the bytes written,
/// none where it left no file.
fn run(input: &Path, more: &str) -> (Result<Summary, Failure>, Option<Vec<u8>>) {
    let name = input.file_name().unwrap().to_string_lossy();
    let out = std::env::temp_dir().join(format!("pieria-vp8-{}-{name}.yuv", std::process::id()));
    let mut command = vec![input.into(), "-o".into(), out.clone().into()];
    command.extend(args(more));
    let result = decode(&options(&command).unwrap());
    let written = std::fs::read(&out).ok();
    let _ = std::fs::remove_file(&out);
    (result, written)
}

#[test]
fn writes_libvpxs_frames_from_ivf_and_webm() {
    let own = crates().join("pieria-vp8/tests/files");
    let cli = crates().join("pieria-cli/tests/files");
    // Frames never shown aren't written; alpha beside the frames is left out.
    for (file, size, coded, pictures) in [
        (own.join("altref.ivf"), [96, 64], [96, 64], 40),
        (own.join("odd.ivf"), [65, 35], [80, 48], 6),
        (own.join("profile3.ivf"), [80, 48], [80, 48], 6),
        (cli.join("vp8-vorbis-96x64.webm"), [96, 64], [96, 64], 40),
        (cli.join("vp8-alpha-96x64.webm"), [96, 64], [96, 64], 6),
    ] {
        for api in ["auto", "cpu"] {
            let (summary, written) = run(&file, &format!("--api {api}"));
            let s = summary.unwrap_or_else(|f| panic!("{}: {}", file.display(), f.message));
            assert_eq!((s.api, s.device.as_str()), ("cpu", "processor"));
            assert_eq!((s.codec, s.bit_depth, s.pixel_format), ("vp8", 8, "nv12"));
            assert_eq!([s.width, s.height], size);
            assert_eq!([s.coded_width, s.coded_height], coded);
            assert_eq!((s.frames, s.dropped_pictures), (pictures, 0));
            let [w, h] = size.map(|n| n as usize);
            let bytes = w * h + 2 * w.div_ceil(2) * h.div_ceil(2);
            let written = written.unwrap();
            let frames: Vec<u32> = written.chunks(bytes).map(crc32).collect();
            assert_eq!(frames, crcs(&file.with_extension("crc")), "{file:?}");
        }
    }
}

#[test]
fn no_gpu_interface_takes_vp8() {
    let file = crates().join("pieria-cli/tests/files/vp8-vorbis-96x64.webm");
    for api in ["vulkan", "vaapi", "nvdec"] {
        let (refused, _) = run(&file, &format!("--api {api}"));
        assert_eq!(refused.unwrap_err().code, 4, "{api}");
    }
}

#[test]
fn a_stream_cut_anywhere_counts_what_it_lost() {
    let file = crates().join("pieria-cli/tests/files/vp8-vorbis-96x64.webm");
    let limits = Limits::default();
    let report = pieria_probe::probe(&std::fs::File::open(&file).unwrap(), &limits).unwrap();
    assert_eq!(report.streams[0].codec, pieria_probe::Codec::Vp8);
    let data = std::fs::read(crates().join("pieria-vp8/tests/files/altref.ivf")).unwrap();
    let mut chunks = Vec::new();
    let mut rest = &data[32..];
    while let Some((size, after)) = rest.split_first_chunk::<4>() {
        let (chunk, next) = after[8..].split_at(u32::from_le_bytes(*size) as usize);
        chunks.push(chunk);
        rest = next;
    }
    for threads in [1, 3] {
        let threads = (Some(Threads::new(threads)), &limits);
        let (shown, stats) = with_decoder(Codec::Vp8, threads, None, |d| {
            let mut shown = Vec::new();
            let mut sink = |f: &Frame<'_>| {
                shown.push(f.tag);
                Ok(())
            };
            // From the second frame on, up to the key frame again, one frame of which is damaged.
            let order = (1..4).chain(0..8);
            for (n, chunk) in (0..).zip(order.map(|i| chunks[i])) {
                d.set_tag(Some(n));
                d.push(if n == 6 { &chunk[..2] } else { chunk }, &mut sink)?;
            }
            d.finish(&mut sink)?;
            Ok((shown, d.stats()))
        })
        .map_err(|s| s.failure.message)
        .unwrap();
        // The key frame, a hidden one, and one shown; then the damaged one and those after it.
        assert_eq!(shown, [Some(3), Some(5)]);
        assert_eq!((stats.pictures, stats.skipped_pictures), (3, 3));
        assert_eq!((stats.dropped_pictures, stats.missing_references), (5, 4));
    }
}
