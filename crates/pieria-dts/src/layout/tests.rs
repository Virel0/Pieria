use super::*;

#[test]
fn every_arrangement_in_order() {
    let five_one = Layout {
        amode: 9,
        lfe: true,
    };
    assert_eq!(five_one.channels(), 6);
    assert_eq!(
        five_one.locations().collect::<Vec<_>>(),
        [L, C, R, LS, RS, LFE]
    );
    // Coded as C, L, R, Ls, Rs, LFE.
    assert_eq!(five_one.slots().collect::<Vec<_>>(), [1, 0, 2, 3, 4, 5]);
    let three_one = Layout {
        amode: 7,
        lfe: false,
    };
    assert_eq!(three_one.locations().collect::<Vec<_>>(), [L, C, R, CS]);
    assert_eq!(three_one.slots().collect::<Vec<_>>(), [1, 0, 2, 3]);
    for amode in 0..10 {
        for lfe in [false, true] {
            let layout = Layout { amode, lfe };
            let mut slots: Vec<usize> = layout.slots().collect();
            slots.sort_unstable();
            assert_eq!(slots, (0..layout.channels()).collect::<Vec<_>>(), "{amode}");
            assert_eq!(layout.locations().count(), layout.channels());
        }
    }
    assert_eq!(
        Layout {
            amode: 0,
            lfe: false
        }
        .mask(),
        C
    );
}
