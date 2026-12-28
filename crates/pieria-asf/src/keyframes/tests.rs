use super::*;

#[test]
fn times_past_the_last_go_on_at_its_pace() {
    let times = [0, 40, 80];
    assert_eq!(time_of(&times, 1), Some(40));
    assert_eq!(time_of(&times, 3), Some(120));
    assert_eq!(time_of(&times, 5), Some(200));
    assert_eq!(time_of(&[7], 2), Some(7));
    assert_eq!(time_of(&[], 0), None);
}
