use super::*;

/// The ADTS frames of one of `pieria-aac`'s test files.
fn frames(name: &str) -> Vec<Vec<u8>> {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../pieria-aac/tests/files")
        .join(name);
    let data = std::fs::read(path).unwrap();
    let mut out = Vec::new();
    let mut at = 0;
    while at < data.len() {
        let n = aac::parse_adts(&data[at..]).unwrap().frame_length;
        out.push(data[at..at + n].to_vec());
        at += n;
    }
    out
}

fn details(frames: &[Vec<u8>]) -> (Option<AudioProfile>, Option<u32>, Option<u32>) {
    let refs: Vec<&[u8]> = frames.iter().map(Vec::as_slice).collect();
    let a = adts_details(&refs).unwrap();
    (a.profile, a.sample_rate, a.channels)
}

#[test]
fn only_frames_like_the_first_decide() {
    // An unreadable frame at 24000 Hz in stereo, then an HE-AAC frame whose header says 48000
    // Hz, which the decoder refuses as unlike the first, then plain AAC LC at 24000 Hz: the
    // decoder decides LC, and so does the probe.
    let lc = frames("at-stereo-24k-sine.aac");
    let he = frames("at-he-stereo-48k-clicks.aac");
    let mut broken = lc[0][..7].to_vec();
    broken.push(0xE0);
    // Its length, 8 bytes, in the header's 13 bits.
    broken[3] &= 0xFC;
    broken[4] = 1;
    broken[5] &= 0x1F;
    let mut moved = he[0].clone();
    moved[2] = (moved[2] & 0xC3) | (3 << 2);
    let mut stream = vec![broken, moved];
    stream.extend(lc[1..].iter().cloned());
    assert_eq!(
        details(&stream),
        (Some(AudioProfile::AacLc), Some(24_000), Some(2))
    );
    // The HE-AAC frame first decides HE-AAC.
    assert_eq!(
        details(&he),
        (Some(AudioProfile::HeAac), Some(48_000), Some(2))
    );
}

#[test]
fn sbr_data_without_its_header_takes_ffprobes_profile() {
    // AudioToolbox's mono HE-AAC from its second frame, whose SBR data has no header to read
    // it by: ffprobe calls it HE-AACv2, 44100 Hz, stereo.
    let mono = frames("at-he-mono-44k-chirp.aac");
    assert_eq!(
        details(&mono[1..]),
        (Some(AudioProfile::HeAacV2), Some(44_100), Some(2))
    );
    // From its first, whose SBR data shows no parametric stereo: HE-AAC.
    assert_eq!(
        details(&mono),
        (Some(AudioProfile::HeAac), Some(44_100), Some(2))
    );
    // Behind a config signalling SBR, as ffprobe names it then: HE-AAC.
    let raw: Vec<&[u8]> = mono[1..].iter().map(|f| &f[7..]).collect();
    let a = aac_details(&[0x13, 0x88, 0x56, 0xE5, 0xA0], &raw).unwrap();
    assert_eq!(
        (a.profile, a.sample_rate, a.channels),
        (Some(AudioProfile::HeAac), Some(44_100), Some(2))
    );
}

#[test]
fn a_program_in_the_first_frame_gives_the_channels() {
    // ffmpeg's encoder's hexagonal and 7.1 (wide), whose ADTS headers say configuration 0 and
    // whose first frames start with a program configuration, as ffprobe reads them.
    assert_eq!(
        details(&frames("ff-hexagonal-32k-chirp.aac")),
        (Some(AudioProfile::AacLc), Some(32000), Some(6))
    );
    assert_eq!(
        details(&frames("ff-7.1wide-16k-sine.aac")),
        (Some(AudioProfile::AacLc), Some(16000), Some(8))
    );
}

#[test]
fn sbr_with_a_program_reads_as_ffprobe_reads_it() {
    // AudioToolbox's stereo HE-AAC frames behind configs of configuration 0 with a stereo
    // program: HE-AAC's explicit form (object type 5, 24000 Hz to 48000 Hz) and AAC LC's,
    // which the frames' SBR data decides. ffprobe gives both HE-AAC, 48000 Hz, stereo, as it
    // does for the same frames under configuration 2, and the decoder decodes them so.
    let he = frames("at-he-stereo-48k-clicks.aac");
    let raw: Vec<&[u8]> = he.iter().map(|f| &f[7..]).collect();
    for config in [
        [0x2B, 0x01, 0x88, 0x02, 0xC2, 0x00, 0x00, 0x10, 0x00].as_slice(),
        &[0x13, 0x00, 0x05, 0x84, 0x00, 0x00, 0x20, 0x00],
    ] {
        let a = aac_details(config, &raw).unwrap();
        assert_eq!(
            (a.profile, a.sample_rate, a.channels),
            (Some(AudioProfile::HeAac), Some(48_000), Some(2)),
            "{config:02X?}"
        );
        // The decoder decodes the frames as ffmpeg does: 48000 Hz stereo.
        let mut d = pieria_aac::Decoder::from_audio_specific_config(config).unwrap();
        for frame in &raw {
            let b = d.decode(frame).unwrap();
            assert_eq!((b.sample_rate, b.channels), (48_000, 2), "{config:02X?}");
        }
    }
}

