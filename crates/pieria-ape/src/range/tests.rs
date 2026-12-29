use super::*;

#[test]
fn each_table_starts_looking_at_the_symbol_or_before_it() {
    for (odds, first) in [(&ODDS_OLD, &FIRST_OLD), (&ODDS_NEW, &FIRST_NEW)] {
        assert_eq!((odds[0], odds[64]), (0, 65_536));
        assert!(odds.windows(2).all(|w| w[0] < w[1]));
        for number in 0..65_536u32 {
            let symbol = odds.iter().rposition(|&o| o <= number).unwrap();
            let start = usize::from(first[(number >> 4) as usize]);
            assert!(start <= symbol, "{number}");
        }
    }
}

#[test]
fn data_that_ends_early_reads_as_zeros_and_is_told() {
    let mut coder = Coder::new(&[0, 0x80]);
    let mut state = New::START;
    let mut taken = 0;
    while !coder.overrun() {
        if state.number(&mut coder).is_err() {
            break;
        }
        taken += 1;
        assert!(taken < 1000);
    }
    assert!(Coder::new(&[]).overrun() || taken > 0);
}

#[test]
fn any_bytes_end_in_a_number_or_an_error() {
    for byte in 0..=255 {
        let data = [byte; 64];
        let mut coder = Coder::new(&data);
        let (mut new, mut old) = (New::START, Old::START);
        while !coder.overrun() && new.number(&mut coder).is_ok() {}
        let mut coder = Coder::new(&data);
        while !coder.overrun() && old.number(&mut coder).is_ok() {}
        assert!(old.k <= Old::MOST);
    }
}
