//! Lossless (XLL) audio at 96 kHz over a 48 kHz core, with X96 or without: crafted streams
//! whose lossless frames have zero residual, so that ffmpeg's decode of them is its fixed-point
//! decode of the core at twice its rate; the probes they were observed with
//! (`docs/observations/dts-fixed-core.md`); and XBR over X96 in floating point.

use super::extended::{SIDES, channels, none, rears, x96};
use super::rate::{small, xbr};
use super::writer::{Extension, Spec, X96, zero, zero_at};
use super::{Decoder, stream};

/// `spec` with a zero-residual lossless frame over the speakers of `mask` after each core frame,
/// at twice the core's rate: 96 kHz, or 88.2 kHz over a 44.1 kHz core.
fn lossless(mut spec: Spec, mask: u32) -> Spec {
    let samples = spec.subframes.iter().sum::<usize>() * 8 * 32 * 2;
    let rate = if spec.sfreq == 8 { 7 } else { 13 };
    let ext = spec.extension.get_or_insert_with(|| Box::new(none()));
    ext.xll = Some((zero_at(mask, samples, rate), mask.count_ones() as usize));
    spec
}

/// `core` with X96 `x`, in its frame or a substream.
fn with_x96(core: &Spec, x: X96, substream: bool) -> Spec {
    let mut s = core.clone();
    s.extension = Some(Box::new(Extension {
        substream,
        x96: Some(x),
        ..none()
    }));
    s
}

/// X96 of a few subbands above the core's, for the core's 5 channels.
fn narrow_x96() -> X96 {
    let mut x = x96(&[5]);
    x.abits = (2, 3);
    x.start = 27;
    x.ends = vec![vec![34, 33, 33, 33, 33]];
    x
}

/// A 3/2 core with the 7-bit scale factor table's indexes from `lo` to `hi`: high ones give
/// slots whose subband sample magnitudes sum past 2^22.
fn loud(lo: i32, hi: i32) -> Spec {
    let mut s = small();
    s.lff = 0;
    s.bhuff = vec![6; 5];
    s.shuff = vec![6; 5];
    s.sel = vec![[0; 10]; 5];
    s.top = 8;
    s.loud = Some((lo, hi));
    s
}

/// A 7.1 stream at 96 kHz as DTS-HD High Resolution carries it: XXCH, X96 for the core's and
/// the XXCH set's channels, and XBR for both, in a substream.
fn high_resolution() -> Spec {
    let mut hra = small();
    let mut x = x96(&[5, 2]);
    x.abits = (1, 3);
    x.start = 24;
    x.ends = vec![vec![36, 34, 33, 33, 33], vec![36, 33]];
    hra.extension = Some(Box::new(Extension {
        substream: true,
        xxch: Some((SIDES, vec![rears(&hra, 55)])),
        x96: Some(x),
        xbr: Some(xbr(&[5, 2], 10)),
        ..none()
    }));
    hra
}

/// The committed streams, which `tests/files/make.sh` writes: lossless audio at 96 kHz over a
/// 5.1 core with X96 and XBR in its frame and substream; over a loud 3/2 core; over a 7.1
/// stream as DTS-HD High Resolution carries it; and that stream lossy, XBR over X96.
pub(super) fn crafted() -> Vec<(&'static str, Vec<u8>)> {
    let mut core = small();
    core.extension = Some(Box::new(Extension {
        x96: Some(narrow_x96()),
        xbr: Some(xbr(&[5], 10)),
        ..none()
    }));
    vec![
        ("xll-x96.dtshd", stream(&lossless(core, 0x3F), 3, 61)),
        (
            "xll-x96-loud.dtshd",
            stream(&lossless(loud(80, 96), 0x1F), 2, 62),
        ),
        (
            "xll-x96-hra.dtshd",
            stream(&lossless(high_resolution(), 0x7A7), 2, 63),
        ),
        ("ext-x96-xbr.dtshd", stream(&high_resolution(), 2, 64)),
    ]
}

