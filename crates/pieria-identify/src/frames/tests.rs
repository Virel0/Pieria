use super::*;

const TS: Units = Units::Transport { len: 188, sync: 0 };

fn packets(count: usize) -> Vec<u8> {
    let one = [&[0x47][..], &[0; 187]].concat();
    one.repeat(count)
}

/// The steps, units after one another as one: the start and end of each run.
fn steps(data: &[u8], units: Units) -> Vec<Step> {
    let mut out: Vec<Step> = Vec::new();
    walk(data, units, (0, u64::MAX), true, |step| {
        if let (Some(Step::Unit { end, .. }), Step::Unit { at, end: to }) = (out.last_mut(), step)
            && *end == at
        {
            *end = to;
        } else {
            out.push(step);
        }
    })
    .unwrap();
    out
}

#[test]
fn units_other_bytes_and_a_cut() {
    let junk = vec![0x47; 1];
    let more = [packets(3), vec![1; 50], junk, vec![2; 49], packets(4)].concat();
    let want = [
        Step::Unit { at: 0, end: 564 },
        Step::Lost { at: 564, end: 664 },
        Step::Unit { at: 664, end: 1416 },
    ];
    assert_eq!(steps(&more, TS), want);
    let cut = steps(&packets(3)[..500], TS);
    assert_eq!(cut, [Step::Unit { at: 0, end: 376 }, Step::Cut { at: 376 }]);
    let none = steps(&[9; 700], TS);
    assert_eq!(none, [Step::Lost { at: 0, end: 700 }]);
    assert_eq!(steps(&[], TS), []);
}

/// Longer than is read at once, so that units lie over the seam.
#[test]
fn the_window_moves_without_losing_a_unit() {
    let long = packets(3 * WINDOW / 188);
    let end = long.len() as u64;
    assert_eq!(steps(&long, TS), [Step::Unit { at: 0, end }]);
}

#[test]
fn every_kind_of_unit_covers_a_whole_file() {
    for (name, units) in [
        ("pieria-vorbis/tests/files/surround-q3.ogg", Units::Ogg),
        ("pieria-mp3/tests/files/mp2-48k-mono-48.mp2", Units::Mpeg),
    ] {
        let data = crate::testing::committed(name);
        let end = data.len() as u64;
        assert_eq!(steps(&data, units), [Step::Unit { at: 0, end }], "{name}");
    }
}
