//! XXCH layouts: one to four channel sets of one or two channels, the speakers the header gives
//! the core, in the core frame and in a DTS-HD substream; the probes that tell which of them
//! ffmpeg's decoder decodes (`docs/observations/dts-extensions.md`), and that a frame with one it
//! doesn't is marked incomplete.

use super::extended::{SIDES, channels};
use super::rate::small;
use super::stream;
use super::writer::{Downmix, Extension, Spec, XxchSet, zero};

/// The speakers of table 6-22 the probes take.
const LS: u32 = 0x8;
const RS: u32 = 0x10;
const CS: u32 = 0x40;
const LSR: u32 = 0x80;
const RSR: u32 = 0x100;
const LSS: u32 = 0x200;
const RSS: u32 = 0x400;
const LC: u32 = 0x800;
const RC: u32 = 0x1000;
const LH: u32 = 0x2000;
const CH: u32 = 0x4000;
const RH: u32 = 0x8000;
/// The speakers of a 5.1 core: C, L, R, Ls, Rs and LFE1.
const FIVE_ONE: u32 = 0x3F;

/// A layout: its name, the speakers the XXCH header gives the core, each set's speakers, and
/// whether ffmpeg's decoder decodes it as this decoder does.
type Layout = (&'static str, u32, Vec<u32>, bool);

/// The layouts probed, over a 5.1 core.
fn layouts() -> Vec<Layout> {
    vec![
        // One set: ffmpeg's decode matches.
        ("1", FIVE_ONE, vec![CS], true),
        ("1ch", FIVE_ONE, vec![CH], true),
        ("1lsr", FIVE_ONE, vec![LSR], true),
        ("2", SIDES, vec![LSR | RSR], true),
        ("2rears", FIVE_ONE, vec![LSR | RSR], true),
        ("2h", FIVE_ONE, vec![LH | RH], true),
        ("2h-sides", SIDES, vec![LH | RH], true),
        ("2c", FIVE_ONE, vec![LC | RC], true),
        // One surround named as the side one, the other not.
        ("m-42f", FIVE_ONE & !RS | RSS, vec![LH | RH], true),
        // More than one set: "not implemented", the core alone.
        ("1-1", FIVE_ONE, vec![CS, CH], false),
        ("1-1-rears", FIVE_ONE, vec![LSR, RSR], false),
        ("1-2", SIDES, vec![CS, LSR | RSR], false),
        ("2-1", SIDES, vec![LSR | RSR, CS], false),
        ("2-2", SIDES, vec![LSR | RSR, LH | RH], false),
        ("1-1-1", FIVE_ONE, vec![CS, CH, LC], false),
        ("2-2-2", SIDES, vec![LSR | RSR, LH | RH, LC | RC], false),
        ("1-1-1-1", FIVE_ONE, vec![CS, CH, LC, RC], false),
        (
            "2-2-2-2",
            FIVE_ONE,
            vec![LSR | RSR, LH | RH, LC | RC, LSS | RSS],
            false,
        ),
        // A set's side surround beside the core's surround on that side: ffmpeg leaves it out.
        ("1lss", FIVE_ONE, vec![LSS], false),
        ("2ss", FIVE_ONE, vec![LSS | RSS], false),
        ("2ss-rsr", FIVE_ONE & !RS | RSS, vec![LSS | RSR], false),
        // Core speakers other than the core's: ffmpeg says the masks disagree, the core alone.
        ("m-0", 0, vec![LH | RH], false),
        ("m-1f", FIVE_ONE & !0x20, vec![LH | RH], false),
        ("m-7f", FIVE_ONE | CS, vec![LH | RH], false),
        ("m-22f", FIVE_ONE & !RS | LSS, vec![LH | RH], false),
        ("m-607", SIDES & !0x20, vec![LH | RH], false),
        (
            "m-1a7",
            FIVE_ONE & !(LS | RS) | LSR | RSR,
            vec![LH | RH],
            false,
        ),
        ("m-ffff", 0xFFFF, vec![LH | RH], false),
    ]
}

/// A small core with XXCH sets for `masks` over the speakers `core` names, no downmix; in the
/// substream if `substream`.
fn layout(core: u32, masks: &[u32], substream: bool) -> Spec {
    let mut s = small();
    let sets = masks
        .iter()
        .map(|&mask| {
            let mut spec = channels(&s, mask.count_ones() as usize);
            spec.top = 6;
            XxchSet {
                spec,
                mask,
                downmix: None,
            }
        })
        .collect();
    s.extension = Some(Box::new(Extension {
        substream,
        xch: None,
        xxch: Some((core, sets)),
        x96: None,
        xbr: None,
        xll: None,
    }));
    s
}

/// `spec` with its last XXCH set mixed into `into` at −3 and −6 dB, scaled by −3 dB.
fn mixed(mut spec: Spec, into: u32) -> Spec {
    let ext = spec.extension.as_mut().unwrap();
    let set = ext.xxch.as_mut().unwrap().1.last_mut().unwrap();
    set.downmix = Some(Downmix {
        embedded: true,
        scale: 55,
        into: vec![(into, vec![0x40 | 55, 0x40 | 49])],
    });
    spec
}

/// `spec` with a lossless frame of zero residual after each core frame, for the speakers of
/// `mask`.
fn lossless(mut spec: Spec, mask: u32) -> Spec {
    let n = mask.count_ones() as usize;
    spec.extension.as_mut().unwrap().xll = Some((zero(mask, 1024), n));
    spec
}

/// The probes, by file name: each layout in the core frame and in the substream, a set of one
/// with a downmix alone and after another, and lossless audio over four layouts.
fn probes() -> Vec<(String, Vec<u8>)> {
    let mut out = Vec::new();
    for (place, substream) in [("core", false), ("sub", true)] {
        for (name, core, masks, _) in layouts() {
            let data = stream(&layout(core, &masks, substream), 4, 71);
            out.push((format!("xxch-{name}-{place}.dtshd"), data));
        }
        let one = mixed(layout(FIVE_ONE, &[CS], substream), LS | RS);
        out.push((format!("xxch-1dmix-{place}.dtshd"), stream(&one, 4, 72)));
        let two = mixed(layout(FIVE_ONE, &[CS, CH], substream), 0x1 | CS);
        out.push((format!("xxch-1-1dmix-{place}.dtshd"), stream(&two, 4, 72)));
    }
    for (name, core, masks, all) in [
        ("1-1", FIVE_ONE, vec![CS, LSR], 0xFF),
        ("2", SIDES, vec![LSR | RSR], 0x7A7),
        ("m-7f", FIVE_ONE | CS, vec![LSR | RSR], 0x1BF),
        ("2ss", FIVE_ONE, vec![LSS | RSS], 0x63F),
    ] {
        let spec = lossless(layout(core, &masks, true), all);
        out.push((format!("xll-{name}.dtshd"), stream(&spec, 4, 73)));
    }
    out
}

/// The committed crafted streams: two XXCH sets of one channel, a frame that ffmpeg's decoder
/// decodes to the core alone, without and with lossless audio of zero residual over them.
pub(super) fn crafted() -> Vec<(&'static str, Vec<u8>)> {
    let sets = layout(FIVE_ONE, &[CS, LSR], true);
    let over = lossless(sets.clone(), 0xFF);
    vec![
        ("ext-xxch-sets.dtshd", stream(&sets, 1, 74)),
        ("xll-ext-xxch-sets.dtshd", stream(&over, 1, 75)),
    ]
}

/// Probe streams for observing ffmpeg's decoder, written into the folder `PIERIA_WRITE_PROBES`
/// names; they aren't test files.
#[test]
#[ignore = "writes probe streams for observation"]
fn write_layout_probes() {
    let Some(out) = std::env::var_os("PIERIA_WRITE_PROBES") else {
        return;
    };
    for (name, data) in probes() {
        std::fs::write(std::path::Path::new(&out).join(name), data).unwrap();
    }
}

#[test]
fn layout_crafted_files_are_current() {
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

/// Whether every frame of `data` came complete from `Decoder` and from `FixedDecoder`, and the
/// channels of the last.
fn complete(data: &[u8]) -> (bool, bool, usize) {
    let (mut decoder, mut fixed) = (super::Decoder::default(), crate::FixedDecoder::default());
    let (mut at, mut out) = (0, (true, true, 0));
    while at < data.len() {
        let (frame, len) = decoder.decode(&data[at..]).unwrap();
        let channels = frame.speakers.len();
        out = (out.0 && frame.complete, out.1, channels);
        let f = fixed.decode(&data[at..at + len]).unwrap();
        assert_eq!(f.speakers.count_ones() as usize, channels);
        out.1 &= f.complete;
        at += len;
    }
    out
}

#[test]
fn layouts_ffmpeg_does_not_decode_are_incomplete() {
    for substream in [false, true] {
        for (name, core, masks, decoded) in layouts() {
            let data = stream(&layout(core, &masks, substream), 2, 76);
            // The channels are still the specification's: the core's and every set's.
            let want = 6 + masks.iter().map(|m| m.count_ones() as usize).sum::<usize>();
            let got = complete(&data);
            assert_eq!(
                got,
                (decoded, decoded, want),
                "{name}, substream {substream}"
            );
        }
    }
    // A downmix doesn't change it.
    let one = mixed(layout(FIVE_ONE, &[CS], false), LS | RS);
    assert_eq!(complete(&stream(&one, 2, 77)), (true, true, 7));
    let two = mixed(layout(FIVE_ONE, &[CS, CH], false), 0x1 | CS);
    assert_eq!(complete(&stream(&two, 2, 77)), (false, false, 8));
}
