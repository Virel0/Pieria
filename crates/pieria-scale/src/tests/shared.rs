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

/// A picture some of whose rows are lent and the others made, each of those once and in order.
struct Made<'p> {
    picture: &'p [u8],
    size: [usize; 2],
    /// The reach of luma's rows this part was given.
    reach: std::ops::Range<usize>,
    last: [Option<usize>; 3],
}

impl<'p> Made<'p> {
    fn row(&self, plane: usize, y: usize) -> &'p [u8] {
        let [w, h] = self.size;
        let (wide, high) = (w.div_ceil(2), h.div_ceil(2));
        match plane {
            0 => &self.picture[y * w..][..w],
            _ => &self.picture[w * h + (plane - 1) * wide * high + y * wide..][..wide],
        }
    }
}

impl<'p> Making<'p> for Made<'p> {
    fn lent(&self, plane: usize, y: usize) -> Option<&'p [u8]> {
        assert!(plane > 0 || self.reach.contains(&y));
        y.is_multiple_of(2).then(|| self.row(plane, y))
    }

    fn make(&mut self, plane: usize, y: usize, out: &mut [u8]) {
        assert!(y % 2 == 1 && self.last[plane].is_none_or(|last| last < y));
        self.last[plane] = Some(y);
        out.copy_from_slice(self.row(plane, y));
    }
}

/// A picture whose rows are made as they are asked for comes out as one that is there.
#[test]
fn a_picture_made_a_row_at_a_time_comes_out_the_same() {
    let limits = Limits::default();
    let sizes = [
        ([64, 48], [40, 30]),
        ([65, 47], [33, 23]),
        ([64, 64], [8, 8]),
        ([16, 16], [50, 41]),
        ([64, 48], [30, 48]),
        ([5, 5], [2, 1]),
    ];
    for (input, output) in sizes {
        let settings = settings(input, output);
        let picture = noise(&settings, 9);
        let planar = apart(input, &picture);
        let scaler = Scaler::new(&settings, &limits).unwrap();
        for hands in [1, 2, 3, 7] {
            let mut scaler = scaler.clone();
            scaler.set_hands(&settings, hands);
            for planes in [false, true] {
                scaler.set_planes(planes);
                let parts = scaler.parts().unwrap();
                let parts: Vec<_> = parts
                    .into_iter()
                    .map(|reach| Made {
                        picture: &planar,
                        size: input.map(|side| side as usize),
                        reach,
                        last: [None; 3],
                    })
                    .collect();
                let (mut want, mut out) = (Vec::new(), vec![7; 3]);
                scaler.picture(&picture, &mut want).unwrap();
                scaler.made(parts, &mut out).unwrap();
                assert!(out == want, "{settings:?} in {hands}");
                let none: Vec<Made<'_>> = Vec::new();
                assert!(scaler.made(none, &mut out).is_err());
            }
        }
        // Not where samples have more bits, or colours change.
        assert!(Scaler::deep(&settings, &limits).unwrap().parts().is_none());
        let deep = Settings {
            depth: 10,
            ..settings
        };
        assert!(Scaler::new(&deep, &limits).unwrap().parts().is_none());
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