#[test]
fn wide_crafted_files_are_current() {
    let folder = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/files");
    for (name, data) in crafted() {
        if let Some(out) = std::env::var_os("PIERIA_WRITE_CRAFTED") {
            std::fs::write(std::path::Path::new(&out).join(name), &data).unwrap();
        } else {
            let committed = std::fs::read(folder.join(name)).unwrap();
            assert!(
                committed == data,
                "{name} differs from what the writer makes"
            );
        }
    }
}

#[test]
fn xbr_over_x96_is_decoded() {
    // XBR's residuals go to the core's subbands under the 64-band bank: the frame is whole, and
    // the residuals change it.
    let spec = high_resolution();
    let data = stream(&spec, 1, 64);
    let mut decoder = Decoder::default();
    let (frame, _) = decoder.decode(&data).unwrap();
    assert!(frame.complete && !frame.damaged);
    assert_eq!(frame.audio.sample_rate, 96_000);
    let with = frame.audio.samples.to_vec();
    let mut without = spec;
    without.extension.as_mut().unwrap().xbr = None;
    let mut decoder = Decoder::default();
    let (frame, _) = decoder.decode(&stream(&without, 1, 64)).unwrap();
    assert_ne!(frame.audio.samples, with);
}

/// Decodes the first frame of `spec`'s stream in fixed point; gives its samples per channel, or
/// the error.
fn fixed(spec: &Spec) -> Result<usize, pieria_core::Error> {
    let mut decoder = crate::FixedDecoder::default();
    decoder.decode(&stream(spec, 1, 65)).map(|f| f.len)
}

#[test]
fn the_lossless_rate_sets_the_cores() {
    // 32 slots: 1,024 samples at 48 kHz, 2,048 through the 64-band bank.
    let mut base = small();
    base.lff = 0;
    let with = with_x96(&base, narrow_x96(), false);
    assert_eq!(fixed(&lossless(with.clone(), 0x1F)).unwrap(), 2048);
    assert_eq!(fixed(&lossless(base.clone(), 0x1F)).unwrap(), 2048);
    let mut narrow = with;
    narrow.extension.as_mut().unwrap().xll = Some((zero(0x1F, 1024), 5));
    assert_eq!(fixed(&narrow).unwrap(), 1024);
    // ffmpeg's decoder refuses 88.2 kHz over a 44.1 kHz core: the core stays at its rate, so the
    // lossless audio over it is refused.
    let mut k44 = base.clone();
    k44.sfreq = 8;
    assert_eq!(fixed(&lossless(k44, 0x1F)).unwrap(), 1024);
    // X96 without lossless audio: the rate isn't known.
    let lossy = with_x96(&base, narrow_x96(), false);
    assert!(matches!(
        fixed(&lossy),
        Err(pieria_core::Error::Unsupported { .. })
    ));
}

#[test]
fn a_change_of_rate_rebuilds_the_state() {
    // A frame at 96 kHz, then one under lossless audio at 48 kHz: the 32-band banks missed a
    // frame, so it is held back.
    let mut base = small();
    base.lff = 0;
    let wide = lossless(base.clone(), 0x1F);
    let mut narrow = base;
    narrow.extension = Some(Box::new(none()));
    narrow.extension.as_mut().unwrap().xll = Some((zero(0x1F, 1024), 5));
    let mut decoder = crate::FixedDecoder::default();
    assert_eq!(decoder.decode(&stream(&wide, 1, 66)).unwrap().len, 2048);
    let e = decoder.decode(&stream(&narrow, 1, 67)).unwrap_err();
    assert!(matches!(e, pieria_core::Error::Invalid { .. }), "{e:?}");
}

/// Six frames of `spec` with a bit of the fourth frame's lossless header broken, and where each
/// frame starts, the end included.
fn damaged(spec: &Spec) -> (Vec<u8>, Vec<usize>) {
    let mut data = stream(spec, 6, 68);
    let mut starts = vec![0];
    while let Some(&at) = starts.last().filter(|&&at| at < data.len()) {
        starts.push(at + pieria_headers::dts::describe(&data[at..]).unwrap().size());
    }
    let sync = 0x41A2_9547u32.to_be_bytes();
    let xll = (starts[3]..starts[4])
        .find(|&i| data[i..i + 4] == sync)
        .unwrap();
    data[xll + 6] ^= 0x10;
    (data, starts)
}

