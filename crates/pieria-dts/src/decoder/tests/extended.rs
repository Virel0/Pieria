//! Crafted streams with the core's extensions, XCH, XXCH and X96, in the core frame and in a
//! DTS-HD substream; the probes they were observed with in ffmpeg's decoder
//! (`docs/observations/dts-extensions.md`); and what the decoder makes of them.

use super::writer::{self, Extension, Spec, X96, XxchSet};
use super::{Decoder, five_one, stream};

/// The speakers of table 6-22.
const C: u32 = 0x1;
const LS: u32 = 0x8;
const CS: u32 = 0x40;
const LSR: u32 = 0x80;
const RSR: u32 = 0x100;
const LSS: u32 = 0x200;
const RSS: u32 = 0x400;
/// The speakers an XXCH header gives the core of a 7.1 stream: C, L, R, LFE1, Lss and Rss.
pub(super) const SIDES: u32 = 0x627;

/// `n` extension channels coded as `core`'s first ones, with their own random content.
pub(super) fn channels(core: &Spec, n: usize) -> Spec {
    let mut s = core.clone();
    s.channels = n;
    s.lff = 0;
    s.dynamic_range = false;
    s.sum_front = false;
    s.sum_surround = false;
    s.extension = None;
    s.extended = true;
    s.subbands.truncate(n);
    s.vq_start.truncate(n);
    s.joinx = vec![0; n];
    s.thuff.truncate(n);
    s.shuff.truncate(n);
    s.bhuff.truncate(n);
    s.sel.truncate(n);
    s.adj.truncate(n);
    s
}

/// `value` for each channel of each set of `channels`.
fn each<T: Clone>(channels: &[usize], value: T) -> Vec<Vec<T>> {
    channels.iter().map(|&c| vec![value.clone(); c]).collect()
}

/// X96 for sets of `channels`, plain codes, every subband to 64.
pub(super) fn x96(channels: &[usize]) -> X96 {
    X96 {
        revision: 1,
        highres: false,
        start: 0,
        ends: each(channels, 64),
        joinx: each(channels, 0),
        shuff: each(channels, 5),
        bhuff: each(channels, 7),
        sel: each(channels, [0; 10]),
        abits: (1, 7),
        predict: false,
        literal: false,
    }
}

/// An extension with nothing in it yet.
pub(super) fn none() -> Extension {
    Extension {
        substream: false,
        xch: None,
        xxch: None,
        x96: None,
        xbr: None,
        xll: None,
    }
}

/// A smaller core than `five_one`'s: two subframes of two subsubframes, no scale factor
/// adjustments, which ffmpeg rounds (`docs/observations/dts-decoding.md`).
fn small() -> Spec {
    let mut s = five_one();
    s.subframes = vec![2, 2];
    s.top = 8;
    s.adj = vec![[0; 10]; 5];
    s
}

/// The 7.1 XXCH set: Lsr and Rsr, mixed into Lss and Rss and the centre, at `scale`.
pub(super) fn rears(core: &Spec, scale: u8) -> XxchSet {
    let mut set = channels(core, 2);
    set.top = 6;
    XxchSet {
        spec: set,
        mask: LSR | RSR,
        downmix: Some(writer::Downmix {
            embedded: true,
            scale,
            into: vec![
                (LSS | C, vec![0x40 | 55, 0x40 | 43]),
                (RSS, vec![0x40 | 55]),
            ],
        }),
    }
}

/// The committed crafted streams with extensions, by file name.
pub(super) fn crafted() -> Vec<(&'static str, Vec<u8>)> {
    specs()
        .into_iter()
        .map(|(name, spec, seed)| (name, stream(&spec, 2, seed)))
        .collect()
}

