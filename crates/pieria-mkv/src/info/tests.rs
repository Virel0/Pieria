use super::*;
use crate::testing::{float as f, uint as u};

#[test]
fn reads_the_tick_and_the_duration_in_nanoseconds() {
    let body = [u(ids::TIMESTAMP_SCALE, 1_000_000), f(ids::DURATION, 1500.5)].concat();
    assert_eq!(
        parse(&body, 0),
        Ok(Info {
            timestamp_scale: 1_000_000,
            duration_ns: Some(1_500_500_000)
        })
    );
}

#[test]
fn a_millisecond_tick_and_no_duration_unless_said() {
    assert_eq!(
        parse(&[], 0),
        Ok(Info {
            timestamp_scale: 1_000_000,
            duration_ns: None
        })
    );
}

#[test]
fn a_zero_tick_is_refused_and_a_meaningless_duration_is_dropped() {
    assert!(parse(&u(ids::TIMESTAMP_SCALE, 0), 0).is_err());
    for nonsense in [f64::NAN, f64::INFINITY, -1.0, 0.0, 1e300] {
        let body = f(ids::DURATION, nonsense);
        assert_eq!(parse(&body, 0).unwrap().duration_ns, None, "{nonsense}");
    }
}
