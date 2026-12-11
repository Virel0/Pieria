use super::*;

fn area(layer: i64, up: bool, top: f32) -> Area {
    Area {
        layer,
        up,
        left: 0.0,
        right: 100.0,
        top,
        bottom: top + 20.0,
    }
}

#[test]
fn moves_bottom_text_up_and_top_text_down() {
    let mut places = Places::default();
    let bottom = area(0, true, 300.0);
    let top = area(0, false, 10.0);
    let moves = places.place(&[(0, bottom), (1, bottom), (2, top), (3, top), (4, bottom)]);
    assert_eq!(moves, [0.0, -20.0, 0.0, 20.0, -40.0]);
}

#[test]
fn keeps_places_while_events_show() {
    let mut places = Places::default();
    let bottom = area(0, true, 300.0);
    assert_eq!(places.place(&[(0, bottom), (1, bottom)]), [0.0, -20.0]);
    // The first ends: the second stays where it was, and a new one takes the free place.
    assert_eq!(places.place(&[(1, bottom), (2, bottom)]), [-20.0, 0.0]);
    // Once gone, an event is placed afresh.
    assert_eq!(places.place(&[(2, bottom)]), [0.0]);
    assert_eq!(places.place(&[(1, bottom), (2, bottom)]), [-20.0, 0.0]);
}

#[test]
fn leaves_other_layers_and_apart_events_alone() {
    let mut places = Places::default();
    let mut beside = area(0, true, 300.0);
    beside.left = 200.0;
    beside.right = 300.0;
    let moves = places.place(&[
        (0, area(0, true, 300.0)),
        (1, area(1, true, 300.0)),
        (2, beside),
    ]);
    assert_eq!(moves, [0.0, 0.0, 0.0]);
}

#[test]
fn fits_into_gaps_between_boxes() {
    let mut places = Places::default();
    let at = |top: f32, height: f32| Area {
        bottom: top + height,
        ..area(0, true, top)
    };
    let moves = places.place(&[
        (0, at(300.0, 20.0)),
        (1, at(260.0, 20.0)),
        (2, at(300.0, 20.0)),
        (3, at(300.0, 30.0)),
    ]);
    assert_eq!(
        moves,
        [0.0, 0.0, -20.0, -70.0],
        "into the gap, then above all three"
    );
}

#[test]
fn places_thousands_of_events_looking_at_each_box_once() {
    let mut places = Places::default();
    let events: Vec<(usize, Area)> = (0..crate::MAX_SHOWN)
        .map(|i| (i, area(0, i % 2 == 0, 300.0)))
        .collect();
    crate::work::take();
    let moves = places.place(&events);
    // Each event looks at the boxes placed before it once; trying every box again after each
    // move looked at them over and over.
    let n = events.len() as u64;
    let compared = crate::work::take().compared;
    assert!(compared <= n * (n - 1) / 2, "{compared}");
    assert_eq!(moves[2], -20.0);
    assert_eq!(moves[3], 40.0, "below the first, and the second moved down");
}
