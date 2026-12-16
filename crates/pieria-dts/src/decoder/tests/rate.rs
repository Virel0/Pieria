//! Crafted streams with XBR residuals in a DTS-HD substream, the probes they were observed with
//! in ffmpeg's decoder (`docs/observations/dts-extensions.md`), and what the decoder makes of
//! them.

use super::extended::{SIDES, channels, rears};
use super::writer::{Extension, Spec, Xbr, zero};
use super::{Decoder, five_one, stream};

/// XBR for sets of `channels`, every subband to `bands`.
pub(super) fn xbr(channels: &[usize], bands: usize) -> Xbr {
    Xbr {
        bands: channels.iter().map(|&c| vec![bands; c]).collect(),
        transients: false,
        abits: (0, 12),
        damaged: None,
    }
}

/// `core` with XBR `x` in a substream after it.
pub(super) fn with(core: &Spec, x: Xbr) -> Spec {
    let mut s = core.clone();
    s.extension = Some(Box::new(Extension {
        substream: false,
        xch: None,
        xxch: None,
        x96: None,
        xbr: Some(x),
        xll: None,
    }));
    s
}

/// A smaller core than `five_one`'s, as `extended`'s: two subframes of two subsubframes, no
/// scale factor adjustments.
pub(super) fn small() -> Spec {
    let mut s = five_one();
    s.subframes = vec![2, 2];
    s.top = 8;
    s.adj = vec![[0; 10]; 5];
    s
}

/// Probe streams for observing ffmpeg's decoder, written into the folder `PIERIA_WRITE_PROBES`
/// names; they aren't test files.
#[test]
#[ignore = "writes probe streams for observation"]
fn write_xbr_probes() {
    let Some(out) = std::env::var_os("PIERIA_WRITE_PROBES") else {
        return;
    };
    for (name, data) in probes() {
        std::fs::write(std::path::Path::new(&out).join(name), data).unwrap();
    }
}

/// The XBR probes, by file name.
fn probes() -> Vec<(String, Vec<u8>)> {
    let base = small();
    let mut out = Vec::new();
    let mut add =
        |name: &str, spec: Spec| out.push((format!("xbr-{name}.dtshd"), stream(&spec, 4, 31)));
    add("plain", with(&base, xbr(&[5], 32)));
    let mut x = xbr(&[5], 32);
    x.transients = true;
    add("transients", with(&base, x));
    let mut x = xbr(&[5], 32);
    x.abits = (8, 26);
    add("words", with(&base, x));
    add("three", with(&base, xbr(&[3], 20)));
    let mut past = base.clone();
    past.subbands = vec![20, 24, 32, 16, 30];
    add("past", with(&past, xbr(&[5], 32)));
    let mut joint = base.clone();
    joint.subbands = vec![32, 32, 20, 32, 20];
    joint.joinx = vec![0, 0, 2, 0, 4];
    add("joint", with(&joint, xbr(&[5], 32)));
    let mut sum = base.clone();
    sum.sum_front = true;
    sum.sum_surround = true;
    add("sum", with(&sum, xbr(&[5], 32)));
    let mut adpcm = base.clone();
    adpcm.predict = true;
    add("adpcm", with(&adpcm, xbr(&[5], 32)));
    let mut each = base.clone();
    each.sync_each = true;
    add("aspf", with(&each, xbr(&[5], 32)));
    let mut seven = base.clone();
    seven.shuff = vec![6, 5, 6, 0, 6];
    let mut x = xbr(&[5], 32);
    x.transients = true;
    add("shuff6", with(&seven, x));
    let mut vq = base.clone();
    vq.vq_start = vec![24, 20, 32, 28, 26];
    add("vq", with(&vq, xbr(&[5], 32)));
    // A second set, for the channels XCH or XXCH add in the core frame.
    let mut xch = with(&base, xbr(&[5, 1], 32));
    let mut cs = channels(&base, 1);
    cs.top = 6;
    xch.es = true;
    xch.extension.as_mut().unwrap().xch = Some(cs);
    add("xch", xch.clone());
    xch.extension
        .as_mut()
        .unwrap()
        .xbr
        .as_mut()
        .unwrap()
        .transients = true;
    add("xch-transients", xch);
    let mut xxch = with(&base, xbr(&[5, 2], 32));
    xxch.extension.as_mut().unwrap().xxch = Some((SIDES, vec![rears(&base, 49)]));
    add("xxch", xxch);
    let mut xxch = with(&base, xbr(&[5], 32));
    xxch.extension.as_mut().unwrap().xxch = Some((SIDES, vec![rears(&base, 49)]));
    add("xxch-core", xxch.clone());
    xxch.extension.as_mut().unwrap().substream = true;
    add("xxch-substream", xxch);
    let mut xxch = with(&base, xbr(&[5, 2], 32));
    xxch.extension.as_mut().unwrap().xxch = Some((SIDES, vec![rears(&base, 49)]));
    xxch.extension.as_mut().unwrap().substream = true;
    xxch.extension
        .as_mut()
        .unwrap()
        .xbr
        .as_mut()
        .unwrap()
        .transients = true;
    add("xxch-transients", xxch);
    out
}

