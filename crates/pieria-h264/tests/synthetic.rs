//! Hand-made streams for what no encoder at hand makes: a macroblock that reads past its
//! slice's data, and parameter sets asking for more memory than the limits allow.

#![allow(clippy::unwrap_used, reason = "a test stops at the first surprise")]

mod synth;

use pieria_core::{Error, Limits};
use pieria_h264::{DecodeError, Decoder, Frame, Stats};
use synth::{Slice, Writer, pps, sps};

/// Decodes `units` under `limits`: the frames' sizes, the stats, and any error.
fn run(units: &[Vec<u8>], limits: &Limits) -> (Vec<[u32; 2]>, Stats, Option<DecodeError>) {
    let mut d = Decoder::new(limits);
    let mut sizes = Vec::new();
    let mut sink = |f: &Frame<'_>| {
        sizes.push(f.size);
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
    (sizes, d.stats(), error)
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
