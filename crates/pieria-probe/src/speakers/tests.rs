use super::*;

#[test]
fn maps_each_codecs_7_1_to_eight_speakers() {
    use ac3::location as l;
    let ac3 = ac3::locations(7, true) | l::LRS_RRS;
    assert_eq!(from_ac3(ac3), L | C | R | LS | RS | LSR | RSR | LFE1);
    let dts = dts::speaker::C
        | dts::speaker::LR
        | dts::speaker::LS_RS
        | dts::speaker::LFE1
        | dts::speaker::LSR_RSR;
    assert_eq!(from_dts(dts), L | C | R | LS | RS | LSR | RSR | LFE1);
    assert_eq!(from_xiph(8).map(u32::count_ones), Some(8));
    for n in 1..=8 {
        assert_eq!(from_xiph(n).map(u32::count_ones), Some(n));
    }
    assert_eq!(from_xiph(9), None);
}
