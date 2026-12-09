use super::*;

/// A driver that says it has `first` items, then writes `second` of them (at most the room it
/// was given, as Vulkan requires) and returns `result`.
fn driver(
    first: u32,
    second: u32,
    result: vk::Result,
) -> impl FnMut(&mut u32, *mut u8) -> vk::Result {
    move |count, out| {
        if out.is_null() {
            *count = first;
            return vk::Result::SUCCESS;
        }
        let room = *count;
        *count = second.min(room);
        let result = if second > room {
            vk::Result::INCOMPLETE
        } else {
            result
        };
        for i in 0..*count {
            // SAFETY: `i` < `room`, the number of elements of the buffer `out` points to.
            unsafe { out.add(i as usize).write(7) };
        }
        result
    }
}

#[test]
fn takes_what_the_driver_writes() {
    let limits = Limits::default();
    let items = two_calls(&limits, 0u8, driver(3, 3, vk::Result::SUCCESS)).unwrap();
    assert_eq!(items, [7, 7, 7]);
    let fewer = two_calls(&limits, 0u8, driver(3, 1, vk::Result::SUCCESS)).unwrap();
    assert_eq!(fewer, [7]);
    let more = two_calls(&limits, 0u8, driver(2, 9, vk::Result::SUCCESS)).unwrap();
    assert_eq!(
        more,
        [7, 7],
        "a list that grew between the calls stops at the first count"
    );
}

#[test]
fn refuses_counts_past_the_limits() {
    let limits = Limits {
        max_elements: 4,
        ..Limits::default()
    };
    let e = two_calls(&limits, 0u8, driver(5, 5, vk::Result::SUCCESS)).unwrap_err();
    assert!(matches!(e, Failure::Limit(_)));
    let small = Limits {
        max_allocation: 100,
        ..Limits::default()
    };
    assert!(bounded::<[u8; 50]>(2, &small).is_ok());
    assert!(matches!(
        bounded::<[u8; 50]>(3, &small),
        Err(Failure::Limit(_))
    ));
    assert!(bounded::<u8>(u32::MAX, &Limits::default()).is_err());
}

#[test]
fn passes_on_a_failed_call() {
    let limits = Limits::default();
    let e = two_calls(
        &limits,
        0u8,
        driver(2, 2, vk::Result::ERROR_OUT_OF_HOST_MEMORY),
    );
    assert_eq!(e, Err(Failure::Vulkan(-1)));
}

/// Needs a Vulkan driver, so CI skips it. Run it on a machine with a GPU:
/// `cargo test -p pieria-gpu -- --ignored`. It checks only what holds on any such machine.
#[test]
#[ignore = "needs a GPU with a Vulkan driver"]
fn describes_this_machines_gpus() {
    let report = crate::capabilities(&Limits::default());
    assert_eq!(
        report.vulkan,
        crate::Status::Available,
        "{:?}",
        report.detail
    );
    assert!(!report.devices.is_empty());
    for device in &report.devices {
        assert!(!device.name.is_empty());
        assert!(device.problems.is_empty(), "{:?}", device.problems);
    }
}
