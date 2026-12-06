use super::*;

#[test]
fn puts_speakers_in_ac3_order() {
    // WAV's 5.1 with side surrounds: L R C LFE Ls Rs.
    let (layout, order) = of(&[L, R, C, LFE1, LSS, RSS]).unwrap();
    assert_eq!(
        layout,
        Layout {
            acmod: 7,
            lfe: true
        }
    );
    assert_eq!(order, [0, 2, 1, 4, 5, 3]);
    let (layout, order) = of(&[R, L]).unwrap();
    assert_eq!(
        (layout, order),
        (
            Layout {
                acmod: 2,
                lfe: false
            },
            vec![1, 0]
        )
    );
    assert_eq!(
        of(&[C]).unwrap().0,
        Layout {
            acmod: 1,
            lfe: false
        }
    );
    assert_eq!(
        of(&[L, R, CS]).unwrap().0,
        Layout {
            acmod: 4,
            lfe: false
        }
    );
    assert_eq!(
        of(&[L, R, LSR, RSR, LFE1]).unwrap().0,
        Layout {
            acmod: 6,
            lfe: true
        }
    );
    // Unnamed channels by count.
    assert_eq!(of(&[0, 0, 0, 0, 0, 0]).unwrap().1, [0, 2, 1, 4, 5, 3]);
    assert_eq!(
        of(&[0]).unwrap().0,
        Layout {
            acmod: 1,
            lfe: false
        }
    );
}

#[test]
fn refuses_what_ac3_has_no_place_for() {
    // 7.1: side and rear surrounds both.
    assert_eq!(of(&[L, R, C, LFE1, LSR, RSR, LSS, RSS]), None);
    assert_eq!(of(&[L, L]), None);
    assert_eq!(of(&[0, 0, 0, 0]), None);
    assert_eq!(of(&[L, C]), None);
}

#[test]
fn picks_rates_as_ffmpeg_does() {
    let picked: Vec<u32> = [8000, 22_050, 32_000, 44_100, 48_000, 88_200, 192_000]
        .map(rate_for)
        .to_vec();
    assert_eq!(
        picked,
        [32_000, 32_000, 32_000, 44_100, 48_000, 48_000, 48_000]
    );
}
