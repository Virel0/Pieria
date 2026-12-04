use super::*;
use crate::testing::{atom, be, full};

fn stbl(entries: &[Vec<u8>]) -> Vec<u8> {
    let count = (entries.len() as u32).to_be_bytes();
    atom(
        b"stsd",
        &[
            full(b"stsd", 0, 0, &[])[8..].to_vec(),
            count.to_vec(),
            entries.concat(),
        ]
        .concat(),
    )
}

fn visual(format: &[u8; 4], width: u16, height: u16, name: &str, extra: &[Vec<u8>]) -> Vec<u8> {
    let mut compressor = [0u8; 32];
    compressor[0] = name.len() as u8;
    compressor[1..=name.len()].copy_from_slice(name.as_bytes());
    let body = be(&[
        &[0; 6],
        &1u16.to_be_bytes(),
        &[0; 16],
        &width.to_be_bytes(),
        &height.to_be_bytes(),
        &0x0048_0000u32.to_be_bytes(),
        &0x0048_0000u32.to_be_bytes(),
        &[0; 4],
        &1u16.to_be_bytes(),
        &compressor,
        &24u16.to_be_bytes(),
        &(-1i16).to_be_bytes(),
        &extra.concat(),
    ]);
    atom(format, &body)
}

fn sound(format: &[u8; 4], version: u16, channels: u16, rate: u32, extra: &[Vec<u8>]) -> Vec<u8> {
    let body = be(&[
        &[0; 6],
        &1u16.to_be_bytes(),
        &version.to_be_bytes(),
        &[0; 6],
        &channels.to_be_bytes(),
        &16u16.to_be_bytes(),
        &[0; 4],
        &(rate << 16).to_be_bytes(),
        &extra.concat(),
    ]);
    atom(format, &body)
}

#[test]
fn reads_a_video_entry_and_keeps_its_configuration_atoms() {
    let body = stbl(&[visual(
        b"hvc1",
        3840,
        2160,
        "x265",
        &[atom(b"hvcC", &[1, 2, 3]), atom(b"dvcC", &[1, 0, 0x10])],
    )]);
    let entries = descriptions(&body, 0, FourCc(*b"vide"), &Limits::default()).unwrap();
    let e = &entries[0];
    assert_eq!((e.format, e.data_reference_index), (FourCc(*b"hvc1"), 1));
    assert_eq!(
        e.kind,
        EntryKind::Video {
            width: 3840,
            height: 2160,
            compressor: Some("x265".to_owned()),
            depth: 24
        }
    );
    let kinds: Vec<FourCc> = e.extra.iter().map(|a| a.kind).collect();
    assert_eq!(kinds, [FourCc(*b"hvcC"), FourCc(*b"dvcC")]);
    assert_eq!(e.extra[1].data, [1, 0, 0x10]);
}

#[test]
fn reads_an_audio_entry_and_refuses_quicktimes_later_sound_versions() {
    let body = stbl(&[sound(b"ec-3", 0, 2, 48_000, &[atom(b"dec3", &[0, 1])])]);
    let e = &descriptions(&body, 0, FourCc(*b"soun"), &Limits::default()).unwrap()[0];
    assert_eq!(
        e.kind,
        EntryKind::Audio {
            channels: 2,
            sample_size: 16,
            sample_rate: 48_000
        }
    );
    assert_eq!(e.extra[0].kind, FourCc(*b"dec3"));
    let v1 = stbl(&[sound(b"lpcm", 1, 2, 48_000, &[])]);
    assert!(matches!(
        descriptions(&v1, 0, FourCc(*b"soun"), &Limits::default()),
        Err(Error::Unsupported { .. })
    ));
}

#[test]
fn keeps_other_entries_whole_and_tables_without_descriptions_empty() {
    let tx3g = atom(b"tx3g", &be(&[&[0; 6], &1u16.to_be_bytes(), &[9, 9, 9]]));
    let e = &descriptions(&stbl(&[tx3g]), 0, FourCc(*b"sbtl"), &Limits::default()).unwrap()[0];
    assert_eq!(
        e.kind,
        EntryKind::Other {
            data: vec![9, 9, 9]
        }
    );
    assert!(
        descriptions(
            &atom(b"stts", &[0; 8]),
            0,
            FourCc(*b"vide"),
            &Limits::default()
        )
        .unwrap()
        .is_empty()
    );
}

#[test]
fn a_cut_or_overlong_description_is_an_error() {
    let cut = stbl(&[atom(b"avc1", &[0; 20])]);
    assert!(matches!(
        descriptions(&cut, 0, FourCc(*b"vide"), &Limits::default()),
        Err(Error::Truncated { .. })
    ));
    let huge_count = atom(b"stsd", &be(&[&[0; 4], &u32::MAX.to_be_bytes()]));
    assert!(matches!(
        descriptions(&huge_count, 0, FourCc(*b"vide"), &Limits::default()),
        Err(Error::TooLarge { .. })
    ));
}

#[test]
fn takes_apples_four_zero_bytes_as_the_end_of_an_entrys_atoms() {
    // As Apple's muxer writes them: the configuration and colour atoms, then 00 00 00 00.
    let terminated = [atom(b"avcC", &[1, 2]), atom(b"colr", &[3]), vec![0; 4]].concat();
    let body = stbl(&[visual(b"avc1", 64, 48, "", &[terminated])]);
    let e = &descriptions(&body, 0, FourCc(*b"vide"), &Limits::default()).unwrap()[0];
    let kinds: Vec<FourCc> = e.extra.iter().map(|a| a.kind).collect();
    assert_eq!(kinds, [FourCc(*b"avcC"), FourCc(*b"colr")]);
    // Trailing bytes that aren't all zero are still an atom cut short.
    let garbage = [atom(b"avcC", &[1]), vec![0, 0, 0, 9]].concat();
    let body = stbl(&[visual(b"avc1", 64, 48, "", &[garbage])]);
    assert!(descriptions(&body, 0, FourCc(*b"vide"), &Limits::default()).is_err());
}
