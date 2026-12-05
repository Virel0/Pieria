use super::*;

#[test]
fn every_mode_in_table_order() {
    let surround = Layout {
        acmod: 7,
        lfe: true,
    };
    assert_eq!(surround.channels(), 6);
    assert_eq!(
        surround.locations().collect::<Vec<_>>(),
        [L, C, R, LS, RS, LFE]
    );
    for acmod in 0..8 {
        for lfe in [false, true] {
            let layout = Layout { acmod, lfe };
            let places: Vec<u16> = layout.locations().collect();
            assert_eq!(places.len(), layout.channels());
            assert_eq!(places.iter().fold(0, |m, p| m | p), layout.mask());
        }
    }
    assert_eq!(
        Layout {
            acmod: 1,
            lfe: false
        }
        .locations()
        .collect::<Vec<_>>(),
        [C]
    );
    assert_eq!(
        Layout {
            acmod: 4,
            lfe: false
        }
        .locations()
        .collect::<Vec<_>>(),
        [L, R, CS]
    );
}
