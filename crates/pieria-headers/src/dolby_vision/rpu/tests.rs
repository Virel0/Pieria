use super::bits::BitWriter;
use super::*;

fn coef(int: i64, frac: u64) -> Coef {
    Coef { int, frac }
}

fn sequence(disable_residual: bool) -> Sequence {
    Sequence {
        chroma_resampling_explicit_filter: false,
        coefficient_data_type: 0,
        coefficient_log2_denom: 23,
        vdr_rpu_normalized_idc: 1,
        bl_video_full_range: false,
        bl_bit_depth_minus8: 2,
        el_bit_depth_minus8: 2,
        vdr_bit_depth_minus8: 4,
        spatial_resampling_filter: false,
        reserved_zero_3bits: 0,
        el_spatial_resampling_filter: !disable_residual,
        disable_residual,
    }
}

fn dm() -> Dm {
    Dm {
        affected_dm_metadata_id: 0,
        current_dm_metadata_id: 0,
        scene_refresh_flag: 1,
        ycc_to_rgb: [8192, 0, 12900, 8192, -1534, -3836, 8192, 15201, 0],
        ycc_to_rgb_offset: [0, 1 << 29, 1 << 29],
        rgb_to_lms: [5845, 9702, 837, 2568, 12256, 1561, 0, 679, 15705],
        signal_eotf: 65535,
        signal_eotf_params: [0, 0],
        signal_eotf_param2: 0,
        signal_bit_depth: 12,
        signal_color_space: 2,
        signal_chroma_format: 0,
        signal_full_range_flag: 1,
        source_min_pq: 62,
        source_max_pq: 3696,
        source_diagonal: 42,
        ext_blocks: vec![
            ExtBlock {
                level: 1,
                payload: RawBits::new(vec![0x00, 0x7C, 0x0B, 0xD0, 0x00], 40).unwrap(),
            },
            ExtBlock {
                level: 200,
                payload: RawBits::new(vec![0xAB, 0xCD], 16).unwrap(),
            },
        ],
    }
}

/// A profile 7 RPU: two pieces of luma, regression for one chroma, and a residual that is
/// non-zero (`fel`) or always zero.
fn profile_7(fel: bool) -> Rpu {
    let poly = |k: u64| Piece::Polynomial {
        order_minus1: 1,
        coefs: vec![coef(0, 1000 + k), coef(1, 4_000_000), coef(-1, 8_000_000)],
    };
    let mmr = Piece::Mmr {
        order_minus1: 1,
        constant: coef(-2, 12_345),
        coefs: vec![[coef(1, 7); 7], [coef(-1, 9); 7]],
    };
    let (slope, threshold) = if fel { (2_000_000, 3) } else { (0, 0) };
    Rpu {
        rpu_format: 0,
        vdr_rpu_profile: 1,
        vdr_rpu_level: 0,
        sequence: Some(sequence(false)),
        prediction: Prediction::Sent(Box::new(Frame {
            vdr_rpu_id: 0,
            mapping_color_space: 0,
            mapping_chroma_format_idc: 0,
            pivots: [vec![0, 512, 511], vec![0, 1023], vec![64, 896]],
            nlq_header: Some(NlqHeader {
                method: 0,
                pivots: [0, 1023],
            }),
            pieces: [
                vec![poly(0), poly(1)],
                vec![mmr],
                vec![Piece::Linear(vec![coef(0, 5), coef(1, 6)])],
            ],
            nlq: Some([0u16, 1, 2].map(|k| Nlq {
                offset: 512 + k,
                vdr_in_max: coef(1, 0),
                slope: coef(0, slope),
                threshold: coef(0, threshold),
            })),
        })),
        dm: Some(dm()),
        tail: Tail::default(),
    }
}

fn frame(rpu: &Rpu) -> &Frame {
    match &rpu.prediction {
        Prediction::Sent(f) => f,
        Prediction::Previous(_) => panic!("a sent prediction"),
    }
}

