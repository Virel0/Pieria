use super::*;

#[test]
fn sizes_within_the_limits_pass_and_others_say_which_limit() {
    let limits = Limits {
        max_allocation: 100,
        max_elements: 10,
        max_depth: 3,
    };
    assert_eq!(limits.allocation(100, 0), Ok(100));
    assert_eq!(
        limits.allocation(101, 7),
        Err(Error::TooLarge {
            at: 7,
            limit: Limit::Allocation
        })
    );
    assert_eq!(limits.elements(10, 0), Ok(10));
    assert_eq!(
        limits.elements(u64::MAX, 2),
        Err(Error::TooLarge {
            at: 2,
            limit: Limit::Elements
        })
    );
    assert_eq!(limits.depth(3, 0), Ok(()));
    assert_eq!(
        limits.depth(4, 9),
        Err(Error::TooLarge {
            at: 9,
            limit: Limit::Depth
        })
    );
}

#[test]
fn no_limit_lets_a_size_past_what_the_machine_can_address() {
    let limits = Limits {
        max_allocation: u64::MAX,
        max_elements: u64::MAX,
        max_depth: u32::MAX,
    };
    if usize::BITS < 64 {
        assert!(limits.allocation(u64::MAX, 0).is_err());
    } else {
        assert_eq!(limits.allocation(u64::MAX, 0), Ok(usize::MAX));
    }
}

#[test]
fn the_default_limits_are_the_documented_ones() {
    let limits = Limits::default();
    assert_eq!(limits.max_allocation, 64 * 1024 * 1024);
    assert_eq!(limits.max_elements, 8_000_000);
    assert_eq!(limits.max_depth, 32);
}
