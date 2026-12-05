//! The bytes here are built by hand, with the fields `docs/observations/truehd-atmos.md`
//! describes; the files observed aren't copied.

use super::*;

/// An access unit of `len` bytes whose header gives that length, starting a major sync with
/// the two Atmos fields as asked, the rest zeros.
fn unit_with_sync(len: usize, flag10: bool, flag25: bool) -> Vec<u8> {
    let words = u16::try_from(len / 2).unwrap();
    let mut u = vec![(words >> 8) as u8, words as u8, 0, 0];
    u.extend_from_slice(&MAJOR_SYNC);
    u.extend_from_slice(&[0, 0, 0, 0, 0xB7, 0x52, if flag10 { 0x10 } else { 0 }]);
    u.resize(4 + 25, 0);
    u.push(u8::from(flag25));
    u.resize(len, 0);
    u
}

fn plain_unit(len: usize) -> Vec<u8> {
    let words = u16::try_from(len / 2).unwrap();
    let mut u = vec![0xA0 | (words >> 8) as u8, words as u8];
    u.resize(len, 0);
    u
}

#[test]
fn walks_access_units_by_their_lengths() {
    let data = [
        unit_with_sync(64, false, false),
        plain_unit(10),
        plain_unit(4),
    ]
    .concat();
    let sizes: Vec<_> = access_units(&data).map(|u| u.unwrap().len()).collect();
    assert_eq!(sizes, [64, 10, 4]);
    let short = [plain_unit(10), vec![0x00, 0x01]].concat();
    let last = access_units(&short).last().unwrap();
    assert!(last.is_err(), "a 2-byte unit is shorter than its header");
    let past = [plain_unit(10), vec![0x00, 0x08, 0, 0]].concat();
    assert!(
        access_units(&past).any(|u| u.is_err()),
        "16 bytes claimed, 4 there"
    );
}

#[test]
fn reads_atmos_when_both_fields_agree() {
    let atmos = |a, b| {
        find_major_sync(&unit_with_sync(64, a, b))
            .unwrap()
            .unwrap()
            .atmos
    };
    assert_eq!(atmos(true, true), Some(true));
    assert_eq!(atmos(false, false), Some(false));
    assert_eq!(atmos(true, false), None);
    assert_eq!(atmos(false, true), None);
}

#[test]
fn finds_a_major_sync_after_other_units() {
    let data = [plain_unit(12), unit_with_sync(64, true, true)].concat();
    assert_eq!(find_major_sync(&data).unwrap().unwrap().atmos, Some(true));
    assert_eq!(find_major_sync(&plain_unit(12)).unwrap(), None);
}

#[test]
fn refuses_forms_not_observed() {
    let mut u = unit_with_sync(64, true, true);
    u[12] = 0;
    assert!(matches!(
        find_major_sync(&u),
        Err(Error::Unsupported { .. })
    ));
    assert!(parse_major_sync(&MAJOR_SYNC).is_err(), "cut short");
    assert!(parse_major_sync(&[0; 26]).is_err(), "no sync word");
}
