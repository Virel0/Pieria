//! Describes the AAC-in-LATM test files `pieria-audio`'s `tests/files/make.sh` made with ffmpeg,
//! in transport streams (stream type 0x11) and Matroska (`A_MS/ACM`), and checks each against
//! what ffprobe reports for the same file, noted beside each check.

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::panic,
    reason = "a test stops at the first surprise"
)]

#[allow(dead_code, reason = "LATM files have no video for common::video")]
mod common;

use common::{audio, report};
use pieria_probe::{AudioProfile, Codec, Container};

#[test]
fn names_latm_and_describes_it_as_ffprobe_does() {
    use AudioProfile::{AacLc, HeAac, HeAacV2};
    use Container::{Matroska as Mkv, MpegTs as Ts};
    for (name, container, id, profile, rate, channels) in [
        // ffprobe: aac_latm, LC, 44100, 2, id 0x100
        ("aac-latm.ts", Ts, 0x100, AacLc, 44_100, 2),
        ("aac-latm.mka", Mkv, 1, AacLc, 44_100, 2),
        // ffprobe: aac_latm, LC, 44100, 2, by their frames: stream type 0x06 without
        // descriptors, and with DVB's AAC descriptor.
        ("latm-private.ts", Ts, 0x100, AacLc, 44_100, 2),
        ("latm-dvb-aac.ts", Ts, 0x100, AacLc, 44_100, 2),
        // ffprobe: aac_latm, HE-AAC, 48000, 2: SBR found in the first frame, and signalled
        // by the explicit form.
        ("latm-he-v1.ts", Ts, 0x100, HeAac, 48_000, 2),
        ("latm-he-explicit.mka", Mkv, 1, HeAac, 48_000, 2),
        // ffprobe: aac_latm, HE-AACv2, 44100, 2
        ("latm-hev2-fixed.ts", Ts, 0x100, HeAacV2, 44_100, 2),
        // ffprobe: aac_latm, LC, 8000, 1
        ("latm-lc.ts", Ts, 0x100, AacLc, 8_000, 1),
        // ffprobe: aac_latm, HE-AACv2, 44100, 2. A mono core whose first frame's SBR data
        // shows no parametric stereo is HE-AAC, as its ADTS twin is reported
        // (`docs/decisions/probe-report.md`).
        ("latm-he-mono.ts", Ts, 0x100, HeAac, 44_100, 2),
        ("latm-he-mono.mka", Mkv, 1, HeAac, 44_100, 2),
    ] {
        let r = report("pieria-audio", name);
        assert_eq!(r.container, container, "{name}");
        assert_eq!(
            (r.streams[0].id, &r.streams[0].codec),
            (id, &Codec::AacLatm),
            "{name}"
        );
        let a = audio(&r, 0);
        assert_eq!(
            (a.profile, a.sample_rate, a.channels),
            (Some(profile), Some(rate), Some(channels)),
            "{name}"
        );
    }
}

#[test]
fn a_transport_streams_latm_starts_and_ends_as_its_adts_twin() {
    // ffprobe: start_time 1.400000 for both; aac.ts carries the same frames in ADTS.
    let latm = report("pieria-audio", "aac-latm.ts");
    let adts = report("pieria-audio", "aac.ts");
    assert_eq!(latm.start_ns, Some(1_400_000_000));
    assert_eq!(
        (latm.start_ns, latm.duration_ns),
        (adts.start_ns, adts.duration_ns)
    );
}
