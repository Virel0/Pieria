use super::*;

#[test]
fn settings_a_stream_cant_carry_are_refused() {
    let good = Settings::new(44_100, 2, 16);
    assert_eq!((good.block_size, good.level), (4096, 5));
    assert!(good.check().is_ok());
    let bad = [
        Settings {
            sample_rate: 0,
            ..good
        },
        Settings {
            sample_rate: 1 << 20,
            ..good
        },
        Settings {
            channels: 0,
            ..good
        },
        Settings {
            channels: 9,
            ..good
        },
        Settings {
            bits_per_sample: 3,
            ..good
        },
        Settings {
            bits_per_sample: 33,
            ..good
        },
        Settings {
            block_size: 15,
            ..good
        },
        Settings { level: 9, ..good },
    ];
    for s in bad {
        assert!(s.check().is_err(), "{s:?}");
    }
    for s in [
        Settings {
            sample_rate: (1 << 20) - 1,
            ..good
        },
        Settings {
            bits_per_sample: 4,
            channels: 8,
            ..good
        },
        Settings {
            bits_per_sample: 32,
            channels: 1,
            ..good
        },
        Settings {
            block_size: 16,
            ..good
        },
        Settings {
            block_size: 65535,
            level: 0,
            ..good
        },
    ] {
        assert!(s.check().is_ok(), "{s:?}");
    }
}

#[test]
fn levels_stay_within_the_streamable_subset_and_work_harder_as_they_rise() {
    let mut last = Tools::level(0);
    for level in 0..=8 {
        let t = Tools::level(level);
        assert!(
            t.max_lpc_order <= 12 && t.max_partition_order <= 8,
            "level {level}"
        );
        assert!(t.max_lpc_order >= last.max_lpc_order);
        assert!(t.orders >= last.orders);
        assert!(t.precisions.iter().all(|p| (1..=15).contains(p)));
        assert_eq!(t.max_lpc_order == 0, t.precisions.is_empty());
        last = t;
    }
    assert_eq!(Tools::level(200), Tools::level(8));
}
