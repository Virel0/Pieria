use super::Source;
use crate::frame::TileRect;

#[test]
fn parts_repeat_the_last_row_and_column_past_the_picture() {
    // 70 × 66 luma samples, 35 × 33 chroma: each sample says where it lies.
    let plane = |w: usize, h: usize| -> Vec<u16> {
        (0..w * h).map(|i| (i % w + 100 * (i / w)) as u16).collect()
    };
    let (y, u) = (plane(70, 66), plane(35, 33));
    let source = Source {
        planes: [(&y, 70), (&u, 35), (&u, 35)],
        sizes: [(70, 66), (35, 33), (35, 33)],
        max: 6569,
    };
    let part = source.superblock(16, 16);
    let row = source.row(
        TileRect {
            row_start: 0,
            row_end: 18,
            col_start: 0,
            col_end: 18,
        },
        16,
    );
    for (plane, (w, h)) in source.sizes.into_iter().enumerate() {
        let n = 64 >> plane.min(1);
        for r in n..2 * n {
            for c in n..2 * n {
                let expected = (c.min(w - 1) + 100 * r.min(h - 1)) as i32;
                assert_eq!(part[plane].at(c, r), expected, "plane {plane} at {c}, {r}");
                assert_eq!(row[plane].at(c, r), expected, "plane {plane} at {c}, {r}");
            }
            assert_eq!(row[plane].at(0, r), 100 * r.min(h - 1) as i32);
        }
    }
    let luma = source.luma(16, 16);
    assert_eq!(luma.row(64, 65, 64), part[0].row(64, 65, 64));
    // The largest sample is the last one, 69 + 100 * 65.
    assert!(source.holds(&part));
    let lower = Source {
        max: 6568,
        ..source
    };
    assert!(!lower.holds(&part));
    assert!(lower.holds(&source.superblock(0, 0)));
}
