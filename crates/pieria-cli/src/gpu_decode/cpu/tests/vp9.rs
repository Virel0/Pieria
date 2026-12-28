//! VP9 on the processor behind `gpu-decode`: every frame, bit for bit as libvpx and `pieria-vp9`
//! alone decode it, the summary, tags and order the GPU path gives the same stream; and what is
//! refused.

use pieria_gpu::decode::Step;
use pieria_gpu::decode::vp9::Stream;

use super::*;
use crate::gpu_decode::run::Backend;
use crate::gpu_decode::vp9_choice;

/// The chunks of the IVF file at `path`.
fn chunks(path: &Path) -> Vec<Vec<u8>> {
    let data = std::fs::read(path).unwrap();
    let mut rest = &data[32..];
    let mut out = Vec::new();
    while let Some((size, after)) = rest.split_first_chunk::<4>() {
        let (chunk, next) = after[8..].split_at(u32::from_le_bytes(*size) as usize);
        out.push(chunk.to_vec());
        rest = next;
    }
    out
}

/// Every committed IVF file of VP9 of 8 or 10 bits with ffmpeg's checksums: `pieria-vp9`'s and
/// the GPU decoders'.
fn streams() -> Vec<PathBuf> {
    let mut out = Vec::new();
    for folder in ["vp9", "gpu"] {
        let folder = crates().join(format!("pieria-{folder}/tests/files"));
        let mut paths: Vec<PathBuf> = std::fs::read_dir(folder)
            .unwrap()
            .map(|e| e.unwrap().path())
            .filter(|p| p.extension().is_some_and(|e| e == "ivf"))
            .filter(|p| p.with_extension("crc").exists() && !of_12_bits(p))
            .collect();
        paths.sort();
        out.extend(paths);
    }
    out
}

fn of_12_bits(path: &Path) -> bool {
    path.to_string_lossy().contains("twelve")
}

/// What a decoder makes of a stream but its samples: its format, its counters, and each frame's
/// place in output order with the tag of the chunk that showed it.
type Described = (Option<Format>, Stats, Vec<(i32, Option<u64>)>);

/// What the GPU path makes of `chunks`, tagged by their places, with no GPU to decode them.
fn on_a_gpu(chunks: &[Vec<u8>]) -> Described {
    let mut stream = Stream::new(&Limits::default());
    let mut steps = Vec::new();
    for (n, chunk) in (0..).zip(chunks) {
        stream.set_tag(Some(n));
        stream.push(chunk, &mut steps).unwrap();
    }
    let (mut format, mut shown) = (None, Vec::new());
    for step in steps {
        match step {
            Step::Decode(job) => format = format.or(Some(job.format)),
            Step::Output { order, tag, .. } => shown.push((order, tag)),
            Step::Conceal { .. } => panic!("VP9 is never concealed"),
        }
    }
    (format, stream.stats(), shown)
}

/// What the processor's decoder makes of them, on `threads`, and each frame's checksum; or why
/// it refuses them, and with which status.
fn on_the_processor(
    chunks: &[Vec<u8>],
    threads: usize,
) -> Result<(Described, Vec<u32>), (u8, String)> {
    let limits = Limits::default();
    let threads = (Some(Threads::new(threads)), &limits);
    with_decoder(Codec::Vp9, threads, None, |d| {
        assert_eq!((d.api(), d.device_name()), ("cpu", Some("processor")));
        let (mut shown, mut sums) = (Vec::new(), Vec::new());
        let mut sink = |f: &Frame<'_>| {
            shown.push((f.order, f.tag));
            sums.push(crc32(f.data));
            Ok(())
        };
        for (n, chunk) in (0..).zip(chunks) {
            d.set_tag(Some(n));
            d.push(chunk, &mut sink)?;
        }
        d.finish(&mut sink)?;
        Ok(((d.format(), d.stats(), shown), sums))
    })
    .map_err(|s| (s.failure.code, s.failure.message))
}

