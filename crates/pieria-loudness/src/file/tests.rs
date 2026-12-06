use super::*;
use pieria_probe::speakers::{C, L, R};

#[test]
fn weighs_channels_by_their_speakers() {
    use Role::{Excluded as Lfe, Front as F, Surround as S};
    assert_eq!(roles(&[L, C, R, LS, RS, LFE1]), [F, F, F, S, S, Lfe]);
    assert_eq!(
        roles(&[L, R, LSR, RSR, LSS, RSS, LFE2]),
        [F, F, S, S, S, S, Lfe]
    );
    // A channel the stream names no speaker for counts as a front channel.
    assert_eq!(roles(&[L, R, 0]), [F, F, F]);
}

#[test]
fn unlabelled_channels_count_as_ffmpegs_default_layouts() {
    use Role::{Excluded as Lfe, Front as F, Surround as S};
    assert_eq!(roles(&[0; 3]), [F, F, Lfe]);
    assert_eq!(roles(&[0; 4]), [F, F, F, S]);
    assert_eq!(roles(&[0; 8]), [F, F, F, Lfe, S, S, S, S]);
    assert_eq!(roles(&[0; 10]), [F; 10]);
}

#[test]
fn opus_channels_that_name_no_speakers_count_at_1() {
    use Role::{Excluded as Lfe, Front as F, Surround as S};
    assert_eq!(stream_roles(true, &[0; 3]), [F; 3]);
    assert_eq!(stream_roles(true, &[0; 4]), [F; 4]);
    assert_eq!(stream_roles(true, &[0; 8]), [F; 8]);
    // Other codecs' unnamed channels, and Opus's named ones, count as before.
    assert_eq!(stream_roles(false, &[0; 4]), [F, F, F, S]);
    assert_eq!(
        stream_roles(true, &[L, C, R, LS, RS, LFE1]),
        [F, F, F, S, S, Lfe]
    );
}