/// Decodes every frame of `data`; gives whether each was complete and not damaged.
pub(super) fn decode(data: &[u8]) -> Vec<(bool, bool)> {
    let mut decoder = Decoder::default();
    let (mut at, mut out) = (0, Vec::new());
    while at < data.len() {
        let (frame, len) = decoder.decode(&data[at..]).unwrap();
        out.push((frame.complete, frame.damaged));
        at += len;
    }
    out
}

#[test]
fn xbr_decodes_whole() {
    for (name, data) in probes() {
        assert!(decode(&data).iter().all(|&f| f == (true, false)), "{name}");
    }
}

/// A lossless frame of zero residual for every frame of `small`'s, coding the speakers of `mask`.
fn lossless(mask: u32) -> Option<(Vec<u8>, usize)> {
    Some((zero(mask, 1024), mask.count_ones() as usize))
}

/// The streams with XBR, and with lossless audio over extended cores, that the tests and
/// `tests/files/make.sh` take, with their specs: XBR with transients over a 5.1 core; XBR over
/// a 7.1 stream's core and its XXCH channels; and, with a lossless frame of zero residual after
/// each core frame, whose decode is the core's in fixed point, XBR over a 5.1 core, XCH, and
/// XXCH with XBR for its channels.
pub(super) fn crafted() -> Vec<(&'static str, Vec<u8>)> {
    let mut base = small();
    // The 7-bit scale factor table for two of the core's channels.
    base.shuff = vec![6, 5, 6, 0, 1];
    let mut x = xbr(&[5], 16);
    x.transients = true;
    x.abits = (0, 16);
    let plain = with(&base, x);
    // An XXCH set whose SHUFF and transient modes aren't the core's.
    let mut sets = with(&base, xbr(&[5, 2], 12));
    let ext = sets.extension.as_mut().unwrap();
    ext.substream = true;
    let mut rear = rears(&base, 55);
    rear.spec.shuff = vec![5, 6];
    ext.xxch = Some((SIDES, vec![rear]));
    ext.xbr.as_mut().unwrap().transients = true;
    let mut damaged = sets.clone();
    damaged
        .extension
        .as_mut()
        .unwrap()
        .xbr
        .as_mut()
        .unwrap()
        .damaged = Some(0);
    let mut cs = channels(&base, 1);
    cs.top = 6;
    // XCH in the core frame beside XXCH in the substream: XCH is left out.
    let mut beside = sets.clone();
    beside.es = true;
    beside.extension.as_mut().unwrap().xch = Some(cs.clone());
    let mut over_xbr = plain.clone();
    over_xbr.extension.as_mut().unwrap().xll = lossless(0x3F);
    let mut over_xch = with(&base, xbr(&[5], 32));
    over_xch.es = true;
    let ext = over_xch.extension.as_mut().unwrap();
    ext.xbr = None;
    ext.xch = Some(cs);
    ext.xll = lossless(0x7F);
    let mut over_xxch = sets.clone();
    over_xxch.extension.as_mut().unwrap().xll = lossless(0x7A7);
    vec![
        ("ext-xbr.dtshd", stream(&plain, 2, 51)),
        ("ext-xbr-sets.dtshd", stream(&sets, 2, 52)),
        ("ext-xbr-damaged.dtshd", stream(&damaged, 2, 56)),
        ("ext-xch-xxch-xbr.dtshd", stream(&beside, 2, 57)),
        ("xll-ext-xbr.dtshd", stream(&over_xbr, 2, 53)),
        ("xll-ext-xch.dtshd", stream(&over_xch, 2, 54)),
        ("xll-ext-xxch.dtshd", stream(&over_xxch, 2, 55)),
    ]
}

#[test]
fn xbr_crafted_files_are_current() {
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
fn xbr_for_channels_a_frame_lacks_is_stepped_over() {
    // A second set, for XXCH channels the frame doesn't have.
    let spec = with(&small(), xbr(&[5, 2], 32));
    let frames = decode(&stream(&spec, 2, 32));
    assert!(frames.iter().all(|&f| f == (false, false)), "{frames:?}");
}

#[test]
fn damaged_xbr_leaves_the_core_as_coded() {
    let data = stream(&with(&small(), xbr(&[5], 32)), 1, 33);
    let core = pieria_headers::dts::parse_core(&data).unwrap().size;
    let whole = pieria_headers::dts::describe(&data).unwrap();
    let substream = whole.substream.as_ref().unwrap();
    // The last byte of the XBR header's CRC, the asset's first data: 13 bytes of header.
    let mut damaged = data.clone();
    damaged[core + substream.header_size + 12] ^= 1;
    let mut a = Decoder::default();
    let (frame, _) = a.decode(&damaged).unwrap();
    assert!(frame.complete && frame.damaged);
    let got = frame.audio.samples.to_vec();
    let mut b = Decoder::default();
    let (alone, _) = b.decode(&data[..core]).unwrap();
    assert_eq!(got, alone.audio.samples);
    // Undamaged, XBR changes the audio.
    let mut c = Decoder::default();
    let (whole, _) = c.decode(&data).unwrap();
    assert_ne!(whole.audio.samples, alone.audio.samples);
}
