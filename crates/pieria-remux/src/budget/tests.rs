use super::*;

#[test]
fn takes_up_to_the_files_size_and_no_more() {
    let file = [0u8; 100];
    let mut budget = Budget::of(&file[..]);
    budget.take(60, 0).unwrap();
    budget.take(40, 60).unwrap();
    assert!(matches!(
        budget.take(1, 0),
        Err(Error::Invalid { at: 0, .. })
    ));
}