#[test]
fn writes_and_reads_back_every_field() {
    for fel in [true, false] {
        let rpu = profile_7(fel);
        let rbsp = rpu.write(None).unwrap();
        assert_eq!(rbsp.first(), Some(&PREFIX));
        assert_eq!(rbsp.last(), Some(&0x80));
        let read = Rpu::parse(&rbsp, None).unwrap();
        assert_eq!(read, rpu);
        assert_eq!(read.write(None).unwrap(), rbsp);
    }
}

#[test]
fn the_crc_covers_the_data_after_the_prefix_byte() {
    let rbsp = profile_7(true).write(None).unwrap();
    let n = rbsp.len();
    let crc = pieria_bits::crc32_mpeg2(&rbsp[1..n - 5]);
    assert_eq!(rbsp[n - 5..n - 1], crc.to_be_bytes());
    for i in [1, n / 2, n - 3] {
        let mut bad = rbsp.clone();
        bad[i] ^= 0x10;
        assert!(Rpu::parse(&bad, None).is_err(), "byte {i}");
    }
    let mut padded = rbsp.clone();
    padded.extend_from_slice(&[0, 0]);
    assert!(
        Rpu::parse(&padded, None).is_ok(),
        "zero bytes after the trailing bits"
    );
    assert!(Rpu::parse(&rbsp[1..], None).is_err(), "no prefix byte");
    assert!(
        Rpu::parse(&rbsp[..n - 1], None).is_err(),
        "no trailing bits"
    );
    assert!(Rpu::parse(&[], None).is_err());
}

#[test]
fn sequence_information_carries_over() {
    let mut rpu = profile_7(false);
    let seq = rpu.sequence.take();
    let rbsp = rpu.write(seq.as_ref()).unwrap();
    assert!(Rpu::parse(&rbsp, None).is_err(), "nothing to go on");
    assert_eq!(Rpu::parse(&rbsp, seq.as_ref()).unwrap(), rpu);
    rpu.prediction = Prediction::Previous(3);
    let rbsp = rpu.write(seq.as_ref()).unwrap();
    assert_eq!(
        Rpu::parse(&rbsp, seq.as_ref()).unwrap().prediction,
        Prediction::Previous(3)
    );
}

#[test]
fn a_full_enhancement_layer_becomes_the_identity() {
    let mut rpu = profile_7(true);
    convert::convert(&mut rpu, Some(&sequence(false))).unwrap();
    let s = rpu.sequence.unwrap();
    assert!(s.disable_residual && !s.el_spatial_resampling_filter);
    let f = frame(&rpu);
    assert_eq!((f.nlq_header, f.nlq), (None, None));
    for (pivots, pieces) in f.pivots.iter().zip(&f.pieces) {
        assert_eq!(pivots, &[0, 1023]);
        assert_eq!(
            pieces,
            &[Piece::Polynomial {
                order_minus1: 0,
                coefs: vec![coef(0, 0), coef(1, 0)]
            }]
        );
    }
    let dm = rpu.dm.as_ref().unwrap();
    assert_eq!(dm.ycc_to_rgb, convert::YCC_TO_RGB_81);
    assert_eq!(dm.ycc_to_rgb_offset, convert::YCC_TO_RGB_OFFSET_81);
    assert_eq!(dm.rgb_to_lms, convert::RGB_TO_LMS_81);
    assert_eq!(dm.signal_color_space, 0);
    assert_eq!(
        dm.ext_blocks,
        self::dm().ext_blocks,
        "extension blocks are kept"
    );
    let rbsp = rpu.write(None).unwrap();
    assert_eq!(Rpu::parse(&rbsp, None).unwrap(), rpu);
}

