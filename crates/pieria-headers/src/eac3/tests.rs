use super::*;
use crate::ac3::{SYNC_WORD, channel_count};
use crate::test_bits::pack;

/// Builds an E-AC-3 frame `words` 16-bit words long: the header fields after the sync word,
/// padded with zeros to its size.
fn frame(words: u64, fields: &[(u64, u32)]) -> Vec<u8> {
    let mut f = vec![(u64::from(SYNC_WORD), 16)];
    f.extend_from_slice(fields);
    let mut bytes = pack(&f);
    bytes.resize(usize::try_from(words * 2).unwrap(), 0);
    bytes
}

/// The start of a header: stream type, substream, size, 48 kHz, six blocks, `acmod`, LFE, bsid
/// 16, dialnorm, no compression gain.
fn start(stream_type: u64, words: u64, acmod: u64, lfe: u64) -> Vec<(u64, u32)> {
    vec![
        (stream_type, 2),
        (0, 3),
        (words - 1, 11),
        (0, 2),
        (3, 2),
        (acmod, 3),
        (lfe, 1),
        (16, 5),
        (31, 5),
        (0, 1),
    ]
}

/// Additional information with the JOC extension and `objects` as its complexity index.
const JOC_16: [(u64, u32); 5] = [(1, 1), (1, 6), (0, 7), (1, 1), (16, 8)];

fn eac3(data: &[u8]) -> Eac3Frame {
    match parse_syncframe(data).unwrap() {
        SyncFrame::Eac3(f) => f,
        SyncFrame::Ac3(f) => panic!("AC-3: {f:?}"),
    }
}

#[test]
fn reads_an_independent_5_1_frame_with_joc() {
    let mut f = start(0, 768, 7, 1);
    f.extend_from_slice(&[(0, 1), (0, 1)]); // no mixing or informational metadata
    f.extend_from_slice(&JOC_16);
    let e = eac3(&frame(768, &f));
    assert_eq!((e.stream_type, e.substream_id, e.size), (0, 0, 1536));
    assert_eq!(
        (e.sample_rate, e.blocks, e.acmod, e.lfe, e.bsid),
        (48_000, 6, 7, true, 16)
    );
    assert_eq!((e.joc, e.additional_info_read), (Some(16), true));
    assert_eq!(e.bit_rate(), 384_000);
    assert_eq!(channel_count(e.locations()), 6);
}

#[test]
fn steps_over_mixing_and_informational_metadata() {
    let mut f = start(0, 768, 7, 1);
    f.extend_from_slice(&[
        (1, 1),  // mixmdate
        (0, 2),  // dmixmod
        (0, 6),  // centre mix levels
        (0, 6),  // surround mix levels
        (1, 1),  // lfemixlevcode
        (0, 5),  // lfemixlevcod
        (1, 1),  // pgmscle
        (0, 6),  // pgmscl
        (0, 1),  // extpgmscle
        (2, 2),  // mixdef: 12 bits of mixdata
        (0, 12), //
        (1, 1),  // frmmixcfginfoe: six blocks, each with a flag
        (1, 1),
        (0, 5),
        (0, 1),
        (0, 1),
        (0, 1),
        (0, 1),
        (1, 1),
        (0, 5),
        (1, 1), // infomdate
        (0, 5), // bsmod, copyrightb, origbs
        (0, 2), // dsurexmod
        (1, 1), // audprodie
        (0, 8),
        (0, 1), // sourcefscod
    ]);
    f.extend_from_slice(&JOC_16);
    let e = eac3(&frame(768, &f));
    assert_eq!(
        (e.joc, e.additional_info_read),
        (Some(16), true),
        "everything lines up"
    );
}

#[test]
fn keeps_the_service_type_from_the_informational_metadata() {
    let mut f = start(0, 768, 2, 0);
    f.extend_from_slice(&[
        (0, 1), // no mixing metadata
        (1, 1), // infomdate
        (2, 3), // bsmod: visually impaired
        (0, 2), // copyrightb, origbs
        (0, 4), // dsurmod, dheadphonmod
        (0, 1), // no audprodie
        (0, 1), // sourcefscod
    ]);
    f.extend_from_slice(&JOC_16);
    let e = eac3(&frame(768, &f));
    assert_eq!((e.bsmod, e.joc), (2, Some(16)));
    let mut without = start(0, 768, 2, 0);
    without.extend_from_slice(&[(0, 1), (0, 1)]);
    assert_eq!(eac3(&frame(768, &without)).bsmod, 0);
}

#[test]
fn stops_before_variable_length_mixing_data() {
    let mut f = start(0, 768, 2, 0);
    f.extend_from_slice(&[(1, 1), (0, 1), (0, 1), (3, 2), (5, 5)]);
    let e = eac3(&frame(768, &f));
    assert_eq!((e.joc, e.additional_info_read), (None, false));
    assert_eq!(e.acmod, 2, "what came before is still read");
}

#[test]
fn reads_frames_converted_from_ac3() {
    // Six blocks: frmsizecod always follows.
    let mut f = start(2, 768, 2, 0);
    f.extend_from_slice(&[(0, 1), (0, 1), (28, 6)]);
    f.extend_from_slice(&JOC_16);
    assert_eq!(eac3(&frame(768, &f)).joc, Some(16));
}