/// The specs of the committed crafted streams, with their names and seeds.
pub(super) fn specs() -> Vec<(&'static str, Spec, u64)> {
    // XCH over a core whose header says its surrounds carry the channel, as DTS ES does.
    let mut xch = small();
    xch.es = true;
    let mut cs = channels(&xch, 1);
    cs.top = 6;
    xch.extension = Some(Box::new(Extension {
        xch: Some(cs),
        ..none()
    }));
    // XXCH in the core frame: two channels with an embedded downmix.
    let mut xxch = small();
    xxch.extension = Some(Box::new(Extension {
        xxch: Some((SIDES, vec![rears(&xxch, 49)])),
        ..none()
    }));
    // X96 in the core frame: Huffman-coded bit allocation and scale factors, the
    // high-resolution quantizers, ADPCM prediction and vector-quantized subbands.
    let mut wide = small();
    let mut x = x96(&[5]);
    x.highres = true;
    x.start = 20;
    x.ends = vec![vec![40, 38, 36, 34, 33]];
    x.abits = (1, 10);
    x.shuff = vec![vec![0, 1, 2, 3, 4]];
    x.bhuff = vec![vec![0, 1, 2, 3, 7]];
    x.sel = vec![vec![[0, 1, 2, 3, 0, 4, 1, 2, 3, 5]; 5]];
    x.predict = true;
    wide.extension = Some(Box::new(Extension {
        x96: Some(x),
        ..none()
    }));
    // XXCH and X96 in a substream, as DTS-HD High Resolution at 96 kHz carries them, with joint
    // intensity in both X96 sets.
    let mut hra = small();
    let mut x = x96(&[5, 2]);
    x.abits = (1, 5);
    x.ends = vec![vec![48, 44, 32, 36, 33], vec![64, 32]];
    x.joinx = vec![vec![0, 0, 2, 0, 0], vec![0, 2]];
    hra.extension = Some(Box::new(Extension {
        substream: true,
        xxch: Some((SIDES, vec![rears(&hra, 55)])),
        x96: Some(x),
        ..none()
    }));
    // An XXCH set of three channels, which ffmpeg's decoder doesn't implement: frames a host
    // must leave to it.
    let mut refused = small();
    let mut set = rears(&refused, 49);
    set.spec = channels(&refused, 3);
    set.spec.top = 4;
    set.mask = CS | LSR | RSR;
    set.downmix = None;
    refused.extension = Some(Box::new(Extension {
        xxch: Some((SIDES, vec![set])),
        ..none()
    }));
    vec![
        ("ext-refused.dts", refused, 25),
        ("ext-xch.dts", xch, 21),
        ("ext-xxch.dts", xxch, 22),
        ("ext-x96.dts", wide, 23),
        ("ext-hra.dtshd", hra, 24),
    ]
}

/// Decodes every frame of `data`, and gives the last frame's speakers, rate and whether every
/// frame was complete.
fn decode(data: &[u8]) -> (Vec<u32>, u32, bool) {
    let mut decoder = Decoder::default();
    let (mut at, mut out) = (0, (Vec::new(), 0, true));
    while at < data.len() {
        let (frame, len) = decoder.decode(&data[at..]).unwrap();
        out = (
            frame.speakers.to_vec(),
            frame.audio.sample_rate,
            out.2 && frame.complete,
        );
        assert_eq!(
            frame.audio.len * frame.speakers.len(),
            frame.audio.samples.len()
        );
        at += len;
    }
    out
}

#[test]
fn extensions_add_channels_and_rate() {
    let files = &crafted()[1..];
    let (speakers, rate, complete) = decode(&files[0].1);
    assert_eq!(speakers, [0x2, C, 0x4, LS, 0x10, 0x20, CS]);
    assert_eq!((rate, complete), (48_000, true));
    // The XXCH header names the core's surrounds as the side surrounds.
    let (speakers, rate, _) = decode(&files[1].1);
    assert_eq!(speakers, [0x2, C, 0x4, LSS, RSS, 0x20, LSR, RSR]);
    assert_eq!(rate, 48_000);
    let (speakers, rate, _) = decode(&files[2].1);
    assert_eq!((speakers.len(), rate), (6, 96_000));
    let (speakers, rate, complete) = decode(&files[3].1);
    assert_eq!((speakers.len(), rate, complete), (8, 96_000, true));
}

