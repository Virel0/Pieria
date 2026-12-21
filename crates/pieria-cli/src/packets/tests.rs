use pieria_probe::{End, Interval};

use super::*;

#[test]
fn reads_intervals_as_ffprobe_writes_them() {
    let at = |start_ns, end| Interval { start_ns, end };
    assert_eq!(
        intervals("1.4%+#1,11.4%+#1").unwrap(),
        [
            at(Some(1_400_000_000), End::Packets(1)),
            at(Some(11_400_000_000), End::Packets(1))
        ]
    );
    assert_eq!(
        intervals("10%20.5").unwrap(),
        [at(Some(10_000_000_000), End::At(20_500_000_000))]
    );
    assert_eq!(
        intervals("%+2.5").unwrap(),
        [at(None, End::After(2_500_000_000))]
    );
    assert_eq!(
        intervals("-1.000000001%").unwrap(),
        [at(Some(-1_000_000_001), End::Open)]
    );
    assert_eq!(intervals(".5").unwrap(), [at(Some(500_000_000), End::Open)]);
}

#[test]
fn refuses_intervals_it_cant_read() {
    for bad in [
        "",
        ",",
        "1%,",
        "x%2",
        "1%+#",
        "1%+#-1",
        "1%+-2",
        "1.0000000001%",
        "1%2%3",
        "99999999999%",
        "1e3%",
        "+1%2",
        "1,,2",
    ] {
        assert_eq!(intervals(bad), None, "{bad}");
    }
}
