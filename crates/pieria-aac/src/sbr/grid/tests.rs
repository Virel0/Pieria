use super::*;

fn grid(class: u8, start: u8, end: u8, from_start: usize, steps: &[u8], pointer: u8) -> Grid {
    let mut g = Grid {
        class,
        start,
        end,
        from_start,
        step_count: steps.len(),
        envelopes: steps.len() + 1,
        pointer,
        ..Grid::default()
    };
    g.steps[..steps.len()].copy_from_slice(steps);
    g
}

/// The borders the measured fits found (`aac-sbr-decode.md`, "The time grid").
#[test]
fn borders_of_each_class() {
    let fixed = Grid {
        envelopes: 4,
        ..Grid::default()
    };
    assert_eq!(
        Borders::new(&fixed).unwrap().envelopes(),
        [0, 8, 16, 24, 32]
    );
    // Class 1: from slot 0 to 32 + 2 * 1, steps back from the end.
    let b = Borders::new(&grid(1, 0, 1, 0, &[0, 2], 0)).unwrap();
    assert_eq!(b.envelopes(), [0, 18, 30, 34]);
    // Class 2: from 2 * 2 to 32, steps forward.
    let b = Borders::new(&grid(2, 2, 0, 2, &[1, 0], 0)).unwrap();
    assert_eq!(b.envelopes(), [4, 12, 16, 32]);
    // Class 3: one step forward from 2, one back from 36.
    let b = Borders::new(&grid(3, 1, 2, 1, &[0, 1], 0)).unwrap();
    assert_eq!(b.envelopes(), [2, 6, 28, 36]);
}

/// Borders that don't rise, pointers past the envelope count and one, and grids of no or too
/// many envelopes are refused.
#[test]
fn refused_grids() {
    assert_eq!(Borders::new(&Grid::default()), None);
    let mut many = grid(0, 0, 0, 0, &[], 0);
    many.envelopes = MAX_ENVELOPES + 3;
    assert_eq!(Borders::new(&many), None);
    for class in 0..4 {
        let mut none = grid(class, 0, 0, 0, &[], 0);
        none.envelopes = 0;
        assert_eq!(Borders::new(&none), None);
    }
    assert_eq!(Borders::new(&grid(3, 1, 1, 2, &[1, 1, 1, 1], 0)), None);
    assert_eq!(Borders::new(&grid(1, 0, 1, 0, &[0, 0, 0], 6)), None);
    assert!(Borders::new(&grid(1, 0, 1, 0, &[0, 0, 0], 5)).is_some());
}

/// The pointer's transient and middle noise border (`aac-sbr-decode.md`, "The pointer").
#[test]
fn pointer_marks() {
    // Classes 1 and 3: none for 0, else n + 1 - pointer; the middle at it, at most n - 1.
    assert_eq!(marks(1, 4, 0), Some((None, Some(3))));
    assert_eq!(marks(1, 4, 1), Some((Some(4), Some(3))));
    assert_eq!(marks(3, 4, 3), Some((Some(2), Some(2))));
    assert_eq!(marks(1, 4, 5), Some((Some(0), Some(0))));
    assert_eq!(marks(1, 4, 6), None);
    // Class 2: none for 0 and 1, else pointer - 1.
    assert_eq!(marks(2, 3, 0), Some((None, Some(1))));
    assert_eq!(marks(2, 3, 1), Some((None, Some(2))));
    assert_eq!(marks(2, 3, 2), Some((Some(1), Some(1))));
    assert_eq!(marks(2, 3, 4), Some((Some(3), Some(3))));
    // Class 0: no pointer; the middle at half the envelopes.
    assert_eq!(marks(0, 4, 0), Some((None, Some(2))));
    assert_eq!(marks(0, 1, 0), Some((None, None)));
}