#[test]
fn what_ffmpeg_doesnt_decode_is_stepped_over() {
    // XXCH sets of three channels, which ffmpeg's decoder doesn't implement; joint intensity in
    // an XXCH set; and X96 subbands filled with noise.
    let mut three = small();
    let mut set = rears(&three, 49);
    set.spec = channels(&three, 3);
    set.mask = CS | LSR | RSR;
    set.downmix = None;
    three.extension = Some(Box::new(Extension {
        xxch: Some((SIDES, vec![set])),
        ..none()
    }));
    let mut joint = small();
    let mut set = rears(&joint, 49);
    set.spec.joinx = vec![0, 1];
    set.spec.subbands = vec![32, 20];
    joint.extension = Some(Box::new(Extension {
        xxch: Some((SIDES, vec![set])),
        ..none()
    }));
    let mut noise = small();
    let mut x = x96(&[5]);
    x.abits = (0, 3);
    x.ends = vec![vec![40; 5]];
    noise.extension = Some(Box::new(Extension {
        x96: Some(x),
        ..none()
    }));
    for spec in [three, joint, noise] {
        let (speakers, rate, complete) = decode(&stream(&spec, 1, 30));
        assert_eq!((speakers.len(), rate, complete), (6, 48_000, false));
    }
}

#[test]
fn xch_is_unmixed_only_from_es_surrounds() {
    // Without the ES flag the surrounds are the core's; with it, the centre surround at −3 dB
    // comes out of them.
    let data = &crafted()[1].1;
    let mut plain = data.clone();
    let mut at = 0;
    while at < plain.len() {
        let size = pieria_headers::dts::parse_core(&plain[at..]).unwrap().size;
        // PCMR's low bit, the ES flag, is bit 97 of a frame without CRC words.
        plain[at + 12] &= !(1 << 6);
        at += size;
    }
    let (mut a, mut b) = (Decoder::default(), Decoder::default());
    let (es, _) = a.decode(data).unwrap();
    let (not, _) = b.decode(&plain).unwrap();
    let cs = es.audio.channel(6).unwrap();
    for (ch, mixed) in [(3, true), (4, true), (0, false)] {
        let (x, y) = (
            es.audio.channel(ch).unwrap(),
            not.audio.channel(ch).unwrap(),
        );
        for ((&x, &y), &c) in x.iter().zip(y).zip(cs) {
            let want = if mixed {
                y - std::f32::consts::FRAC_1_SQRT_2 * c
            } else {
                y
            };
            assert!((x - want).abs() < 1e-6, "channel {ch}: {x} against {want}");
        }
    }
}

/// Probe streams for observing ffmpeg's decoder, written into the folder `PIERIA_WRITE_PROBES`
/// names; they aren't test files.
#[test]
#[ignore = "writes probe streams for observation"]
fn write_probes() {
    let Some(out) = std::env::var_os("PIERIA_WRITE_PROBES") else {
        return;
    };
    for (name, data) in probes() {
        std::fs::write(std::path::Path::new(&out).join(name), data).unwrap();
    }
}

