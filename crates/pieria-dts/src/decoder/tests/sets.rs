//! XBR channel sets past the first, and XCH beside XXCH: crafted streams that tell how ffmpeg's
//! decoder takes a damaged set, extension sets whose `SHUFF` differs from the core's, and a core
//! frame's XCH with XXCH in the substream (`docs/observations/dts-extensions.md`).

use super::extended::{SIDES, channels, rears};
use super::rate::{small, with, xbr};
use super::stream;
use super::writer::{Spec, XxchSet};

/// The speakers of table 6-22 the probes' XXCH sets feed.
const LSR: u32 = 0x80;
const RSR: u32 = 0x100;

/// An XXCH set of `n` channels for `mask`, coded with `shuff`, no downmix.
fn set(core: &Spec, n: usize, mask: u32, shuff: &[u8]) -> XxchSet {
    let mut spec = channels(core, n);
    spec.top = 6;
    spec.shuff = shuff.to_vec();
    XxchSet {
        spec,
        mask,
        downmix: None,
    }
}

/// `core` with XBR for sets of `channels` and XXCH `sets` in the core frame.
fn over_xxch(core: &Spec, channels: &[usize], sets: Vec<XxchSet>) -> Spec {
    let mut s = with(core, xbr(channels, 32));
    s.extension.as_mut().unwrap().xxch = Some((SIDES, sets));
    s
}

/// The probes, by file name.
pub(super) fn probes() -> Vec<(String, Vec<u8>)> {
    let base = small();
    let mut out = Vec::new();
    let mut add = |name: &str, spec: Spec| {
        out.push((format!("sets-{name}.dtshd"), stream(&spec, 4, 61)));
    };
    // A damaged set of two: the core's, or the XXCH set's.
    for damaged in [None, Some(0), Some(1)] {
        let mut s = over_xxch(&base, &[5, 2], vec![rears(&base, 49)]);
        s.extension.as_mut().unwrap().xbr.as_mut().unwrap().damaged = damaged;
        let name = damaged.map_or("whole".to_string(), |d| format!("damaged{d}"));
        add(&name, s);
    }
    // Extension sets whose SHUFF isn't the core's: 6, the 7-bit table, and 5.
    let mut x = over_xxch(&base, &[5, 2], vec![set(&base, 2, LSR | RSR, &[6, 5])]);
    x.extension
        .as_mut()
        .unwrap()
        .xbr
        .as_mut()
        .unwrap()
        .transients = true;
    add("shuff", x);
    let mut x = with(&base, xbr(&[5, 1], 32));
    x.es = true;
    let mut cs = channels(&base, 1);
    cs.top = 6;
    cs.shuff = vec![6];
    x.extension.as_mut().unwrap().xch = Some(cs.clone());
    add("xch-shuff", x);
    // XCH in the core frame beside XXCH in the substream, with and without XBR.
    let mut both = with(&base, xbr(&[5], 32));
    both.es = true;
    let ext = both.extension.as_mut().unwrap();
    ext.substream = true;
    ext.xch = Some(cs);
    ext.xxch = Some((SIDES, vec![rears(&base, 49)]));
    add("xch-xxch-xbr", both.clone());
    both.extension.as_mut().unwrap().xbr = None;
    add("xch-xxch", both);
    add("xch-xxch4", beside_four(&base));
    out
}

/// XCH in the core frame, four XXCH sets of two in the substream, and XBR for the core.
fn beside_four(base: &Spec) -> Spec {
    let mut s = with(base, xbr(&[5], 32));
    s.es = true;
    let mut cs = channels(base, 1);
    cs.top = 6;
    let ext = s.extension.as_mut().unwrap();
    ext.substream = true;
    ext.xch = Some(cs);
    let sets = [0x180, 0x600, 0x1800, 0x6000].map(|m| set(base, 2, m, &[0, 1]));
    ext.xxch = Some((0x3F, sets.to_vec()));
    s
}

/// Probe streams for observing ffmpeg's decoder, written into the folder `PIERIA_WRITE_PROBES`
/// names; they aren't test files.
#[test]
#[ignore = "writes probe streams for observation"]
fn write_set_probes() {
    let Some(out) = std::env::var_os("PIERIA_WRITE_PROBES") else {
        return;
    };
    for (name, data) in probes() {
        std::fs::write(std::path::Path::new(&out).join(name), data).unwrap();
    }
}

/// Each frame's channels as `Decoder` gives them, planar, and whether each was damaged.
fn decoded(data: &[u8]) -> (Vec<Vec<f32>>, Vec<bool>, Vec<u32>) {
    let mut decoder = super::Decoder::default();
    let (mut at, mut audio, mut damaged, mut speakers) = (0, Vec::new(), Vec::new(), Vec::new());
    while at < data.len() {
        let (frame, len) = decoder.decode(&data[at..]).unwrap();
        assert!(frame.complete);
        audio.resize(usize::from(frame.audio.channels), Vec::new());
        for (c, channel) in audio.iter_mut().enumerate() {
            channel.extend_from_slice(frame.audio.channel(c).unwrap());
        }
        damaged.push(frame.damaged);
        speakers = frame.speakers.to_vec();
        at += len;
    }
    (audio, damaged, speakers)
}

#[test]
fn damage_stops_xbr_where_it_is_found() {
    let probes: std::collections::BTreeMap<String, Vec<u8>> = probes().into_iter().collect();
    let (whole, flags, speakers) = decoded(&probes["sets-whole.dtshd"]);
    assert!(flags.iter().all(|&d| !d));
    // The second set's last DSYNC word broken: everything was read before it, so everything
    // is added, as ffmpeg's decoder adds it.
    let (audio, flags, _) = decoded(&probes["sets-damaged1.dtshd"]);
    assert!(flags.iter().all(|&d| d));
    assert_eq!(audio, whole);
    // The first set's: it is added, the second set isn't. L and R take nothing from the rear
    // channels, whose downmix is undone into C and the side surrounds.
    let (audio, _, _) = decoded(&probes["sets-damaged0.dtshd"]);
    for (c, (got, want)) in audio.iter().zip(&whole).enumerate() {
        let lr = speakers[c] == 0x2 || speakers[c] == 0x4;
        assert_eq!(got == want, lr || speakers[c] == 0x20, "channel {c}");
    }
}

#[test]
fn xch_beside_substream_xxch_is_left_out() {
    let probes: std::collections::BTreeMap<String, Vec<u8>> = probes().into_iter().collect();
    for name in ["sets-xch-xxch.dtshd", "sets-xch-xxch-xbr.dtshd"] {
        let (audio, _, speakers) = decoded(&probes[name]);
        assert_eq!(audio.len(), 8, "{name}");
        assert!(!speakers.contains(&0x40), "{name}: {speakers:x?}");
    }
}

#[test]
fn fixed_point_xch_beside_four_xxch_sets_is_left_out() {
    // XCH in the core frame, four XXCH sets of two in the substream: 5 + LFE + 8 channels, not
    // 15, the bound the `dts_fixed` fuzz target holds.
    let s = beside_four(&small());
    let data = stream(&s, 2, 62);
    let mut fixed = crate::FixedDecoder::default();
    let frame = fixed.decode(&data).unwrap();
    assert_eq!(frame.speakers.count_ones(), 14);
    assert_eq!(frame.speakers & 0x40, 0);
}
