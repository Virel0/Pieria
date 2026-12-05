use super::*;
use crate::bits::PADDING;
use pieria_headers::ac3::{SyncFrame, parse_syncframe};

/// Packs `(value, bits)` fields most significant bit first into `words` 16-bit words, then the
/// reader's padding.
fn pack(fields: &[(u32, u32)], words: usize) -> Vec<u8> {
    let mut bits = Vec::new();
    for &(value, n) in fields {
        bits.extend((0..n).rev().map(|i| value >> i & 1 == 1));
    }
    bits.resize(words * 16, false);
    let mut bytes: Vec<u8> = bits
        .chunks(8)
        .map(|c| c.iter().fold(0, |b, &v| b << 1 | u8::from(v)))
        .collect();
    bytes.extend_from_slice(&[0; PADDING]);
    bytes
}

fn parse_fields(fields: &[(u32, u32)], words: usize) -> (Header, Audfrm, usize) {
    let data = pack(fields, words);
    let SyncFrame::Eac3(frame) = parse_syncframe(&data).unwrap() else {
        panic!("not E-AC-3");
    };
    let mut r = Bits::new(&data, words * 2);
    let (header, audfrm) = parse(&frame, &mut r).unwrap();
    (header, audfrm, r.position())
}

#[test]
fn frame_exponent_strategies_follow_table_e_1_9() {
    // Every code starts with new exponents, and 31 has new ones in every block.
    assert!(FRAME_STRATEGIES.iter().all(|row| row[0] != 0));
    assert_eq!(FRAME_STRATEGIES[31], [3; 6]);
    assert_eq!(FRAME_STRATEGIES[0], [1, 0, 0, 0, 0, 0]);
    assert_eq!(FRAME_STRATEGIES[13], [2, 0, 3, 2, 0, 3]);
    assert_eq!(FRAME_STRATEGIES[24], [3, 3, 1, 0, 0, 0]);
    // Rows 16 to 31 start with D45; 4 to 15 with D25.
    assert!(FRAME_STRATEGIES[16..].iter().all(|row| row[0] == 3));
    assert!(FRAME_STRATEGIES[4..16].iter().all(|row| row[0] == 2));
}

#[test]
fn reads_a_stereo_frame_with_frame_strategies() {
    let fields = [
        (0x0b77, 16),
        (0, 2), // strmtyp
        (0, 3), // substreamid
        (199, 11),
        (0, 2),    // 48 kHz
        (3, 2),    // six blocks
        (2, 3),    // 2/0
        (0, 1),    // lfeon
        (16, 5),   // bsid
        (24, 5),   // dialnorm
        (1, 1),    // compre
        (0x9f, 8), // compr
        (0, 1),    // mixmdate
        (0, 1),    // infomdate
        (0, 1),    // addbsie
        (0, 1),    // expstre: one strategy for the frame
        (0, 1),    // ahte
        (0, 2),    // snroffststr
        (0, 6),    // transproce, blkswe, dithflage, bamode, frmfgaincode, dbaflde
        (0, 2),    // skipflde, spxattene
        (1, 1),    // cplinu[0]
        (0, 1),    // cplstre[1]
        (1, 1),    // cplstre[2]
        (0, 1),    // cplinu[2]
        (0, 3),    // cplstre[3..6]
        (8, 5),    // frmcplexpstr
        (16, 5),   // frmchexpstr[0]
        (31, 5),   // frmchexpstr[1]
        (0, 10),   // convexpstr
        (40, 6),   // frmcsnroffst
        (3, 4),    // frmfsnroffst
        (0, 1),    // blkstrtinfoe
    ];
    let (h, f, at) = parse_fields(&fields, 200);
    assert_eq!((h.size, h.sample_rate, h.fscod), (400, 48_000, 0));
    assert_eq!(
        (h.layout, h.dialnorm, h.compr),
        (
            Layout {
                acmod: 2,
                lfe: false
            },
            [24, 0],
            [Some(0x9f), None]
        )
    );
    assert_eq!(f.blocks, 6);
    assert_eq!(f.cpl_strategy, [true, false, true, false, false, false]);
    assert_eq!(f.cpl_in_use, [true, true, false, false, false, false]);
    assert_eq!(f.cpl_exponents, [2, 0, 1, 0, 0, 0]);
    assert_eq!(
        f.exponents.map(|r| [r[0], r[1]]),
        [[3, 3], [1, 3], [0, 3], [0, 3], [0, 3], [0, 3]]
    );
    assert_eq!(f.frame_snr, (40, 3));
    assert_eq!(at, fields.iter().map(|f| f.1 as usize).sum::<usize>());
}

