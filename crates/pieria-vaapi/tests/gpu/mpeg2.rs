//! MPEG-2 decoded through VA-API, compared with `pieria-mpeg2`'s frames: H.262 leaves the inverse
//! DCT's last bit to the decoder (Annex A), so a driver's samples may differ from them, by more
//! the further a frame is from the last I-frame.

use pieria_core::Limits;
use pieria_gpu::decode::Frame;
use pieria_vaapi::{Process, Vaapi};

/// A frame as it is put out: its size, its tag, and its samples as NV12.
type Shown = ([u32; 2], Option<u64>, Vec<u8>);

/// One of `pieria-mpeg2`'s test files.
fn file(name: &str) -> Vec<u8> {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../pieria-mpeg2/tests/files")
        .join(name);
    std::fs::read(path).unwrap()
}

/// The pieces a stream is pushed in.
fn pieces(data: &[u8]) -> impl Iterator<Item = (u64, &[u8])> {
    (0..).zip(data.chunks(1000))
}

/// What `pieria-mpeg2` makes of `data`.
fn on_the_processor(data: &[u8]) -> Vec<Shown> {
    let mut frames = Vec::new();
    let mut take = |p: &pieria_mpeg2::Picture<'_>| {
        let mut nv12: Vec<u8> = p.lines(0).flatten().copied().collect();
        for (cb, cr) in p.lines(1).zip(p.lines(2)) {
            nv12.extend(cb.iter().zip(cr).flat_map(|(&b, &r)| [b, r]));
        }
        frames.push(([p.sequence.width, p.sequence.height], p.tag, nv12));
    };
    let mut decoder = pieria_mpeg2::Decoder::new(Limits::default());
    for (n, piece) in pieces(data) {
        decoder.set_tag(Some(n));
        decoder.push(piece, &mut take).unwrap();
    }
    decoder.finish(&mut take).unwrap();
    frames
}

/// What the driver makes of `data`.
fn on_the_gpu(vaapi: &Vaapi, data: &[u8]) -> Vec<Shown> {
    processed(vaapi, data, None)
}

/// What the driver makes of `data`, each picture then processed as `process` says.
fn processed(vaapi: &Vaapi, data: &[u8], process: Option<Process>) -> Vec<Shown> {
    let mut frames = Vec::new();
    let mut take = |f: &Frame<'_>| {
        assert_eq!(f.order as usize, frames.len());
        frames.push((f.size, f.tag, f.data.to_vec()));
        Ok(())
    };
    let mut decoder = vaapi.mpeg2_decoder(None, &Limits::default());
    if let Some(process) = process {
        decoder.set_process(process);
    }
    for (n, piece) in pieces(data) {
        decoder.set_tag(Some(n));
        decoder.push(piece, &mut take).unwrap();
    }
    decoder.finish(&mut take).unwrap();
    frames
}

/// The largest difference between two streams' samples and the mean one, in thousandths, once
/// their frames were seen to be as many, of the same sizes, in the same order.
fn differences(got: &[Shown], want: &[Shown], what: &str) -> (u8, u64) {
    assert_eq!(got.len(), want.len(), "{what}: frames");
    let (mut most, mut sum, mut count) = (0, 0u64, 0u64);
    for (n, (got, want)) in got.iter().zip(want).enumerate() {
        assert_eq!((got.0, got.1), (want.0, want.1), "{what}: frame {n}");
        assert_eq!(got.2.len(), want.2.len(), "{what}: frame {n}");
        for (a, b) in got.2.iter().zip(&want.2) {
            most = most.max(a.abs_diff(*b));
            sum += u64::from(a.abs_diff(*b));
        }
        count += got.2.len() as u64;
    }
    (most, 1000 * sum / count.max(1))
}

/// Progressive and interlaced frame pictures, alternate scan, sizes that aren't whole macroblocks,
/// and field pictures, whose coefficients leave every inverse DCT one answer.
#[test]
#[ignore = "needs a GPU whose VA-API driver decodes MPEG-2"]
fn decodes_every_frame_nearly_as_pieria_s_decoder_does() {
    let vaapi = Vaapi::open().unwrap();
    for (name, most, mean) in [
        ("fields", 0, 0),
        ("progressive", 1, 100),
        ("interlaced", 1, 100),
        ("alternate", 1, 100),
        ("odd", 1, 100),
        ("odd-49x37", 1, 100),
    ] {
        let data = file(&format!("{name}.m2v"));
        let (got, want) = (on_the_gpu(&vaapi, &data), on_the_processor(&data));
        let seen = differences(&got, &want, name);
        assert!(seen.0 <= most && seen.1 <= mean, "{name}: {seen:?}");
    }
}

/// Sequences of other sizes, larger and smaller, progressive and interlaced, in one stream.
#[test]
#[ignore = "needs a GPU whose VA-API driver decodes MPEG-2"]
fn decodes_a_stream_that_changes_size() {
    let vaapi = Vaapi::open().unwrap();
    let names = ["odd-49x37", "interlaced", "fields", "progressive", "odd"];
    let data = names.map(|n| file(&format!("{n}.m2v"))).concat();
    let (got, want) = (on_the_gpu(&vaapi, &data), on_the_processor(&data));
    let mut sizes: Vec<_> = want.iter().map(|f| f.0).collect();
    sizes.dedup();
    assert!(sizes.len() > 2, "{sizes:?}");
    let seen = differences(&got, &want, "sizes");
    assert!(seen.0 <= 1 && seen.1 <= 100, "{seen:?}");
}

/// Pictures scaled to one size come out the same whether their stream follows one of another size,
/// for which the decoder opened another session, or stands alone.
#[test]
#[ignore = "needs a GPU whose VA-API driver decodes MPEG-2 and processes video"]
fn scales_a_stream_that_changes_size() {
    let vaapi = Vaapi::open().unwrap();
    let to = Process {
        size: Some([32, 32]),
        ..Process::default()
    };
    let streams = ["odd", "interlaced", "fields", "progressive"].map(|n| file(&format!("{n}.m2v")));
    let samples = |data: &[u8]| -> Vec<Vec<u8>> {
        let frames = processed(&vaapi, data, Some(to));
        assert!(frames.iter().all(|f| f.0 == [32, 32]));
        frames.into_iter().map(|f| f.2).collect()
    };
    let alone: Vec<_> = streams.iter().flat_map(|s| samples(s)).collect();
    assert_eq!(samples(&streams.concat()), alone);
}
