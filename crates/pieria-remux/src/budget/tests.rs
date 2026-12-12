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

#[test]
fn takes_no_more_frames_than_the_file_has_bytes() {
    let file = [0u8; 3];
    let mut budget = Budget::of(&file[..]);
    for _ in 0..3 {
        budget.take(0, 0).unwrap();
    }
    assert!(matches!(
        budget.take(0, 7),
        Err(Error::Invalid { at: 7, .. })
    ));
}
