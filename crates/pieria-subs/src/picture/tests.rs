use super::*;

fn rect(x: u32, y: u32, width: u32, pixels: &[u8]) -> Rect {
    Rect {
        x,
        y,
        width,
        height: u32::try_from(pixels.len()).unwrap() / width,
        pixels: pixels.to_vec(),
        palette: vec![[10, 20, 30, 255], [40, 50, 60, 128]],
        forced: false,
    }
}

#[test]
fn gives_a_rectangles_colours_and_leaves_unknown_indices_clear() {
    assert_eq!(
        rect(0, 0, 3, &[1, 0, 7]).rgba(),
        [40, 50, 60, 128, 10, 20, 30, 255, 0, 0, 0, 0]
    );
}

#[test]
fn draws_rectangles_on_the_frame_and_cuts_what_falls_outside() {
    let picture = Picture {
        start_ns: 0,
        end_ns: None,
        width: 3,
        height: 2,
        rects: vec![rect(1, 1, 3, &[0, 1, 0, 1, 1, 1]), rect(0, 0, 1, &[1])],
    };
    let frame = picture.frame(&Limits::default()).unwrap();
    let a = [10, 20, 30, 255];
    let b = [40, 50, 60, 128];
    let clear = [0; 4];
    let expected: Vec<u8> = [b, clear, clear, clear, a, b].concat();
    assert_eq!(frame, expected);
    let tight = Limits {
        max_allocation: 23,
        ..Limits::default()
    };
    assert!(picture.frame(&tight).is_err());
}

#[test]
fn ends_pictures_when_the_next_starts() {
    let at = |start_ns, end_ns| Picture {
        start_ns,
        end_ns,
        width: 1,
        height: 1,
        rects: Vec::new(),
    };
    let mut pictures = vec![
        at(0, None),
        at(10, Some(15)),
        at(20, Some(40)),
        at(30, None),
    ];
    end_at_next(&mut pictures);
    let ends: Vec<Option<i64>> = pictures.iter().map(|p| p.end_ns).collect();
    assert_eq!(ends, [Some(10), Some(15), Some(30), None]);
}