/// Decodes `data`, its frames starting at `starts`, as a host does: each core in fixed point and
/// the lossless audio over it, saying when that audio is lost; gives, for each frame, whether
/// its core decoded and whether its lossless audio came out.
fn host(data: &[u8], starts: &[usize]) -> Vec<(bool, bool)> {
    let (mut fixed, mut lossless) = (crate::FixedDecoder::default(), crate::Lossless::default());
    let mut out = Vec::new();
    for w in starts.windows(2) {
        let frame = &data[w[0]..w[1]];
        let core = fixed
            .decode(frame)
            .map(|f| (f.speakers, f.len, f.samples.to_vec()));
        let decoded = core.is_ok();
        let ok = core.is_ok_and(|(mask, len, samples)| {
            let core = crate::Core {
                mask,
                len,
                samples: &samples,
            };
            let lossless = crate::lossless_data(frame).and_then(|f| {
                lossless
                    .decode(f.unwrap().xll, true, Some(core))
                    .map(|_| ())
            });
            lossless.is_ok()
        });
        if decoded && !ok {
            fixed.lost();
        }
        out.push((decoded, ok));
    }
    out
}

#[test]
fn damaged_lossless_audio_at_96_khz_holds_the_next_frame_back() {
    // 5.1 under lossless audio at 96 kHz with X96 in the core frame, in a substream and none,
    // a bit of the fourth frame's lossless header broken. That frame's core still decodes at
    // the rate the frames before gave; ffmpeg's decoder decodes the frame lossy through the
    // same 64-band banks, so the fifth frame's history differs and it is held back; the sixth
    // comes out (`docs/observations/dts-fixed-core.md`).
    let five = small();
    let specs = [
        with_x96(&five, narrow_x96(), false),
        with_x96(&five, narrow_x96(), true),
        five.clone(),
    ];
    for spec in specs {
        let (data, starts) = damaged(&lossless(spec, 0x3F));
        let got = host(&data, &starts);
        let want = [
            (true, true),
            (true, true),
            (true, true),
            (true, false),
            (false, false),
            (true, true),
        ];
        assert_eq!(got, want);
    }
    // At 48 kHz the frame after is ffmpeg's, so only the damaged frame is lost.
    let mut at48 = five;
    at48.extension = Some(Box::new(none()));
    at48.extension.as_mut().unwrap().xll = Some((zero(0x3F, 1024), 6));
    let (data, starts) = damaged(&at48);
    let got: Vec<bool> = host(&data, &starts).iter().map(|f| f.1).collect();
    assert_eq!(got, [true, true, true, false, true, true]);
}

/// Probe streams for observing ffmpeg's decoder, written into the folder `PIERIA_WRITE_PROBES`
/// names; they aren't test files.
#[test]
#[ignore = "writes probe streams for observation"]
fn write_wide_probes() {
    let Some(out) = std::env::var_os("PIERIA_WRITE_PROBES") else {
        return;
    };
    for (name, data) in probes() {
        std::fs::write(std::path::Path::new(&out).join(name), data).unwrap();
    }
}

