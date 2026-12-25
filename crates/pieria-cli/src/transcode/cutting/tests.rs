use super::*;

const S: i64 = 1_000_000_000;
const SD: ([u32; 2], u8) = ([720, 576], 8);

fn cutting(clocked: bool) -> Cutting {
    Cutting::new(Cuts::new(vec![0, 6 * S, 12 * S, 18 * S], 0), clocked)
}

#[test]
fn a_picture_of_another_size_or_depth_is_refused_with_status_4() {
    for other in [([1920, 1080], 8), ([720, 576], 10)] {
        let mut cutting = cutting(false);
        assert_eq!(cutting.place(0, SD).unwrap(), Some(0));
        assert_eq!(cutting.place(6 * S, SD).unwrap(), Some(1));
        assert!(cutting.refused().is_none());
        cutting.place(7 * S, other).unwrap_err();
        let refused = cutting.refused().unwrap();
        assert_eq!(refused.code, 4);
        assert!(refused.message.contains("changes"), "{}", refused.message);
    }
}

#[test]
fn a_picture_left_out_may_be_of_another_size() {
    let mut cutting = Cutting::new(Cuts::new(vec![0, 6 * S], 1), true);
    assert_eq!(cutting.place(5 * S, ([704, 576], 8)).unwrap(), None);
    assert_eq!(cutting.place(6 * S, SD).unwrap(), Some(1));
}

#[test]
fn a_transport_streams_clock_past_a_whole_segment_is_refused_with_status_4() {
    let mut cutting = cutting(true);
    assert_eq!(cutting.place(S, SD).unwrap(), Some(0));
    cutting.place(13 * S, SD).unwrap_err();
    assert_eq!(cutting.refused().unwrap().code, 4);
    // Into the next segment is no more than a gap.
    let mut cutting = self::cutting(true);
    assert_eq!(cutting.place(S, SD).unwrap(), Some(0));
    assert_eq!(cutting.place(11 * S, SD).unwrap(), Some(1));
}

#[test]
fn an_indexed_files_empty_segment_is_left_to_the_encoding_thread() {
    let mut cutting = cutting(false);
    assert_eq!(cutting.place(S, SD).unwrap(), Some(0));
    assert_eq!(cutting.place(13 * S, SD).unwrap(), Some(2));
}

#[test]
fn a_picture_of_another_size_or_shape_in_the_source_is_refused_with_status_4() {
    let hd = ([1280, 720], [1, 1]);
    // All scaled to the same size.
    for other in [([720, 576], [16, 15]), ([1280, 720], [4, 3])] {
        let mut cutting = Cutting::new(Cuts::new(vec![6 * S, 12 * S], 0), true);
        // Left out, so it may be of any.
        cutting.next_from(Some(other));
        assert_eq!(cutting.place(5 * S, SD).unwrap(), None);
        cutting.next_from(Some(hd));
        assert_eq!(cutting.place(6 * S, SD).unwrap(), Some(0));
        // One whose headers don't read.
        cutting.next_from(None);
        assert_eq!(cutting.place(7 * S, SD).unwrap(), Some(0));
        cutting.next_from(Some(other));
        cutting.place(8 * S, SD).unwrap_err();
        assert_eq!(cutting.refused().unwrap().code, 4);
    }
}
