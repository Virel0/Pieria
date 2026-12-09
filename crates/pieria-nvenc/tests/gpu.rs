//! Tests on a real NVIDIA GPU. Those that need one are ignored by default, as CI has none; run
//! them on a machine with NVIDIA's driver with `cargo test -p pieria-nvenc -- --ignored`.

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "a test stops at the first surprise"
)]

use pieria_core::Limits;
use pieria_nvenc::{Nvidia, RateControl, Settings, Tuning};

fn settings() -> Settings {
    Settings {
        width: 320,
        height: 240,
        frame_rate: [30, 1],
        rate_control: RateControl::ConstantQp(28),
        gop: 5,
        preset: 4,
        tuning: Tuning::HighQuality,
        lookahead: 0,
        adaptive_quantisation: false,
    }
}

#[test]
fn opening_without_nvidias_driver_says_it_is_unavailable() {
    // On a machine with the driver this opens a session, which is also right.
    if let Err(e) = Nvidia::open(&settings(), &Limits::default()) {
        assert!(e.unavailable(), "{e}");
    }
}

#[test]
#[ignore = "needs an NVIDIA GPU and driver"]
fn opens_a_session_with_a_sequence_then_a_picture_parameter_set() {
    let nvidia = Nvidia::open(&settings(), &Limits::default()).unwrap();
    let sets = nvidia.parameter_sets();
    assert!(sets.starts_with(&[0, 0, 0, 1]), "{sets:02x?}");
    assert_eq!(sets[4] & 0x1f, 7, "a sequence parameter set first");
    assert!(
        sets.windows(5)
            .any(|w| w[..4] == [0, 0, 0, 1] && w[4] & 0x1f == 8)
    );
}

#[test]
#[ignore = "needs an NVIDIA GPU and driver"]
fn frees_each_session_so_many_can_be_opened_in_turn() {
    // Consumer GPUs allow only a few NVENC sessions at once, so a leaked session would make a
    // later open fail.
    for lookahead in 0..20 {
        let settings = Settings {
            lookahead,
            adaptive_quantisation: lookahead % 2 == 1,
            rate_control: RateControl::Vbr(1_000_000),
            ..settings()
        };
        drop(Nvidia::open(&settings, &Limits::default()).unwrap());
    }
}

#[test]
#[ignore = "needs an NVIDIA GPU and driver"]
fn refuses_a_size_the_driver_refuses_and_frees_what_it_made() {
    // NVENC's H.264 encoder takes no picture this small; the failure must leave nothing open.
    let tiny = Settings {
        width: 2,
        height: 2,
        ..settings()
    };
    for _ in 0..20 {
        let error = Nvidia::open(&tiny, &Limits::default()).err().unwrap();
        assert!(!error.unavailable(), "{error}");
    }
    drop(Nvidia::open(&settings(), &Limits::default()).unwrap());
}

#[test]
#[ignore = "needs an NVIDIA GPU and driver"]
fn sessions_on_one_thread_leave_each_other_alone() {
    // Each session's CUDA context is current only during its own calls, so dropping the first
    // while the second is open, then the second, leaves a third free to open.
    let first = Nvidia::open(&settings(), &Limits::default()).unwrap();
    let second = Nvidia::open(&settings(), &Limits::default()).unwrap();
    drop(first);
    drop(second);
    let third = Nvidia::open(&settings(), &Limits::default()).unwrap();
    assert!(third.parameter_sets().starts_with(&[0, 0, 0, 1]));
}
