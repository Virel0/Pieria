//! Tests for subbands 0 and 1 of the high resolution grid chunk.

use super::*;

/// A chunk of the profile byte alone has no codes, samples or scale factors.
#[test]
fn a_profile_alone_gives_nothing() {
    let low = LowBands::read(&[0x38]);
    assert!(low.lpc.iter().flatten().flatten().all(Option::is_none));
    assert_eq!(low.count, [[0; CHANNELS]; LOW]);
    assert_eq!(low.levels, [[[0; VALUES]; CHANNELS]; LOW]);
}