#[test]
fn hands_on_libvpxs_frames_described_and_counted_as_the_gpu_path_does() {
    let streams = streams();
    assert_eq!(streams.len(), 36);
    let (mut deep, mut dropped, mut skipped, mut resized) = (0, 0, 0, 0);
    for path in streams {
        let name = path.file_stem().unwrap().to_string_lossy().into_owned();
        let whole = chunks(&path);
        // Whole; from a third and half of it on, as a stream cut anywhere; and with the chunk
        // half way broken off.
        let mut broken = whole.clone();
        let half = &mut broken[whole.len() / 2];
        half.truncate(half.len() / 2);
        let from = |at: usize| whole[at..].to_vec();
        for (n, chunks) in [
            whole.clone(),
            from(whole.len() / 3),
            from(whole.len() / 2),
            broken,
        ]
        .iter()
        .enumerate()
        {
            let (own, sums) = on_the_processor(chunks, 1).unwrap();
            let threaded = on_the_processor(chunks, 3).unwrap();
            assert_eq!(threaded, (own.clone(), sums.clone()), "{name}, cut {n}");
            if n == 0 {
                assert_eq!(sums, crcs(&path.with_extension("crc")), "{name}");
                deep += usize::from(own.0.unwrap().bit_depth == 10);
                resized += usize::from(name.contains("resize"));
            }
            let gpu = on_a_gpu(chunks);
            // The processor's decoder also starts at an intra-only frame, which the GPU path
            // passes over.
            if own.1.skipped_pictures < gpu.1.skipped_pictures {
                assert!(n > 0 && own.1.pictures > gpu.1.pictures, "{name}, cut {n}");
                continue;
            }
            assert_eq!(own, gpu, "{name}, cut {n}");
            skipped += own.1.skipped_pictures;
            dropped += own.1.dropped_pictures;
        }
    }
    assert!(deep >= 3 && resized == 2 && dropped > 0 && skipped > 0);
}

#[test]
fn refuses_what_isnt_4_2_0_of_8_or_10_bits() {
    let own = crates().join("pieria-vp9/tests/files");
    for (name, what) in [
        ("four-four-four", "chroma other than 4:2:0"),
        ("twelve", "12 bits a sample"),
    ] {
        let (code, message) =
            on_the_processor(&chunks(&own.join(format!("{name}.ivf"))), 2).unwrap_err();
        assert_eq!(code, 4, "{name}");
        assert!(message.contains(what), "{name}: {message}");
    }
    // A later key frame of another bit depth, which no GPU session opened for the first takes.
    let mut deeper = chunks(&own.join("altref.ivf"));
    deeper.extend(chunks(&own.join("ten.ivf")));
    for threads in [1, 3] {
        let (code, message) = on_the_processor(&deeper, threads).unwrap_err();
        assert_eq!(code, 4);
        assert!(message.contains("bit depth changes"), "{message}");
    }
}

/// Runs `gpu-decode IN -o OUT` with no `--api`, OUT ending in `ending`: its summary or its
/// failure, and the bytes written, none where it left no file.
fn under_auto(input: &Path, ending: &str) -> (Result<Summary, Failure>, Option<Vec<u8>>) {
    let name = input.file_name().unwrap().to_string_lossy();
    let name = format!("pieria-vp9-{}-{name}.{ending}", std::process::id());
    let out = std::env::temp_dir().join(name);
    let command = [input.into(), "-o".into(), out.clone().into()];
    let result = decode(&options(&command).unwrap());
    let written = std::fs::read(&out).ok();
    let _ = std::fs::remove_file(&out);
    (result, written)
}

#[test]
fn auto_decodes_vp9_on_the_processor_where_no_gpu_does() {
    if vp9_choice::here(&Limits::default()).is_some() {
        return;
    }
    let gpu = crates().join("pieria-gpu/tests/files");
    let cli = crates().join("pieria-cli/tests/files");
    let altref = crcs(&gpu.join("vp9-altref-256x144.crc"));
    let ten = crcs(&gpu.join("vp9-ten-bit-256x144.crc"));
    for (file, want, bits) in [
        (gpu.join("vp9-altref-256x144.ivf"), &altref, 8),
        (cli.join("vp9-altref-256x144.webm"), &altref, 8),
        (cli.join("vp9-altref-256x144.mp4"), &altref, 8),
        (gpu.join("vp9-ten-bit-256x144.ivf"), &ten, 10),
    ] {
        let (summary, written) = under_auto(&file, "yuv");
        let s = summary.unwrap_or_else(|f| panic!("{}: {}", file.display(), f.message));
        assert_eq!((s.api, s.device.as_str()), ("cpu", "processor"));
        assert_eq!((s.codec, s.bit_depth), ("vp9", bits));
        assert_eq!((s.width, s.height), (256, 144));
        assert_eq!(s.frames, want.len() as u64, "{}", file.display());
        let bytes = 256 * 144 * 3 / 2 * if bits == 10 { 2 } else { 1 };
        let written = written.unwrap();
        let frames: Vec<u32> = written.chunks(bytes).map(crc32).collect();
        assert_eq!(&frames, want, "{}", file.display());
    }
    // What the decoder refuses leaves no output, raw or YUV4MPEG2.
    for name in ["vp9-four-four-four.webm", "vp9-twelve-bit.webm"] {
        for ending in ["yuv", "y4m"] {
            let (refused, written) = under_auto(&cli.join(name), ending);
            assert_eq!(refused.unwrap_err().code, 4, "{name}");
            assert_eq!(written, None, "{name}");
        }
    }
}
