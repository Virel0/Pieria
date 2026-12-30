//! Pictures whose rows are shared among threads.

use super::*;

/// However many threads share a picture, it's the one a single thread makes: whole or a row at a
/// time, lent or not, its chroma in turns or apart, of 8 bits or 10.
#[test]
fn a_shared_picture_comes_out_the_same() {
    let limits = Limits::default();
    let sizes = [
        ([64, 48], [40, 30]),
        ([65, 47], [33, 23]),
        ([64, 64], [8, 8]),
        ([16, 16], [50, 41]),
        ([5, 5], [2, 1]),
    ];
    for (input, output) in sizes {
        for depth in [8, 10] {
            let settings = Settings {
                depth,
                ..settings(input, output)
            };
            let picture = noise(&settings, 9);
            let by_row = ByRow {
                picture: &picture,
                settings,
                asked: Default::default(),
            };
            let new = [Scaler::new, Scaler::deep];
            for scaler in new.map(|new| new(&settings, &limits).unwrap()) {
                let mut alone = scaler.clone();
                let mut one = Vec::new();
                alone.picture(&picture, &mut one).unwrap();
                for hands in [2, 3, 4, 7, 100] {
                    let mut scaler = scaler.clone();
                    scaler.set_hands(&settings, hands);
                    let mut out = vec![7; 3];
                    scaler.picture(&picture, &mut out).unwrap();
                    assert!(out == one, "{settings:?} in {hands}");
                    scaler.rows(&by_row, &mut out).unwrap();
                    assert!(out == one, "{settings:?} in {hands}");
                    if scaler.set_planes(true) {
                        scaler.rows(&by_row, &mut out).unwrap();
                        assert!(out == apart(output, &one), "{settings:?} in {hands}");
                    }
                }
            }
        }
    }
}

/// Small pictures stay on the thread that asks for them; large ones take what they're worth.
#[test]
fn a_picture_is_shared_by_its_size() {
    let limits = Limits::default();
    let hands = |input, output, threads| {
        let settings = settings(input, output);
        let scaler = Scaler::threaded(&settings, Threads::new(threads), &limits).unwrap();
        let deep = Scaler::deep_threaded(&settings, Threads::new(threads), &limits).unwrap();
        assert_eq!(scaler.hands.len(), deep.hands.len());
        scaler.hands.len()
    };
    assert_eq!(hands([720, 576], [640, 480], 4), 1);
    assert_eq!(hands([1920, 1080], [320, 180], 4), 4);
    assert_eq!(hands([1280, 720], [320, 180], 4), 1);
    assert_eq!(hands([1280, 720], [1024, 576], 4), 2);
    assert_eq!(hands([3840, 2160], [1280, 720], 2), 2);
    assert_eq!(hands([3840, 2160], [1280, 720], 1), 1);
}