#[test]
fn puts_a_7_1_program_together_from_its_substreams() {
    let mut independent = start(0, 64, 7, 1);
    independent.extend_from_slice(&[(0, 1), (0, 1), (0, 1)]);
    // The dependent substream carries Ls, Rs, Lrs and Rrs (the example in E.1.3.1.8), and the
    // JOC extension, as ETSI TS 103 420 puts it in the last dependent substream.
    let mut dependent = start(1, 64, 6, 0);
    let chanmap = location::LS | location::RS | location::LRS_RRS;
    dependent.extend_from_slice(&[(1, 1), (u64::from(chanmap), 16), (0, 1), (0, 1)]);
    dependent.extend_from_slice(&JOC_16);
    let mut data = frame(64, &independent);
    data.extend(frame(64, &dependent));
    data.extend(frame(64, &independent)); // the next program's frame ends this one
    let p = program(&data).unwrap();
    assert_eq!((p.sample_rate, p.dependents), (48_000, 1));
    assert_eq!(channel_count(p.locations), 8);
    assert_eq!((p.joc, p.additional_info_read), (Some(16), true));

    assert!(
        program(&frame(64, &dependent)).is_err(),
        "no independent substream first"
    );
}

#[test]
fn refuses_reserved_values_and_short_headers() {
    let mut reserved_type = start(3, 64, 2, 0);
    reserved_type.extend_from_slice(&[(0, 4)]);
    assert!(matches!(
        parse_syncframe(&frame(64, &reserved_type)),
        Err(Error::Unsupported { .. })
    ));
    let mut reserved_rate = start(0, 64, 2, 0);
    reserved_rate[3] = (3, 2);
    assert!(matches!(
        parse_syncframe(&frame(64, &reserved_rate)),
        Err(Error::Unsupported { .. })
    ));
    let mut f = start(0, 64, 7, 1);
    f.extend_from_slice(&[(0, 1), (0, 1)]);
    f.extend_from_slice(&JOC_16);
    let whole = pack(&[&[(u64::from(SYNC_WORD), 16)][..], &f].concat());
    for n in 0..whole.len() {
        assert!(parse_syncframe(&whole[..n]).is_err(), "cut at {n}");
    }
}

#[test]
fn reads_a_dec3_box() {
    // 768 kbit/s, one substream: 48 kHz, bsid 16, main audio, 3/2 with LFE, one dependent
    // adding Lrs and Rrs; then the JOC extension with 16 objects.
    let body = pack(&[
        (768, 13),
        (0, 3),
        (0, 2),
        (16, 5),
        (0, 1),
        (0, 1),
        (0, 3),
        (7, 3),
        (1, 1),
        (0, 3),
        (1, 4),
        (0b10, 9),
        (0, 7),
        (1, 1),
        (16, 8),
    ]);
    let c = parse_dec3(&body).unwrap();
    assert_eq!((c.data_rate, c.joc), (768, Some(16)));
    let s = c.substreams[0];
    assert_eq!(
        (s.sample_rate, s.bsid, s.acmod, s.lfe, s.dependents),
        (48_000, 16, 7, true, 1)
    );
    assert_eq!(s.locations(), locations(7, true) | location::LRS_RRS);
    assert_eq!(channel_count(s.locations()), 8);

    // Without the extension, and without dependents: five bytes.
    let plain = pack(&[
        (448, 13),
        (0, 3),
        (0, 2),
        (16, 5),
        (0, 2),
        (0, 3),
        (2, 3),
        (0, 1),
        (0, 3),
        (0, 4),
        (0, 1),
    ]);
    let c = parse_dec3(&plain).unwrap();
    assert_eq!(
        (c.data_rate, c.joc, c.substreams[0].chan_loc),
        (448, None, None)
    );
    assert!(parse_dec3(&plain[..4]).is_err());
}

#[test]
fn takes_an_ac3_frame_as_the_programs_independent_substream() {
    // As a Blu-ray carries E-AC-3: an AC-3 frame (48 kHz, 64 words, bsid 6, 3/2 with LFE),
    // then a dependent E-AC-3 substream adding the rear surrounds with the JOC extension.
    let mut ac3 = pack(&[
        (u64::from(SYNC_WORD), 16),
        (0, 16),
        (0, 2),
        (0, 6),
        (6, 5),
        (0, 3),
        (7, 3),
        (0, 2),
        (0, 2),
        (1, 1),
    ]);
    ac3.resize(128, 0);
    let mut dependent = start(1, 64, 6, 0);
    let chanmap = location::LS | location::RS | location::LRS_RRS;
    dependent.extend_from_slice(&[(1, 1), (u64::from(chanmap), 16), (0, 1), (0, 1)]);
    dependent.extend_from_slice(&JOC_16);
    let data = [ac3.clone(), frame(64, &dependent), ac3].concat();
    let p = program(&data).unwrap();
    assert_eq!((p.sample_rate, p.dependents, p.joc), (48_000, 1, Some(16)));
    assert_eq!(channel_count(p.locations), 8);
}

#[test]
fn reads_a_reduced_sample_rate() {
    // fscod 3, then fscod2 where numblkscod would be: 0, 1 and 2 are 24, 22.05 and 16 kHz.
    for (fscod2, rate) in [(0, 24_000), (1, 22_050), (2, 16_000)] {
        let mut f = start(0, 384, 2, 0);
        f[3] = (3, 2);
        f[4] = (fscod2, 2);
        // No mixing metadata; informational metadata: bsmod, two flags, 2/0 modes, audprodie.
        f.extend_from_slice(&[(0, 1), (1, 1), (0, 3), (0, 2), (0, 4), (0, 1)]);
        f.extend_from_slice(&JOC_16);
        let e = eac3(&frame(384, &f));
        assert_eq!((e.sample_rate, e.blocks, e.acmod), (rate, 6, 2));
        // No sourcefscod at a reduced rate, so the additional information is where it should be.
        assert_eq!((e.joc, e.additional_info_read), (Some(16), true));
    }
    let mut f = start(0, 384, 2, 0);
    f[3] = (3, 2);
    f[4] = (3, 2);
    assert!(matches!(
        parse_syncframe(&frame(384, &f)),
        Err(Error::Unsupported { .. })
    ));
}
