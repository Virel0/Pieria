use super::*;
use crate::transcode::units::Sample;

/// Pictures shown at `times`, in coding order.
fn pictures(times: &[i64]) -> Vec<Picture> {
    let one = |&ns: &i64| Picture {
        ns,
        sample: Sample {
            data: Vec::new(),
            keyframe: false,
        },
    };
    times.iter().map(one).collect()
}

#[test]
fn pictures_in_the_order_shown_are_decoded_then() {
    let times = [3, 4, 9];
    assert_eq!(delay(0, 40), 0);
    assert_eq!(decoded(&pictures(&times), 0), times);
    assert!(decoded(&[], 20).is_empty());
}

#[test]
fn each_is_decoded_as_many_pictures_sooner_as_a_decoder_holds_back() {
    let pictures = pictures(&[100, 140, 120, 110, 130, 180, 160, 150, 170]);
    let shown = self::shown(&pictures);
    assert_eq!(shown, [100, 110, 120, 130, 140, 150, 160, 170, 180]);
    let sooner: Vec<i64> = shown.iter().map(|ns| ns - 20).collect();
    assert_eq!(decoded(&pictures, 20), sooner);
    // Two pictures of 40 ms, and a millisecond for rounding.
    assert_eq!(delay(2, 40_000_000), 81_000_000);
}

#[test]
fn without_room_before_the_first_the_rest_share_the_time_until_the_next_is_shown() {
    let pictures = pictures(&[0, 120, 60, 30, 90]);
    assert_eq!(decoded(&pictures, 0), [0, 10, 20, 30, 90]);
}

/// Pictures in the order the processor's encoder codes them, shown at `times`: after the first, the
/// last of each four, the middle one, then the others.
fn coded(times: &[i64]) -> Vec<Picture> {
    let (first, rest) = times.split_first().unwrap();
    let mut order = vec![*first];
    for four in rest.chunks(4) {
        order.extend([3, 1, 0, 2].iter().filter_map(|&at| four.get(at)));
    }
    pictures(&order)
}

#[test]
fn uneven_pictures_are_decoded_in_turn_whatever_segment_a_run_starts_with() {
    // 30 a second, 5 from the second segment on, then 60, and one alone; also as Matroska rounds.
    for rounded in [1, 1_000_000] {
        let mut times = Vec::new();
        let mut now = 0i64;
        for (count, last) in [
            (33, 33_333_333),
            (17, 200_000_000),
            (29, 16_666_667),
            (1, 5),
        ] {
            let segment = (0..count).map(|n| (now + n * last) / rounded * rounded);
            times.push(segment.collect::<Vec<i64>>());
            now += count * last;
        }
        for delay in [0, delay(2, 33_333_333), delay(2, 16_666_667), 500_000_000] {
            let mut last = i64::MIN;
            for times in &times {
                let pictures = coded(times);
                let decoded = decoded(&pictures, delay);
                assert_eq!(decoded.len(), times.len());
                // A segment starts where its first picture says, and ends before the next does.
                assert_eq!(decoded[0], times[0] - delay);
                for (picture, &at) in pictures.iter().zip(&decoded) {
                    assert!(at > last, "{at} after {last}");
                    assert!(at <= picture.ns);
                    last = at;
                }
            }
        }
    }
}