/// A change to an X96 probe.
type Variant = (&'static str, fn(&mut X96));

/// The probe streams, by file name.
fn probes() -> Vec<(String, Vec<u8>)> {
    let mut out = Vec::new();
    let base = five_one();
    let mut xch = base.clone();
    let mut cs = channels(&base, 1);
    cs.top = 4;
    cs.subbands = vec![20];
    xch.extension = Some(Box::new(Extension {
        xch: Some(cs),
        ..none()
    }));
    out.push(("xch.dts".to_string(), stream(&xch, 4, 11)));
    xch.es = true;
    out.push(("xch-es.dts".to_string(), stream(&xch, 4, 11)));
    out.extend(xxch_probes(&base));
    out.extend(x96_probes(&base));
    out
}

/// The XXCH probes, over `base`'s core.
fn xxch_probes(base: &Spec) -> Vec<(String, Vec<u8>)> {
    let mut out = Vec::new();
    // XXCH downmix scale and coefficient codes, the sign bit set and clear.
    for (scale, coef) in [
        (61, 0x40 | 61),
        (49, 0x40 | 49),
        (55, 55),
        (40, 0x40 | 20),
        (11, 0x40 | 1),
    ] {
        let mut x = base.clone();
        let mut set = rears(base, scale);
        set.spec = channels(base, 2);
        set.downmix = Some(writer::Downmix {
            embedded: true,
            scale,
            into: vec![(LSS, vec![coef]), (RSS, vec![coef])],
        });
        x.extension = Some(Box::new(Extension {
            xxch: Some((SIDES, vec![set])),
            ..none()
        }));
        out.push((format!("xxch-{scale}-{coef}.dts"), stream(&x, 3, 12)));
    }
    // A set of three channels, and joint intensity within a set: `JOINX` j in its second
    // channel.
    let mut three = base.clone();
    let mut set = rears(base, 49);
    set.spec = channels(base, 3);
    set.mask = CS | LSR | RSR;
    set.downmix = None;
    three.extension = Some(Box::new(Extension {
        xxch: Some((SIDES, vec![set])),
        ..none()
    }));
    out.push(("xxch-three.dts".to_string(), stream(&three, 3, 16)));
    for j in [1u8, 2] {
        let mut joint = base.clone();
        let mut set = rears(base, 49);
        set.spec = channels(base, 2);
        set.spec.subbands = vec![32, 20];
        set.spec.joinx = vec![0, j];
        set.downmix = None;
        joint.extension = Some(Box::new(Extension {
            xxch: Some((SIDES, vec![set])),
            ..none()
        }));
        out.push((format!("xxch-joint{j}.dts"), stream(&joint, 3, 16)));
    }
    out
}

/// The X96 probes, over a smaller core than `base`'s, which X96's 4,096 bytes a frame fit.
fn x96_probes(base: &Spec) -> Vec<(String, Vec<u8>)> {
    let mut out = Vec::new();
    let mut x = base.clone();
    x.top = 6;
    x.subframes = vec![2, 2];
    let mut wide = x96(&[5]);
    wide.abits = (1, 4);
    wide.ends = vec![vec![48, 44, 40, 36, 33]];
    let variants: [Variant; 7] = [
        ("plain", |_| {}),
        ("highres", |w| {
            w.highres = true;
            w.abits = (2, 12);
            w.start = 27;
            w.ends = vec![vec![34, 33, 33, 33, 33]];
        }),
        ("highres-literal", |w| {
            w.highres = true;
            w.literal = true;
            w.abits = (2, 12);
            w.start = 27;
            w.ends = vec![vec![34, 33, 33, 33, 33]];
        }),
        ("noise", |w| w.abits = (0, 3)),
        ("rev8", |w| {
            w.revision = 8;
            w.start = 32;
        }),
        ("adpcm", |w| w.predict = true),
        ("huffman", |w| {
            w.shuff = vec![vec![0, 1, 2, 3, 4]];
            w.bhuff = vec![vec![0, 1, 2, 3, 6]];
            w.sel = vec![vec![[0, 1, 2, 3, 0, 4, 0, 0, 0, 0]; 5]];
        }),
    ];
    for (name, change) in variants {
        let mut w = wide.clone();
        change(&mut w);
        let mut v = x.clone();
        v.extension = Some(Box::new(Extension {
            x96: Some(w),
            ..none()
        }));
        out.push((format!("x96-{name}.dts"), stream(&v, 3, 15)));
    }
    // The second X96 set's `JOINX96`, 1 or 2 for its second channel.
    for j in [1u8, 2] {
        let mut hra = x.clone();
        let mut w = x96(&[5, 2]);
        w.abits = (1, 4);
        w.ends = vec![vec![48, 44, 40, 36, 33], vec![64, 32]];
        w.joinx[1] = vec![0, j];
        hra.extension = Some(Box::new(Extension {
            substream: true,
            xxch: Some((SIDES, vec![rears(&hra, 55)])),
            x96: Some(w),
            ..none()
        }));
        out.push((format!("hra-joint{j}.dtshd"), stream(&hra, 3, 14)));
    }
    out
}
