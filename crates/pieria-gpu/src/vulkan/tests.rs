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

fn listed(items: &[u8], cut: bool) -> Listed<u8> {
    Listed {
        items: items.to_vec(),
        cut,
    }
}

#[test]
fn takes_what_the_driver_writes() {
    let limits = Limits::default();
    let items = two_calls(&limits, 100, 0u8, driver(3, 3, vk::Result::SUCCESS));
    assert_eq!(items, Ok(listed(&[7, 7, 7], false)));
    let fewer = two_calls(&limits, 100, 0u8, driver(3, 1, vk::Result::SUCCESS));
    assert_eq!(fewer, Ok(listed(&[7], false)));
    let more = two_calls(&limits, 100, 0u8, driver(2, 9, vk::Result::SUCCESS));
    assert_eq!(
        more,
        Ok(listed(&[7, 7], true)),
        "a list that grew between the calls stops at the first count"
    );
}

#[test]
fn reads_at_most_the_items_asked_for() {
    let limits = Limits::default();
    let capped = two_calls(
        &limits,
        4,
        0u8,
        driver(8_000_000, 8_000_000, vk::Result::SUCCESS),
    );
    assert_eq!(capped, Ok(listed(&[7, 7, 7, 7], true)));
    let exact = two_calls(&limits, 4, 0u8, driver(4, 4, vk::Result::SUCCESS));
    assert_eq!(exact, Ok(listed(&[7, 7, 7, 7], false)));
}

#[test]
fn keeps_a_device_whose_extensions_couldnt_be_listed() {
    let (names, problems) = extension_names(Err(Failure::Vulkan(-1)));
    assert!(names.is_empty());
    assert_eq!(
        problems,
        ["listing extensions: VK_ERROR_OUT_OF_HOST_MEMORY"]
    );
    let mut extension = vk::ExtensionProperties::default();
    extension.extension_name[0] = b'V' as std::ffi::c_char;
    let cut = Listed {
        items: vec![extension],
        cut: true,
    };
    let (names, problems) = extension_names(Ok(cut));
    assert_eq!(names, ["V"]);
    assert_eq!(
        problems,
        ["more than 1024 extensions; the rest were left out"]
    );
}

#[test]
fn refuses_counts_past_the_limits() {
    let limits = Limits {
        max_elements: 4,
        ..Limits::default()
    };
    let e = two_calls(&limits, 100, 0u8, driver(5, 5, vk::Result::SUCCESS)).unwrap_err();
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
        100,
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
    crate::vulkan::on_gpu_thread(|| {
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
    });
}

/// Every GPU test runs on one thread, not its own, and its failure is the caller's, message and
/// all.
#[test]
fn runs_gpu_tests_on_one_thread_and_passes_failures_on() {
    use std::sync::mpsc::channel;
    let (send, receive) = channel();
    for _ in 0..2 {
        let send = send.clone();
        on_gpu_thread(move || send.send(std::thread::current().id()).unwrap());
    }
    let (first, second) = (receive.recv().unwrap(), receive.recv().unwrap());
    assert_eq!(first, second);
    assert_ne!(first, std::thread::current().id());
    let failed = std::panic::catch_unwind(|| on_gpu_thread(|| panic!("broken {}", 1)));
    let message = failed.unwrap_err().downcast::<String>().unwrap();
    assert_eq!(*message, "broken 1");
}
