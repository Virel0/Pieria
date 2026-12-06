use super::*;

/// ffmpeg's cookie for 16-bit stereo at 44.1 kHz.
const COOKIE: [u8; 24] = [
    0, 0, 0x10, 0, 0, 16, 40, 10, 14, 2, 0, 0xFF, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0xAC, 0x44,
];

#[test]
fn reads_the_cookie() {
    let config = Config::parse(&COOKIE).unwrap();
    assert_eq!(
        config,
        Config {
            frame_length: 4096,
            bit_depth: 16,
            pb: 40,
            mb: 10,
            kb: 14,
            channels: 2,
            max_frame_bytes: 0,
            average_bit_rate: 0,
            sample_rate: 44_100,
            layout: None,
        }
    );
    assert!(config.default_order());
    // MP4's atom: a version and flags first.
    let atom = [&[0; 4][..], &COOKIE].concat();
    assert_eq!(Config::from_atom(&atom), Ok(config));
    assert!(matches!(
        Config::from_atom(&[&[1, 0, 0, 0][..], &COOKIE].concat()),
        Err(Error::Unsupported { .. })
    ));
}

#[test]
fn reads_a_channel_layout_after_it() {
    // Apple's 5.1 cookie in CAF: the layout MPEG_5_1_D.
    let mut cookie = COOKIE.to_vec();
    cookie[9] = 6;
    cookie.extend([0, 0, 0, 24]);
    cookie.extend(b"chan");
    cookie.extend([0, 0, 0, 0, 0, 0x7C, 0, 6, 0, 0, 0, 0, 0, 0, 0, 0]);
    let config = Config::parse(&cookie).unwrap();
    assert_eq!(config.layout, Some(0x7C_0006));
    assert!(config.default_order());
    cookie[36] = 0x72;
    assert!(!Config::parse(&cookie).unwrap().default_order());
}

#[test]
fn refuses_what_it_doesnt_decode() {
    assert_eq!(
        Config::parse(&COOKIE[..23]),
        Err(Error::Truncated { at: 23 })
    );
    for (at, value) in [(4, 1), (5, 8), (5, 33), (9, 9)] {
        let mut cookie = COOKIE;
        cookie[at] = value;
        assert!(
            matches!(Config::parse(&cookie), Err(Error::Unsupported { .. })),
            "{at} {value}"
        );
    }
    let mut longer = COOKIE;
    longer[1] = 1;
    assert!(matches!(
        Config::parse(&longer),
        Err(Error::Unsupported { .. })
    ));
    for at in [2, 9, 23] {
        let mut cookie = COOKIE;
        cookie[at] = 0;
        if at == 23 {
            cookie[22] = 0;
        }
        assert!(
            matches!(Config::parse(&cookie), Err(Error::Invalid { .. })),
            "{at}"
        );
    }
}

#[test]
fn writes_cookies_it_reads_back() {
    // Apple's encoder's cookie for 16-bit stereo at 44.1 kHz, largest frame 12,806 bytes,
    // 771,383 bits per second.
    let apple = [
        0, 0, 0x10, 0, 0, 16, 40, 10, 14, 2, 0, 0xFF, 0, 0, 0x32, 0x06, 0, 0x0B, 0xC5, 0x37, 0, 0,
        0xAC, 0x44,
    ];
    let config = Config::parse(&apple).unwrap();
    assert_eq!(config.cookie(), apple);
    let atom = config.atom();
    assert_eq!(atom[..4], [0; 4]);
    assert_eq!(Config::from_atom(&atom).unwrap(), config);
}
