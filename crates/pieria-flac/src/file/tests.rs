use super::*;
use crate::testing::{D1, D2, D3};

/// Every block of `data`, interleaved, and what decoding said.
fn decode(data: &[u8], verify: bool) -> Result<(Vec<i32>, Decoded), Error> {
    let file = read(data, &Limits::default())?;
    let mut samples = Vec::new();
    let decoded = each_block(data, &file, &Limits::default(), verify, |block| {
        block.interleave(&mut samples);
        Ok(ControlFlow::Continue(()))
    })?;
    Ok((samples, decoded))
}

fn matched(samples: u64) -> Decoded {
    Decoded {
        samples,
        skipped: 0,
        md5: Md5Check::Matches,
    }
}

#[test]
fn rfc_9639s_first_example() {
    let file = read(&D1[..], &Limits::default()).unwrap();
    assert_eq!(file.audio_at, 42);
    assert!(file.metadata.is_empty());
    assert_eq!(file.info.total_samples, Some(1));
    // D.1.4: 25588 and 10416.
    assert_eq!(decode(&D1, true).unwrap(), (vec![25588, 10416], matched(1)));
}

#[test]
fn rfc_9639s_second_example_with_its_metadata() {
    let file = read(&D2[..], &Limits::default()).unwrap();
    let kinds: Vec<(u8, u32)> = file.metadata.iter().map(|m| (m.kind, m.len)).collect();
    // A seek table and a Vorbis comment; the padding isn't listed.
    assert_eq!(kinds, [(3, 18), (4, 58)]);
    assert_eq!(file.metadata[1].at, 0x44);
    assert_eq!(file.audio_at, 0x88);
    // D.2.9: the samples, interleaved.
    let want = [
        10372, 6070, 18041, 10545, 14942, 8743, 17876, 10449, 15627, 9143, 17899, 10463, 16242,
        9502, 18077, 10569, 16824, 9840, 18263, 10680, 17295, 10113, -14418, -8428, -15201, -8895,
        -14508, -8476, -15195, -8896, -14818, -8653, -15486, -9072, -15349, -8958, -16054, -9410,
    ];
    assert_eq!(decode(&D2, true).unwrap(), (want.to_vec(), matched(19)));
}

#[test]
fn rfc_9639s_third_example() {
    let (samples, decoded) = decode(&D3, true).unwrap();
    assert_eq!(decoded, matched(24));
    // D.3.4, table 49: the warm-up samples, then the first sample predicted.
    assert_eq!(samples[..4], [0, 79, 111, 78]);
}

/// D1 with STREAMINFO's sample count cleared, so decoding goes on to the end of the file.
fn d1_without_a_count() -> Vec<u8> {
    let mut data = D1.to_vec();
    data[0x16..0x1a].fill(0);
    data
}

#[test]
fn junk_before_between_and_after_frames_is_skipped() {
    let data = d1_without_a_count();
    let (head, frame) = data.split_at(42);
    let mut junky = head.to_vec();
    junky.extend([0x00, 0xff, 0xf8, 0x00, 0x12]);
    junky.extend(frame);
    junky.extend(b"junk");
    junky.extend(frame);
    junky.extend(b"TAG and so on");
    let (samples, decoded) = decode(&junky, false).unwrap();
    assert_eq!(samples, [25588, 10416, 25588, 10416]);
    assert_eq!(
        decoded,
        Decoded {
            samples: 2,
            skipped: 5 + 4 + 13,
            md5: Md5Check::NotChecked,
        }
    );
}

#[test]
fn a_damaged_or_cut_frame_where_one_is_due_is_an_error() {
    // A bit of the first sample flipped: the frame decodes, but its CRC, at 0x37, doesn't match.
    let mut data = D1.to_vec();
    data[0x33] ^= 0x01;
    assert!(matches!(
        decode(&data, false),
        Err(Error::Invalid { at: 0x37, .. })
    ));
    assert_eq!(decode(&D1[..56], false), Err(Error::Truncated { at: 56 }));
}

#[test]
fn a_frame_unlike_streaminfo_is_refused() {
    // STREAMINFO says mono; the frame holds two channels.
    let mut data = D1.to_vec();
    data[0x14] = 0x40;
    assert!(matches!(
        decode(&data, false),
        Err(Error::Unsupported { at: 45, .. })
    ));
}

#[test]
fn the_md5_check_matches_differs_or_is_skipped() {
    let mut data = D1.to_vec();
    data[0x1a] ^= 1;
    assert_eq!(decode(&data, true).unwrap().1.md5, Md5Check::Differs);
    data[0x1a..0x2a].fill(0);
    assert_eq!(decode(&data, true).unwrap().1.md5, Md5Check::NotStored);
    assert_eq!(decode(&D1, false).unwrap().1.md5, Md5Check::NotChecked);
    // Stopping early leaves the check undone.
    let file = read(&D2[..], &Limits::default()).unwrap();
    let decoded = each_block(&D2[..], &file, &Limits::default(), true, |_| {
        Ok(ControlFlow::Break(()))
    })
    .unwrap();
    assert_eq!((decoded.samples, decoded.md5), (16, Md5Check::NotChecked));
}

#[test]
fn files_the_specification_forbids() {
    let read = |data: &[u8]| read(data, &Limits::default());
    assert!(matches!(read(b"RIFF"), Err(Error::Invalid { at: 0, .. })));
    assert_eq!(read(b"fLa"), Err(Error::Truncated { at: 3 }));
    // Padding first, then a second STREAMINFO, then type 127.
    let mut data = b"fLaC\x01\x00\x00\x00".to_vec();
    data.extend(&D1[4..]);
    assert!(matches!(read(&data), Err(Error::Invalid { at: 4, .. })));
    let mut data = D1.to_vec();
    data[4] = 0x00;
    data.splice(42..42, D1[4..42].iter().copied());
    assert!(matches!(read(&data), Err(Error::Invalid { at: 42, .. })));
    let mut data = D1.to_vec();
    data[4] = 0x00;
    data.splice(42..42, [0xFF, 0, 0, 0]);
    assert!(matches!(read(&data), Err(Error::Invalid { at: 42, .. })));
    // STREAMINFO too short, and the metadata cut off.
    let mut data = D1.to_vec();
    data[7] = 33;
    assert!(matches!(read(&data), Err(Error::Invalid { at: 8, .. })));
    assert_eq!(read(&D2[..60]), Err(Error::Truncated { at: 64 }));
}

#[test]
fn too_many_metadata_blocks_go_past_the_element_limit() {
    let mut data = D1[..42].to_vec();
    data[4] = 0x00;
    for _ in 0..10 {
        data.extend([0x04, 0, 0, 0]);
    }
    data.extend([0x84, 0, 0, 0]);
    let limits = Limits {
        max_elements: 10,
        ..Limits::default()
    };
    assert!(matches!(
        read(&data[..], &limits),
        Err(Error::TooLarge { .. })
    ));
    assert_eq!(
        read(&data[..], &Limits::default()).unwrap().metadata.len(),
        11
    );
}
