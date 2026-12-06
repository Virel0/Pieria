use std::path::{Path, PathBuf};

use pieria_ac3::{Decoder, Layout, Options as DecoderOptions};

use super::*;

fn args(list: &[&str]) -> Vec<OsString> {
    list.iter().map(OsString::from).collect()
}

fn file(name: &str) -> String {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../pieria-audio/tests/files");
    dir.join(name).to_string_lossy().into_owned()
}

/// A file in a folder of the test's own, removed with it.
struct Scratch(PathBuf);

impl Scratch {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("pieria-encode-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    fn path(&self, name: &str) -> String {
        self.0.join(name).to_string_lossy().into_owned()
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Every frame of a raw stream, decoded: the layout of each and the samples per channel.
fn decode_raw(path: &str) -> (Vec<Layout>, usize) {
    let data = std::fs::read(path).unwrap();
    let mut decoder = Decoder::new(DecoderOptions::default());
    let (mut layouts, mut samples, mut at) = (Vec::new(), 0, 0);
    while at < data.len() {
        let (frame, used) = decoder.decode(&data[at..]).unwrap();
        layouts.push(frame.layout);
        samples += frame.audio.len;
        at += used;
    }
    (layouts, samples)
}

#[test]
fn reads_its_options() {
    let o = options(&args(&[
        "--threads",
        "3",
        "in.mkv",
        "out.ac3",
        "--to",
        "ac3",
        "--stream",
        "2",
        "--bitrate",
        "448",
        "--dialnorm",
        "27",
        "--format",
        "mp4",
    ]))
    .unwrap();
    let got = (o.stream, o.kind, o.bit_rate, o.dialnorm, o.mp4, o.threads);
    assert_eq!(
        got,
        (Some(2), Kind::Ac3, Some(448_000), 27, true, Threads::new(3))
    );
    let o = options(&args(&["in.wav", "out.eac3", "--to", "eac3"])).unwrap();
    assert_eq!(
        (o.stream, o.kind, o.bit_rate, o.mp4),
        (None, Kind::Eac3, None, false)
    );
    for bad in [
        &["in.wav", "--to", "eac3"][..],
        &["in.wav", "out"],
        &["in.wav", "out", "x", "--to", "eac3"],
        &["in.wav", "out", "--to", "dts"],
        &["in.wav", "out", "--to", "eac3", "--dialnorm", "0"],
        &["in.wav", "out", "--to", "eac3", "--format", "ts"],
        &["in.wav", "out", "--to", "eac3", "--threads", "0"],
        &["in.wav", "out", "--to", "eac3", "--loud"],
    ] {
        assert_eq!(options(&args(bad)), None, "{bad:?}");
    }
    assert!(wanted(&args(&["a", "b", "--to", "ac3"])));
    assert!(!wanted(&args(&["a", "b", "--to", "alac"])));
}

/// 5.1 PCM at 8 kHz comes out as 5.1 E-AC-3 at 32 kHz, every sample after the priming, and the
/// same bytes on one thread as on several.
#[test]
fn encodes_a_file_to_raw_frames() {
    let dir = Scratch::new("raw");
    let (one, four) = (dir.path("one.eac3"), dir.path("four.eac3"));
    let wav = file("pcm.wav");
    run(&args(&[&wav, &one, "--to", "eac3", "--threads", "1"])).unwrap();
    let many = [
        &wav,
        &four,
        "--to",
        "eac3",
        "--threads",
        "4",
        "--bitrate",
        "448",
    ];
    run(&args(&many)).unwrap();
    assert_eq!(std::fs::read(&one).unwrap(), std::fs::read(&four).unwrap());
    let (layouts, samples) = decode_raw(&one);
    assert!(layouts.iter().all(|&l| l
        == Layout {
            acmod: 7,
            lfe: true
        }));
    // The source's samples, four times as many at the new rate, and the priming fit.
    let mut source = 0u64;
    pieria_audio::each_block(
        &open(&wav.into()).unwrap(),
        None,
        &Limits::default(),
        |a, _| {
            source += a.len() as u64;
            Ok(ControlFlow::Continue(()))
        },
    )
    .unwrap();
    let needed = (4 * source as usize + 256).div_ceil(1536) * 1536;
    assert_eq!(samples, needed);
}

/// AC-3 in an MP4 file reads back through Pieria's own audio decoding.
#[test]
fn encodes_a_file_to_mp4() {
    let dir = Scratch::new("mp4");
    let out = dir.path("out.mp4");
    run(&args(&[
        &file("flac.flac"),
        &out,
        "--to",
        "ac3",
        "--format",
        "mp4",
    ]))
    .unwrap();
    let mut channels = 0;
    let decoded = pieria_audio::each_block(
        &open(&out.into()).unwrap(),
        None,
        &Limits::default(),
        |a, _| {
            channels = match a {
                Audio::Int(b) => b.channels,
                Audio::Float(b) => b.channels,
            };
            Ok(ControlFlow::Continue(()))
        },
    )
    .unwrap();
    assert_eq!(decoded.codec, pieria_probe::Codec::Ac3);
    assert_eq!(channels, 2);
    assert!(decoded.samples > 0);
}

#[test]
fn tells_why_it_stopped() {
    let dir = Scratch::new("status");
    let out = dir.path("out.ac3");
    let code = |list: &[&str]| run(&args(list)).map_err(|f| f.code).err();
    // Four channels with no speakers named: no AC-3 layout.
    assert_eq!(code(&[&file("pcm-four.mka"), &out, "--to", "ac3"]), Some(4));
    // A bit rate AC-3 doesn't have.
    assert_eq!(
        code(&[&file("flac.flac"), &out, "--to", "ac3", "--bitrate", "100"]),
        Some(2)
    );
    assert_eq!(code(&[&file("missing.wav"), &out, "--to", "ac3"]), Some(3));
    let nowhere = dir.path("no/such/folder/out.ac3");
    assert_eq!(
        code(&[&file("flac.flac"), &nowhere, "--to", "ac3"]),
        Some(1)
    );
}

#[test]
fn folds_sources_ac3_has_no_layout_for_into_5_1() {
    let dir = Scratch::new("fold");
    let flac = |name: &str| {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../pieria-flac/tests/files");
        dir.join(name).to_string_lossy().into_owned()
    };
    // 7.1 and 6.1 FLAC: 5.1 with the side pair, as ffmpeg makes them.
    for name in ["channels-8.flac", "channels-7.flac"] {
        let out = dir.path(&format!("{name}.eac3"));
        run(&args(&[&flac(name), &out, "--to", "eac3"])).unwrap();
        let (layouts, samples) = decode_raw(&out);
        assert!(samples > 0, "{name}");
        assert!(
            layouts.iter().all(|l| *l
                == Layout {
                    acmod: 7,
                    lfe: true
                }),
            "{name}"
        );
    }
}

#[test]
fn an_mp4_skips_the_priming_and_ends_with_the_audio() {
    let dir = Scratch::new("edit");
    let out = dir.path("out.mp4");
    // At 48 kHz, which E-AC-3 has, so nothing is resampled.
    let source = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../pieria-flac/tests/files/rate-48000.flac")
        .to_string_lossy()
        .into_owned();
    run(&args(&[&source, &out, "--to", "eac3", "--format", "mp4"])).unwrap();
    let samples = |path: &str| {
        pieria_audio::each_block(
            &open(&path.into()).unwrap(),
            None,
            &Limits::default(),
            |_, _| Ok(ControlFlow::Continue(())),
        )
        .unwrap()
        .samples
    };
    // Through the edit list, as many samples as the source has.
    assert_eq!(samples(&out), samples(&source));
    let movie = pieria_mp4::read(&open(&out.into()).unwrap(), &Limits::default()).unwrap();
    let edit = movie.tracks[0].edits[0];
    assert_eq!(edit.media_time, Some(pieria_ac3::PRIMING as u64));
    assert_eq!(edit.duration, samples(&source));
}
