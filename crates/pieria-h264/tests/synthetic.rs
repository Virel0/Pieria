//! Hand-made streams for what no encoder at hand makes: a macroblock that reads past its
//! slice's data, parameter sets asking for more memory than the limits allow, temporal direct
//! prediction after memory management operation 5, and references that aren't there.

#![allow(clippy::unwrap_used, reason = "a test stops at the first surprise")]

mod synth;

use pieria_core::{Error, Limits};
use pieria_h264::{DecodeError, Decoder, Frame, Stats};
use synth::{Slice, Writer, pps, sps};

/// What decoding a stream gave: each frame's size and samples, the stats, and any error.
type Decoded = (Vec<([u32; 2], Vec<u8>)>, Stats, Option<DecodeError>);

/// Decodes `units` under `limits`.
fn decode(units: &[Vec<u8>], limits: &Limits) -> Decoded {
    let mut d = Decoder::new(limits);
    let mut frames = Vec::new();
    let mut sink = |f: &Frame<'_>| {
        frames.push((f.size, f.data.to_vec()));
        Ok(())
    };
    let mut error = None;
    for nal in units {
        if let Err(e) = d.push(nal, &mut sink) {
            error = Some(e);
            break;
        }
    }
    if error.is_none() {
        error = d.finish(&mut sink).err();
    }
    (frames, d.stats(), error)
}

/// Decodes `units` under `limits`: the frames' sizes, the stats, and any error.
fn run(units: &[Vec<u8>], limits: &Limits) -> (Vec<[u32; 2]>, Stats, Option<DecodeError>) {
    let (frames, stats, error) = decode(units, limits);
    (
        frames.into_iter().map(|(size, _)| size).collect(),
        stats,
        error,
    )
}

/// An IDR picture's slice holding `mbs` hand-written macroblocks.
fn idr_slice(mbs: impl Fn(&mut Writer), trailing: bool) -> Vec<u8> {
    let slice = Slice {
        reference: 3,
        idr: true,
        slice_type: 7,
        frame_num: 0,
        order_lsb: 0,
        spatial: false,
        active: None,
        mmco5: false,
    };
    let mut w = slice.header();
    mbs(&mut w);
    w.nal(slice.nal_header(), trailing)
}

#[test]
fn a_macroblock_reading_past_its_slice_is_concealed() {
    // One Intra_16x16 macroblock, DC prediction and no coefficients: mb_type 3, chroma DC, no QP
    // change, an empty luma DC block. Without the RBSP's stop bit, its last bit is taken as the
    // stop bit, so the macroblock reads past the data.
    let mb = |w: &mut Writer| {
        w.ue(3).ue(0).se(0).u(1, 1);
    };
    for (trailing, concealed) in [(true, 0), (false, 1)] {
        let units = [sps(30, (1, 1), 1, None), pps(), idr_slice(mb, trailing)];
        let (sizes, stats, error) = run(&units, &Limits::default());
        assert!(error.is_none());
        assert_eq!(sizes, [[16, 16]]);
        assert_eq!(
            stats.concealed_macroblocks, concealed,
            "trailing bits: {trailing}"
        );
        assert_eq!(stats.damaged_slices, concealed);
    }
}

#[test]
fn pictures_are_held_within_a_budget_of_the_limits() {
    // 64 × 64 macroblocks take 2.2 MB a picture. A budget of 16 MiB (16 allocations of 1 MiB)
    // can't hold 16 reference frames of them, whatever the level.
    let limits = Limits {
        max_allocation: 1 << 20,
        ..Limits::default()
    };
    let mb = |w: &mut Writer| synth::pcm(w, 16, 13);
    let units = [sps(255, (64, 64), 16, None), pps(), idr_slice(mb, true)];
    let (sizes, _, error) = run(&units, &limits);
    assert!(sizes.is_empty());
    assert!(
        matches!(error, Some(DecodeError::Stream(Error::TooLarge { .. }))),
        "{error:?}"
    );
    // One reference frame, but a buffer of 16 asked for: held to what level 1 allows, the one
    // reference frame, the picture decodes.
    let units = [sps(10, (64, 64), 1, Some(16)), pps(), idr_slice(mb, true)];
    let (sizes, stats, error) = run(&units, &limits);
    assert!(error.is_none(), "{error:?}");
    assert_eq!(sizes, [[1024, 1024]]);
    assert_eq!(stats.concealed_macroblocks, 4095);
}

/// A slice of a picture after the IDR one, its macroblocks written by `mbs`.
fn slice(s: &Slice, mbs: impl Fn(&mut Writer)) -> Vec<u8> {
    let mut w = s.header();
    mbs(&mut w);
    w.nal(s.nal_header(), true)
}