/// The probes, by file name.
fn probes() -> Vec<(String, Vec<u8>)> {
    let mut base = small();
    base.lff = 0;
    let mut x = x96(&[5]);
    x.abits = (2, 6);
    x.ends = vec![vec![40, 38, 36, 34, 33]];
    let mut out = Vec::new();
    let mut add = |name: &str, spec: Spec, frames: usize, seed: u64| {
        out.push((format!("w-{name}.dtshd"), stream(&spec, frames, seed)));
    };
    // X96 in the core frame and in a substream, and none: ffmpeg's lossless output is the
    // core through the 64-band bank all the same.
    add(
        "plain",
        lossless(with_x96(&base, x.clone(), false), 0x1F),
        3,
        40,
    );
    add(
        "sub",
        lossless(with_x96(&base, x.clone(), true), 0x1F),
        3,
        40,
    );
    add("bare", lossless(base.clone(), 0x1F), 3, 40);
    // Lossless audio at 48 kHz over a core with X96: the core at 48 kHz.
    let mut narrow = with_x96(&base, x.clone(), false);
    narrow.extension.as_mut().unwrap().xll = Some((zero(0x1F, 1024), 5));
    add("narrow", narrow, 3, 40);
    // Single subband samples, a few a frame, whose responses give the modulation and window.
    let mut sparse = base.clone();
    sparse.sparse = 600;
    sparse.top = 12;
    add(
        "sparse",
        lossless(with_x96(&sparse, narrow_x96(), false), 0x1F),
        100,
        41,
    );
    // The LFE channel, with the core and nearly alone.
    let lfe = small();
    add(
        "lfe",
        lossless(with_x96(&lfe, narrow_x96(), false), 0x3F),
        40,
        42,
    );
    let mut alone = lfe.clone();
    alone.sparse = 100_000;
    add("lfe-only", lossless(alone, 0x3F), 60, 43);
    // Slots whose magnitudes sum around 2^22, and far past it.
    add("edge76", lossless(loud(76, 92), 0x1F), 100, 146);
    add("edge80", lossless(loud(80, 96), 0x1F), 100, 150);
    add("edge82", lossless(loud(82, 90), 0x1F), 1500, 99);
    add("loudest", lossless(loud(84, 108), 0x1F), 40, 58);
    let mut louder = loud(84, 108);
    louder.top = 12;
    add("loudest12", lossless(louder, 0x1F), 40, 62);
    // XCH, XXCH in the core frame and in a substream, XBR, and all of them as DTS-HD High
    // Resolution carries them; and XBR over X96 lossy.
    let mut xch = base.clone();
    xch.lff = 2;
    xch.es = true;
    let mut cs = channels(&xch, 1);
    cs.top = 6;
    xch.extension = Some(Box::new(Extension {
        xch: Some(cs),
        ..none()
    }));
    add("xch", lossless(xch, 0x7F), 6, 46);
    for (name, substream) in [("xxch", false), ("xxch-sub", true)] {
        let mut xxch = small();
        let set = rears(&xxch, 55);
        xxch.extension = Some(Box::new(Extension {
            substream,
            xxch: Some((SIDES, vec![set])),
            ..none()
        }));
        add(name, lossless(xxch, 0x7A7), 6, 47);
    }
    let mut over_xbr = base.clone();
    over_xbr.extension = Some(Box::new(Extension {
        x96: Some(narrow_x96()),
        xbr: Some(xbr(&[5], 32)),
        ..none()
    }));
    add("xbr", lossless(over_xbr.clone(), 0x1F), 6, 48);
    add("xbr-lossy", over_xbr, 6, 48);
    let mut over_xbr = base.clone();
    over_xbr.extension = Some(Box::new(Extension {
        substream: true,
        x96: Some(x.clone()),
        xbr: Some(xbr(&[5], 32)),
        ..none()
    }));
    add("xbr-lossy-sub", over_xbr, 6, 51);
    add("hra", lossless(high_resolution(), 0x7A7), 6, 52);
    add("hra-lossy", high_resolution(), 6, 52);
    // A 44.1 kHz core under lossless audio at 88.2 kHz, which ffmpeg's decoder refuses.
    let mut k44 = base;
    k44.sfreq = 8;
    add(
        "44k",
        lossless(with_x96(&k44, narrow_x96(), false), 0x1F),
        6,
        49,
    );
    out.extend(damage_probes());
    out
}

/// 60 frames of 5.1 under lossless audio with X96 in the core frame, in a substream, and none,
/// and at 48 kHz, for observing damage to one frame's lossless audio (a bit of frame 30's
/// lossless header broken after writing).
fn damage_probes() -> Vec<(String, Vec<u8>)> {
    let five = small();
    let mut at48 = five.clone();
    at48.extension = Some(Box::new(none()));
    at48.extension.as_mut().unwrap().xll = Some((zero(0x3F, 1024), 6));
    [
        ("core", lossless(with_x96(&five, narrow_x96(), false), 0x3F)),
        ("sub", lossless(with_x96(&five, narrow_x96(), true), 0x3F)),
        ("none", lossless(five.clone(), 0x3F)),
        ("48", at48),
    ]
    .into_iter()
    .map(|(name, spec)| (format!("w-dmg-{name}.dtshd"), stream(&spec, 60, 69)))
    .collect()
}
