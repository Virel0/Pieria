use pieria_core::Error;
use pieria_headers::dolby_vision::rpu::{Prediction, RawBits, Rpu, Tail};

use super::Rpus;
use crate::testing::{DENOM, identity, plain_dm, sequence};

fn rpu(sent: bool, with_sequence: bool, with_dm: bool) -> Rpu {
    Rpu {
        rpu_format: 0,
        vdr_rpu_profile: 1,
        vdr_rpu_level: 0,
        sequence: with_sequence.then(|| sequence(10, 12, DENOM)),
        prediction: if sent {
            Prediction::Sent(Box::new(identity()))
        } else {
            Prediction::Previous(0)
        },
        dm: with_dm.then(plain_dm),
        tail: Tail {
            bits: RawBits::default(),
            phase: 0,
        },
    }
}

#[test]
fn a_stream_carries_sequence_mapping_and_display_data_forward() {
    let mut rpus = Rpus::new();
    let first = rpus
        .next(&rpu(true, true, true).write(None).unwrap())
        .unwrap();
    assert_eq!(first.composer.luma(100), 400);
    assert!((first.mastering.peak - 1000.6).abs() < 0.1);
    let seq = sequence(10, 12, DENOM);
    let later = rpu(false, false, false).write(Some(&seq)).unwrap();
    let second = rpus.next(&later).unwrap();
    assert_eq!(second, first);
}

#[test]
fn what_was_never_sent_is_refused() {
    let seq = sequence(10, 12, DENOM);
    let mut rpus = Rpus::new();
    let no_sequence = rpu(true, false, true);
    assert!(matches!(
        rpus.take(&no_sequence),
        Err(Error::Invalid { .. })
    ));
    let mut rpus = Rpus::new();
    let no_dm = rpu(true, true, false);
    assert!(matches!(rpus.take(&no_dm), Err(Error::Invalid { .. })));
    let mut rpus = Rpus::new();
    let previous = rpu(false, true, true);
    assert!(matches!(rpus.take(&previous), Err(Error::Invalid { .. })));
    let mut far = rpu(false, true, true);
    far.prediction = Prediction::Previous(u64::MAX);
    assert!(matches!(rpus.take(&far), Err(Error::Invalid { .. })));
    let mut wild = rpu(true, true, true);
    if let Prediction::Sent(f) = &mut wild.prediction {
        f.vdr_rpu_id = 16;
    }
    assert!(matches!(rpus.take(&wild), Err(Error::Invalid { .. })));
    assert!(rpus.next(&[0x19, 0, 0x80]).is_err());
    assert!(rpus.take(&rpu(true, true, true)).is_ok());
    assert!(
        rpus.next(&rpu(false, false, false).write(Some(&seq)).unwrap())
            .is_ok()
    );
}