/// A slice header's fields for a picture after the IDR one.
fn after(reference: u8, slice_type: u32, frame_num: u64, order_lsb: u64) -> Slice {
    Slice {
        reference,
        idr: false,
        slice_type,
        frame_num,
        order_lsb,
        spatial: false,
        active: None,
        mmco5: false,
    }
}

/// A P_L0_16x16 macroblock alone in its picture, of reference `ref_idx` (coded only where the
/// list has two) moved by `mv`, with no residual.
fn p16(w: &mut Writer, ref_idx: Option<bool>, mv: (i32, i32)) {
    w.ue(0).ue(0); // mb_skip_run, mb_type
    if let Some(second) = ref_idx {
        w.u(1, u64::from(!second)); // te(v) of two references: one inverted bit
    }
    w.se(mv.0).se(mv.1).ue(0); // mvd (the prediction is zero), no coded block pattern
}

#[test]
fn temporal_direct_after_operation_5_scales_by_the_reset_counts() {
    // IDR (count 0), P1 (count 16) with operation 5, which leaves it at count 0 for later
    // pictures, P2 (count 24) moved 3 samples from P1, then a B picture at count 8 whose one
    // macroblock is B_Skip with temporal direct prediction. Its co-located block, in P2, moved
    // 12 quarter samples from P1; scaled by tb 8 and td 24 (8.4.1.2.3, DistScaleFactor 85)
    // that gives P1 at +4 and P2 at −8. The same picture coded as B_Bi_16x16 with those
    // vectors must decode the same. With P1 kept at count 16, tb would be −8 and td 8, and the
    // vectors −12 and −24.
    let mut p1 = after(2, 5, 1, 16);
    p1.mmco5 = true;
    let p2 = after(2, 5, 1, 24);
    let mut b = after(0, 6, 2, 8);
    b.active = Some((2, 2));
    let head = vec![
        sps(30, (1, 1), 2, None),
        pps(),
        idr_slice(|w| synth::pcm(w, 16, 13), true),
        slice(&p1, |w| p16(w, None, (0, 0))),
        slice(&p2, |w| p16(w, None, (12, 0))),
    ];
    let mut direct = head.clone();
    direct.push(slice(&b, |w| {
        w.ue(1); // one B_Skip macroblock
    }));
    let mut explicit = head;
    explicit.push(slice(&b, |w| {
        w.ue(0).ue(3).u(1, 1).u(1, 1); // B_Bi_16x16, both reference indices 0
        w.se(4).se(0).se(-8).se(0).ue(0);
    }));
    let (direct, stats, error) = decode(&direct, &Limits::default());
    assert!(
        error.is_none() && stats.damaged_slices == 0,
        "{error:?} {stats:?}"
    );
    let (explicit, _, _) = decode(&explicit, &Limits::default());
    assert_eq!(direct.len(), 4, "{stats:?}");
    assert_eq!(direct, explicit);
}

#[test]
fn a_reference_that_is_not_there_stands_for_the_last_one() {
    // After the IDR picture, a P picture asks for two references and predicts from the second,
    // which isn't there: it stands for the last reference picture, so the P picture repeats the
    // IDR picture rather than turning grey.
    let mut p = after(2, 5, 1, 2);
    p.active = Some((2, 0));
    let units = [
        sps(30, (1, 1), 2, None),
        pps(),
        idr_slice(|w| synth::pcm(w, 16, 13), true),
        slice(&p, |w| p16(w, Some(true), (0, 0))),
    ];
    let (frames, stats, error) = decode(&units, &Limits::default());
    assert!(error.is_none(), "{error:?}");
    assert_eq!(stats.missing_references, 1);
    assert_eq!(frames.len(), 2);
    assert_eq!(frames[0], frames[1]);
}

#[test]
fn a_cabac_macroblock_reading_past_its_slice_is_concealed() {
    // The fourth NAL unit of an x264 CABAC stream, a slice, cut to 574 bytes: its last
    // macroblock reads past the cut, and the end_of_slice_flag after it would be read from past
    // there too. That macroblock is concealed with the 27 the slice never reached, not kept.
    let path =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/files/cabac-weights.h264");
    let data = std::fs::read(path).unwrap();
    let mut units: Vec<Vec<u8>> = pieria_headers::nal::annex_b(&data)
        .into_iter()
        .map(<[u8]>::to_vec)
        .collect();
    let slice = units.get_mut(3).unwrap();
    assert!(matches!(slice.first(), Some(h) if h & 0x1F == 1 || h & 0x1F == 5));
    slice.truncate(574);
    let (_, stats, error) = decode(&units, &Limits::default());
    assert!(error.is_none(), "{error:?}");
    assert_eq!(stats.damaged_slices, 1);
    assert_eq!(stats.concealed_macroblocks, 28);
}
