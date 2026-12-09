use super::*;

fn short(frame_num: u16) -> ReferenceInfo {
    ReferenceInfo {
        frame_num,
        order: [0, 0],
        long_term: false,
        non_existing: false,
    }
}

#[test]
fn numbers_references_so_their_order_survives_frame_num_wrapping() {
    // MaxFrameNum 16, the picture's frame_num 1: frames 0, 15 and 14 have FrameNumWrap 0, -1
    // and -2, so their numbers fall in that order.
    let numbers: Vec<u16> = [0, 15, 14]
        .map(|f| std_frame_num(&short(f), 1, 16))
        .to_vec();
    assert_eq!(numbers, [16, 15, 14]);
    // Wrapping each as 8.2.4.1 does gives its FrameNumWrap again.
    let wrap = |n: u16| i32::from(n) - if n > 1 { 16 } else { 0 };
    assert_eq!(
        numbers.iter().map(|&n| wrap(n)).collect::<Vec<_>>(),
        [0, -1, -2]
    );
    // Long-term references keep their index; numbers that wouldn't fit stay as they are.
    let long = ReferenceInfo {
        long_term: true,
        ..short(3)
    };
    assert_eq!(std_frame_num(&long, 9, 16), 3);
    assert_eq!(std_frame_num(&short(5), 9, 65_536), 5);
    assert_eq!(std_frame_num(&short(9), 9, 32_768), 32_777);
}