#[test]
fn reads_a_one_block_dependent_frame_at_a_reduced_rate() {
    let fields = [
        (0x0b77, 16),
        (1, 2), // dependent
        (0, 3),
        (99, 11),
        (3, 2), // fscod2 follows
        (1, 2), // 22.05 kHz, six blocks
        (6, 3), // 2/2
        (0, 1),
        (16, 5),
        (31, 5),
        (0, 1),
        (1, 1),       // chanmape
        (0x1a00, 16), // Ls, Rs, Lrs/Rrs
        (1, 1),       // mixmdate
        (0, 2),       // dmixmod
        (0, 6),       // surround mix levels; a dependent substream has no more
        (1, 1),       // infomdate
        (0, 5),       // bsmod, copyrightb, origbs
        (0, 2),       // dsurexmod
        (1, 1),       // audprodie
        (0, 8),
        (1, 1), // addbsie
        (1, 6), // two bytes
        (0, 16),
        (1, 1), // expstre
        (0, 1), // ahte
        (1, 2), // snroffststr 1
        (1, 1), // transproce
        (0, 7), // blkswe to spxattene
        (0, 1), // cplinu[0]
        (0, 5), // cplstre[1..6]
        (1, 8), // chexpstr for the blocks, four channels
        (0, 8),
        (0, 8),
        (0, 8),
        (0, 8),
        (0, 8),
        (1, 1),
        (5, 10),
        (7, 8), // chintransproc[0]
        (0, 3),
        (0, 1), // blkstrtinfoe
    ];
    let (h, f, at) = parse_fields(&fields, 100);
    assert_eq!((h.sample_rate, h.fscod, h.layout.acmod), (22_050, 1, 6));
    assert_eq!((f.stream_type, f.blocks, f.snr_strategy), (1, 6, 1));
    assert_eq!(f.exponents[0], [0, 0, 0, 1, 0]);
    assert_eq!(f.cpl_in_use, [false; 6]);
    assert_eq!(at, fields.iter().map(|f| f.1 as usize).sum::<usize>());
}

#[test]
fn steps_over_block_start_information() {
    // Three blocks in 200 words: two times 4 + 8 bits.
    let fields = [
        (0x0b77, 16),
        (0, 2),
        (0, 3),
        (199, 11),
        (0, 2),
        (2, 2), // three blocks
        (1, 3), // 1/0
        (0, 1),
        (16, 5),
        (31, 5),
        (0, 1),
        (0, 1),
        (0, 1),
        (0, 1), // convsync
        (0, 1), // addbsie
        (0, 2), // snroffststr
        (0, 8), // transproce to spxattene
        (1, 2),
        (0, 2),
        (0, 2), // chexpstr
        (1, 1), // convexpstre
        (0, 5),
        (40, 6),
        (3, 4),
        (1, 1), // blkstrtinfoe
        (0, 24),
    ];
    let (_, f, at) = parse_fields(&fields, 200);
    assert_eq!((f.blocks, f.exponents[0][0], f.exponents[2][0]), (3, 1, 0));
    assert_eq!(at, fields.iter().map(|f| f.1 as usize).sum::<usize>());
}