#[test]
fn a_program_without_channels_leaves_them_to_the_container() {
    // AAC LC at 48000 Hz, configuration 0, a program listing nothing: ffmpeg decodes nothing,
    // and ffprobe gives the container's channel count.
    let a = aac_details(&[0x11, 0x80, 0x04, 0xC0, 0x00, 0x00, 0x00, 0x00], &[]).unwrap();
    assert_eq!(a.channels, None);
}

#[test]
fn a_configs_program_lays_out_the_first_frame_it_reads() {
    // AudioToolbox's mono HE-AAC frames behind AAC LC's config at 22050 Hz, configuration 0,
    // with a program of one single: the first frame, read by that program, shows SBR without
    // parametric stereo, so HE-AAC, as in ADTS and behind object type 5.
    let mono = frames("at-he-mono-44k-chirp.aac");
    let raw: Vec<&[u8]> = mono.iter().map(|f| &f[7..]).collect();
    let config = [0x13, 0x80, 0x05, 0xC4, 0x00, 0x00, 0x00, 0x00];
    let a = aac_details(&config, &raw).unwrap();
    assert_eq!(
        (a.profile, a.sample_rate, a.channels),
        (Some(AudioProfile::HeAac), Some(44_100), Some(2))
    );
}

#[test]
fn a_programs_speakers_are_those_its_decoded_channels_feed() {
    // A mono core with SBR decodes to two channels, the front pair, under a program of one
    // single too; a program is no layout for channels it doesn't count.
    let mono = frames("at-he-mono-44k-chirp.aac");
    let raw: Vec<&[u8]> = mono.iter().map(|f| &f[7..]).collect();
    let config = [0x13, 0x80, 0x05, 0xC4, 0x00, 0x00, 0x00, 0x00];
    let a = aac_details(&config, &raw).unwrap();
    assert_eq!(a.speakers, Some(speakers::L | speakers::R));
    // Without a frame to tell, one channel or two aren't told apart, nor where they play.
    let a = aac_details(&config, &[]).unwrap();
    assert_eq!((a.channels, a.speakers), (None, None));
}

#[test]
fn truehd_bed_starts_at_the_major_sync_even_after_dependent_units() {
    let data = include_bytes!("../../../pieria-truehd/tests/files/surround24.thd");
    let first = truehd::access_units(data).next().unwrap().unwrap();
    let mut packet = vec![0, 2, 0, 0];
    packet.extend(first);
    let a = audio(
        &Codec::TrueHd,
        Setup::None,
        &[&packet],
        Container::default(),
    );
    use speakers::{C, L, LFE1, LS, R, RS};
    assert_eq!(
        (a.sample_rate, a.channels, a.bit_depth),
        (Some(96_000), Some(6), Some(24))
    );
    assert_eq!(a.speakers, Some(L | R | C | LFE1 | LS | RS));

    // A major sync with a damaged check nibble still identifies the stream.
    packet[4] ^= 0x10;
    let fallback = Container {
        sample_rate: Some(96_000),
        channels: Some(6),
        bit_depth: None,
    };
    let b = audio(&Codec::TrueHd, Setup::None, &[&packet], fallback);
    assert_eq!((b.channels, b.speakers, b.atmos), (Some(6), None, a.atmos));
}

#[test]
fn channels_an_xxch_extension_adds_arent_left_out_of_the_count() {
    // A 5.1 core with two more channels in XXCH, which ffprobe gives as eight: the core's own
    // six are no count of the stream's, and a container's is taken instead.
    let frame = include_bytes!("../../../pieria-dts/tests/files/ext-xxch.dts");
    let a = dts_details(frame).unwrap();
    assert_eq!((a.channels, a.speakers), (None, None));
    let container = Container {
        channels: Some(8),
        ..Container::default()
    };
    let a = audio(&Codec::Dts, Setup::None, &[frame], container);
    assert_eq!(a.channels, Some(8));
}

#[test]
fn a_different_alac_layout_does_not_inherit_default_speakers() {
    let mut config = pieria_alac::Config::parse(&[
        0, 0, 16, 0, 0, 16, 40, 10, 14, 2, 0, 255, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 172, 68,
    ])
    .unwrap();
    config.layout = Some((100 << 16) | 1);
    let details = audio(&Codec::Alac, Setup::Alac(config), &[], Container::default());
    assert_eq!(details.speakers, None);
    assert_eq!(details.channels, Some(2));
    assert_eq!(details.sample_rate, Some(44_100));
    let fallback = audio(
        &Codec::Alac,
        Setup::None,
        &[],
        Container {
            sample_rate: Some(48_000),
            ..Container::default()
        },
    );
    assert_eq!(fallback.sample_rate, Some(48_000));
    assert_eq!(fallback.speakers, None);
}