#[test]
fn a_residual_that_is_always_zero_keeps_the_mapping() {
    let mut rpu = profile_7(false);
    let before = frame(&rpu).clone();
    convert::convert(&mut rpu, Some(&sequence(false))).unwrap();
    let after = frame(&rpu);
    assert_eq!(
        (&after.pivots, &after.pieces),
        (&before.pivots, &before.pieces)
    );
    assert_eq!(after.nlq, None);
}

#[test]
fn rewrites_nal_units_and_their_emulation_prevention() {
    // Coefficients of zero bytes make the RBSP need emulation prevention.
    let mut rpu = profile_7(true);
    if let Prediction::Sent(f) = &mut rpu.prediction {
        f.pieces[0][0] = Piece::Polynomial {
            order_minus1: 1,
            coefs: vec![coef(0, 0); 3],
        };
    }
    let rbsp = rpu.write(None).unwrap();
    let mut nal = vec![0x7C, 0x01];
    nal.extend_from_slice(&crate::nal::emulation_prevented(&rbsp));
    assert!(nal.len() > rbsp.len() + 2, "the payload needed escaping");
    let mut to81 = To81::new();
    let out = to81.nal(&nal).unwrap();
    assert_eq!(out[..2], [0x7C, 0x01]);
    assert!(!out.windows(3).any(|w| w[0] == 0 && w[1] == 0 && w[2] <= 2));
    let read = Rpu::parse(&crate::nal::rbsp(&out[2..]), None).unwrap();
    assert!(read.sequence.unwrap().disable_residual);
    // Converting it again changes nothing.
    assert_eq!(To81::new().nal(&out).unwrap(), out);
    assert!(to81.nal(&[0x40, 0x01, 0x0C]).is_err(), "not an RPU");
    assert!(to81.nal(&[0x7C]).is_err());
}

#[test]
fn moves_a_tail_only_to_where_it_started_in_its_byte() {
    let mut rpu = profile_7(false);
    let rbsp = {
        let mut w = BitWriter::default();
        w.put(0xA5, 8);
        rpu.tail = Tail {
            bits: RawBits::new(w.into_bytes(), 8).unwrap(),
            phase: 0,
        };
        rpu.write(None).unwrap()
    };
    let read = Rpu::parse(&rbsp, None).unwrap();
    assert_eq!(
        read.tail, rpu.tail,
        "after the extension blocks, the tail starts a byte"
    );
    rpu.tail.phase = 3;
    assert!(rpu.write(None).is_err());
}

/// The header of a profile 7 RPU up to its first pivot count, then `rest` writes the remainder
/// of a hand-built RPU.
fn crafted(rest: impl FnOnce(&mut BitWriter)) -> Vec<u8> {
    let mut w = BitWriter::default();
    w.put(2, 6);
    w.put(0, 11);
    w.put(1, 4);
    w.put(0, 4);
    w.flag(true);
    w.flag(false);
    w.put(0, 2);
    w.ue(23);
    w.put(1, 2);
    w.flag(false);
    w.ue(2);
    w.ue(2);
    w.ue(4);
    w.flag(false);
    w.put(0, 3);
    w.flag(true);
    w.flag(false);
    rest(&mut w);
    let data = w.into_bytes();
    let mut rbsp = vec![PREFIX];
    rbsp.extend_from_slice(&data);
    rbsp.extend_from_slice(&pieria_bits::crc32_mpeg2(&data).to_be_bytes());
    rbsp.push(0x80);
    rbsp
}

