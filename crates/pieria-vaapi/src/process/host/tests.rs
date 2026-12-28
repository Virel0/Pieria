//! Pictures from host memory on the fake driver, which gives no images: what is written into its
//! surfaces isn't seen here, only when.

use super::*;
use crate::sys::fake::Fake;

const HALF: Process = Process {
    size: Some([32, 16]),
    bit_depth: Some(8),
    chroma_location: 0,
    full_range: false,
};

fn opened(held: usize) -> (&'static Fake, HostProcessor) {
    let (fake, display) = Fake::open();
    let given = given([64, 32], 10).unwrap();
    let host =
        HostProcessor::on(Arc::new(display), given, (HALF, held), &Limits::default()).unwrap();
    (fake, host)
}

/// No surface is written while a job that reads it may run, with as many pictures held as may be.
#[test]
fn a_surface_is_written_again_only_once_its_picture_was_waited_for() {
    let (fake, mut host) = opened(2);
    let open = host.session.as_mut().unwrap();
    let mut held = std::collections::VecDeque::new();
    for _ in 0..8 {
        let source = open.source().unwrap();
        assert_eq!(Arc::strong_count(&source), 2, "a job still reads it");
        held.push_back(open.process(source, &HALF).unwrap());
        assert_eq!(held.back().unwrap().size(), [32, 16]);
        if held.len() > 2 {
            held.pop_front();
        }
    }
    drop(host);
    drop(held);
    fake.assert_over();
}

/// A driver that gives no image to write a picture through says so, and leaves nothing.
#[test]
fn a_picture_that_cannot_be_copied_in_fails() {
    let (fake, mut host) = opened(0);
    let deep = vec![0; 64 * 32 * 3];
    let failed = host.picture(&deep, ([64, 32], 10), HALF);
    assert!(matches!(
        failed,
        Err(DecodeError::Va(..) | DecodeError::Driver(_))
    ));
    // One of another length than its size says never gets that far.
    let short = host.picture(&deep[1..], ([64, 32], 10), HALF);
    assert!(matches!(short, Err(DecodeError::Internal(_))));
    drop(host);
    fake.assert_over();
}

#[test]
fn a_driver_that_processes_nothing_is_unsupported() {
    for call in ["create config", "create context", "create surfaces"] {
        let (fake, display) = Fake::open();
        fake.fail(call, 0);
        let given = given([64, 32], 8).unwrap();
        let host = HostProcessor::on(Arc::new(display), given, (HALF, 1), &Limits::default());
        assert!(
            matches!(host.err(), Some(DecodeError::Unsupported(_))),
            "{call}"
        );
        fake.assert_over();
    }
    assert!(given([63, 32], 8).is_err() && given([64, 0], 8).is_err());
    assert!(given([64, 32], 12).is_err());
}
