//! Decoder-level checks with hand-made units: what isn't a picture is passed over.

use pieria_core::Limits;

use crate::{Decoder, Frame};

#[test]
fn units_without_pictures_put_out_nothing() {
    let mut d = Decoder::new(&Limits::default());
    let mut frames = 0;
    let mut sink = |_: &Frame<'_>| {
        frames += 1;
        Ok(())
    };
    // Empty, forbidden bit set, an access unit delimiter, a slice naming no parameter sets.
    for nal in [&[][..], &[0x80, 1], &[0x09, 0x10], &[0x65, 0x88, 0x84]] {
        d.push(nal, &mut sink).unwrap();
    }
    d.finish(&mut sink).unwrap();
    assert_eq!(frames, 0);
    assert_eq!(d.stats().skipped_slices, 1);
}

#[test]
fn data_partitions_are_refused() {
    let mut d = Decoder::new(&Limits::default());
    let mut sink = |_: &Frame<'_>| Ok(());
    assert!(d.push(&[0x02, 0x80], &mut sink).is_err());
}