#[test]
fn refuses_counts_and_lengths_past_their_bounds() {
    let header = |w: &mut BitWriter, dm: bool| {
        w.flag(dm);
        w.flag(false);
        w.ue(0);
        w.ue(0);
        w.ue(0);
    };
    let too_many_pivots = crafted(|w| {
        header(w, false);
        w.ue(16);
    });
    assert_eq!(
        Rpu::parse(&too_many_pivots, None),
        Err(Error::Invalid {
            at: 0,
            what: "more than 17 pivots"
        })
    );
    let id = crafted(|w| {
        w.flag(false);
        w.flag(false);
        w.ue(16);
    });
    assert!(Rpu::parse(&id, None).is_err(), "an RPU ID over 15");
    // A display management payload claiming more blocks, or longer ones, than it holds.
    for (count, length) in [(255, 1), (1, u64::from(u32::MAX))] {
        let data = crafted(|w| {
            w.flag(true);
            w.flag(true);
            w.ue(0);
            for _ in 0..3 {
                w.ue(0);
            }
            // The fixed fields, all zero.
            for _ in 0..509 {
                w.bit(false);
            }
            w.ue(count);
            w.align();
            w.ue(length);
            w.put(1, 8);
        });
        assert!(
            Rpu::parse(&data, None).is_err(),
            "{count} blocks of {length} bytes"
        );
    }
}

#[test]
fn refuses_what_it_wasnt_written_for() {
    let mut rpu = profile_7(true);
    rpu.rpu_format = 0x100;
    assert!(rpu.write(None).is_err(), "a later major version");
    let mut rpu = profile_7(true);
    if let Some(s) = &mut rpu.sequence {
        s.reserved_zero_3bits = 1;
    }
    assert!(
        Rpu::parse(&rpu.write(None).unwrap(), None).is_err(),
        "reserved bits"
    );
    let mut rpu = profile_7(true);
    if let Prediction::Sent(f) = &mut rpu.prediction {
        f.nlq_header = Some(NlqHeader {
            method: 1,
            pivots: [0, 1023],
        });
    }
    assert!(
        rpu.write(None).is_err(),
        "an NLQ method other than the linear dead zone"
    );
    let partitions = crafted(|w| {
        w.flag(false);
        w.flag(false);
        w.ue(0);
        w.ue(0);
        w.ue(0);
        for _ in 0..3 {
            w.ue(0);
            w.put(0, 10);
            w.put(1023, 10);
        }
        w.put(0, 3);
        w.put(0, 10);
        w.put(1023, 10);
        w.ue(1);
        w.ue(0);
    });
    assert_eq!(
        Rpu::parse(&partitions, None),
        Err(Error::Unsupported {
            at: 0,
            what: "an RPU split into partitions"
        })
    );
}

#[test]
fn floating_point_coefficients_are_kept_but_not_replaced() {
    let mut rpu = profile_7(true);
    if let Some(s) = &mut rpu.sequence {
        s.coefficient_data_type = 1;
        s.coefficient_log2_denom = 0;
    }
    for piece in match &mut rpu.prediction {
        Prediction::Sent(f) => f.pieces.iter_mut().flatten(),
        Prediction::Previous(_) => unreachable!(),
    } {
        let zero = |c: &mut Coef| c.int = 0;
        match piece {
            Piece::Polynomial { coefs, .. } | Piece::Linear(coefs) => {
                coefs.iter_mut().for_each(zero)
            }
            Piece::Mmr {
                constant, coefs, ..
            } => {
                zero(constant);
                coefs.iter_mut().flatten().for_each(zero);
            }
        }
    }
    if let Prediction::Sent(f) = &mut rpu.prediction {
        for n in f.nlq.iter_mut().flatten() {
            for c in [&mut n.vdr_in_max, &mut n.slope, &mut n.threshold] {
                c.int = 0;
            }
        }
    }
    let rbsp = rpu.write(None).unwrap();
    assert_eq!(Rpu::parse(&rbsp, None).unwrap(), rpu);
    let seq = rpu.sequence;
    assert!(convert::convert(&mut rpu, seq.as_ref()).is_err());
}

#[test]
fn raw_bits_keep_only_their_length() {
    let bits = RawBits::new(vec![0xFF, 0xFF], 12).unwrap();
    assert_eq!((bits.bytes(), bits.len()), (&[0xFF, 0xF0][..], 12));
    assert!(RawBits::new(vec![0xFF], 9).is_none());
    assert!(RawBits::default().is_empty());
}
