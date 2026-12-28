use super::*;

#[test]
fn gives_a_time_to_the_first_frame_of_its_packet() {
    let mut stamps = Stamps::default();
    stamps.note(0, Some(10));
    stamps.note(100, None);
    stamps.note(200, Some(20));
    assert_eq!(stamps.at(0), Some(10));
    assert_eq!(stamps.at(50), None);
    assert_eq!(stamps.at(250), Some(20));
}

#[test]
fn keeps_no_times_of_bytes_let_go_of_but_the_last() {
    let mut stamps = Stamps::default();
    // Sound no frame is found in: a byte is kept, and the rest let go of as it comes.
    for time in 0..100_000 {
        stamps.note(1, Some(time));
        stamps.drop(1);
    }
    assert!(stamps.held.len() <= 2, "{}", stamps.held.len());
    assert_eq!(stamps.at(0), Some(99_999), "the packet the kept byte is of");
}
