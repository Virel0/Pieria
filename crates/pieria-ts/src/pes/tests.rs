use super::*;
use crate::testing::pes_start;

#[test]
fn reads_presentation_and_decode_times() {
    assert_eq!(timestamps(&pes_start(900_000, None)), (Some(900_000), None));
    assert_eq!(
        timestamps(&pes_start(126_000, Some(122_400))),
        (Some(126_000), Some(122_400))
    );
    let max = (1 << 33) - 1;
    assert_eq!(
        timestamps(&pes_start(max, None)),
        (Some(max), None),
        "all 33 bits"
    );
}

#[test]
fn no_times_where_a_packet_carries_none() {
    let mut padding = pes_start(1, None);
    padding[3] = 0xBE;
    assert_eq!(timestamps(&padding), (None, None));
    assert_eq!(
        timestamps(&[0, 0, 2, 0xE0]),
        (None, None),
        "not a PES start code"
    );
    let mut no_flags = pes_start(1, None);
    no_flags[7] = 0;
    assert_eq!(timestamps(&no_flags), (None, None));
    assert_eq!(
        timestamps(&pes_start(1, None)[..10]),
        (None, None),
        "cut short"
    );
}
