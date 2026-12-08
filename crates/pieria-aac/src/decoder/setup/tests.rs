use pieria_headers::aac::parse_audio_specific_config;

use super::*;
use crate::program::Element;
use crate::testing::Writer;

/// A frame of silent single channels and pairs, as configuration `configuration` lays them
/// out, then a fill element whose SBR data has no header, if `sbr`, then the end element.
fn frame(configuration: u8, sbr: bool) -> Vec<u8> {
    let mut w = Writer::default();
    let layout = layout_of(configuration).unwrap();
    for element in layout {
        match element {
            Element::Single => {
                w.put(0, 3).put(0, 4).long(100, 0, 0, 0).put(0, 3);
            }
            Element::Low => {
                w.put(3, 3).put(0, 4).long(100, 0, 0, 0).put(0, 3);
            }
            Element::Pair => {
                w.put(1, 3).put(0, 4).put(0, 1);
                w.long(100, 0, 0, 0).put(0, 3).long(100, 0, 0, 0).put(0, 3);
            }
        }
    }
    if sbr {
        // Extension type 13, no header, then padding.
        w.put(6, 3).put(1, 4).put(0xD0, 8);
    }
    w.put(7, 3);
    w.bytes()
}

fn shape(d: &mut Decoder, data: &[u8]) -> Result<(u32, u8, usize), Error> {
    d.decode(data).map(|b| (b.sample_rate, b.channels, b.len))
}

fn config(bytes: &[u8]) -> AacConfig {
    parse_audio_specific_config(bytes).unwrap()
}

#[test]
fn the_first_frame_decides_when_nothing_signals() {
    // 24000 mono, SBR said nothing about.
    let implicit = config(&[0x13, 0x08]);
    let mut d = Decoder::from_config(&implicit).unwrap();
    assert_eq!(d.output_rate(), None);
    // A frame that doesn't read decides nothing.
    assert!(d.decode(&[0x00]).is_err());
    assert_eq!(d.output_rate(), None);
    // SBR data without a header: SBR on, the core alone at twice its rate, in two channels.
    assert_eq!(shape(&mut d, &frame(1, true)), Ok((48_000, 2, 2048)));
    assert_eq!(shape(&mut d, &frame(1, false)), Ok((48_000, 2, 2048)));
    assert_eq!(d.output_rate(), Some(48_000));
    // Without SBR data first, it stays off, and later SBR data is stepped over.
    let mut d = Decoder::from_config(&implicit).unwrap();
    assert_eq!(shape(&mut d, &frame(1, false)), Ok((24_000, 1, 1024)));
    assert_eq!(shape(&mut d, &frame(1, true)), Ok((24_000, 1, 1024)));
    assert_eq!(d.output_rate(), Some(24_000));
}

#[test]
fn sbr_with_more_than_two_channels_is_refused_for_good() {
    // 5.1 at 24000, as ADTS would describe it: SBR in the first frame.
    let mut d = Decoder::from_config(&config(&[0x13, 0x30])).unwrap();
    assert!(matches!(
        d.decode(&frame(6, true)),
        Err(Error::Unsupported { .. })
    ));
    assert!(matches!(
        d.decode(&frame(6, false)),
        Err(Error::Unsupported { .. })
    ));
    assert_eq!(d.output_rate(), None);
    // Without SBR first, the same stream decodes as plain AAC LC.
    let mut d = Decoder::from_config(&config(&[0x13, 0x30])).unwrap();
    assert_eq!(shape(&mut d, &frame(6, false)), Ok((24_000, 6, 1024)));
    assert_eq!(shape(&mut d, &frame(6, true)), Ok((24_000, 6, 1024)));
    // Signalled, it's refused at once.
    let signalled = config(&[0x13, 0x30, 0x56, 0xE5, 0x98]);
    assert!(matches!(
        Decoder::from_config(&signalled),
        Err(Error::Unsupported { .. })
    ));
}

#[test]
fn what_the_config_signals() {
    // Apple's HE-AAC: a 24000 stereo core, SBR to 48000.
    let mut d = Decoder::from_config(&config(&[0x13, 0x10, 0x56, 0xE5, 0x98])).unwrap();
    assert_eq!(d.output_rate(), Some(48_000));
    assert_eq!(shape(&mut d, &frame(2, false)), Ok((48_000, 2, 2048)));
    // ffmpeg's LC: SBR said to be absent, so SBR data is stepped over.
    let mut d = Decoder::from_config(&config(&[0x11, 0x88, 0x56, 0xE5, 0x00])).unwrap();
    assert_eq!(shape(&mut d, &frame(1, true)), Ok((48_000, 1, 1024)));
    // SBR to the core's own rate, which wasn't measured: refused.
    assert!(matches!(
        Decoder::from_config(&config(&[0x13, 0x10, 0x56, 0xE5, 0xB0])),
        Err(Error::Unsupported { .. })
    ));
    // Parametric stereo signalled: a mono core at 24000, two channels at 48000.
    let mut d = Decoder::from_config(&config(&[0x13, 0x08, 0x56, 0xE5, 0x9D, 0x48, 0x80])).unwrap();
    assert_eq!(d.output_rate(), Some(48_000));
    assert_eq!(shape(&mut d, &frame(1, true)), Ok((48_000, 2, 2048)));
}

#[test]
fn plain_lc_still_refuses_sbr() {
    let mut d = Decoder::new(24_000, 1).unwrap();
    assert_eq!(d.output_rate(), Some(24_000));
    assert!(matches!(
        d.decode(&frame(1, true)),
        Err(Error::Unsupported { .. })
    ));
    assert_eq!(shape(&mut d, &frame(1, false)), Ok((24_000, 1, 1024)));
}

#[test]
fn extensions_of_a_frame() {
    let found = extensions(24_000, 1, &frame(1, true)).unwrap();
    // SBR data without its header can't say whether it carries parametric stereo.
    assert_eq!((found.sbr, found.parametric_stereo), (true, None));
    let found = extensions(24_000, 2, &frame(2, false)).unwrap();
    assert_eq!((found.sbr, found.parametric_stereo), (false, Some(false)));
    assert_eq!(extensions(24_000, 1, &[0x00]), None);
    // At 7350 Hz the frame reads, but SBR's bands weren't measured there, so its data can't.
    let found = extensions(7_350, 1, &frame(1, true)).unwrap();
    assert_eq!((found.sbr, found.parametric_stereo), (true, None));
}

#[test]
fn configurations_11_and_12_decode_and_8_to_10_and_13_dont() {
    // 11: a single, two pairs, a single and an LFE (6.1); 12: 7's elements (7.1). Each takes its
    // own elements and not the other's.
    for (configuration, channels, other) in [(11, 7, 12), (12, 8, 11)] {
        let mut d = Decoder::new(48000, configuration).unwrap();
        assert_eq!(
            shape(&mut d, &frame(configuration, false)),
            Ok((48_000, channels, 1024))
        );
        assert!(matches!(
            d.decode(&frame(other, false)),
            Err(Error::Invalid { .. })
        ));
        // An AudioSpecificConfig of AAC LC at 48000 Hz carries them.
        let asc = [0x11, 0x80 | (configuration << 3)];
        assert_eq!(config(&asc).channel_configuration, configuration);
        assert!(Decoder::from_config(&config(&asc)).is_ok());
    }
    for configuration in [8, 9, 10, 13, 15] {
        assert!(
            matches!(
                Decoder::new(48000, configuration),
                Err(Error::Unsupported { .. })
            ),
            "{configuration}"
        );
    }
}
