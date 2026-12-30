use super::*;

/// Every turn, by its angle and whether it mirrors.
fn turns() -> impl Iterator<Item = (i32, bool, Turn)> {
    [0, 90, 180, -180, -90, 270]
        .into_iter()
        .flat_map(|r| [false, true].map(|m| (r, m, Turn::new(r, m).unwrap())))
}

/// `turn` of a plane of `N`-byte samples, `width` by `height`, with `pad` samples after each line.
fn plane<const N: usize>(turn: Turn, from: &[u8], [w, h]: [usize; 2], pad: usize) -> Vec<u8> {
    let mut lines = Vec::new();
    for line in from.chunks(w * N) {
        lines.extend_from_slice(line);
        lines.extend(std::iter::repeat_n(0xEE, pad * N));
    }
    let mut to = vec![0xDD; from.len()];
    turn.plane::<N>((&lines, w + pad), [w, h], &mut to);
    to
}

#[test]
fn turns_a_small_picture_each_way() {
    // abc
    // def
    let of = |rotation, mirrored| {
        let turn = Turn::new(rotation, mirrored).unwrap();
        String::from_utf8(plane::<1>(turn, b"abcdef", [3, 2], 1)).unwrap()
    };
    assert_eq!(of(0, false), "abcdef");
    // Counterclockwise: cf, be, ad.
    assert_eq!(of(90, false), "cfbead");
    assert_eq!(of(-90, false), "daebfc");
    assert_eq!(of(270, false), "daebfc");
    assert_eq!(of(180, false), "fedcba");
    // Top to bottom first: def, abc.
    assert_eq!(of(0, true), "defabc");
    assert_eq!(of(180, true), "cbafed");
    assert_eq!(of(90, true), "fcebda");
    assert_eq!(of(-90, true), "adbecf");
}

/// Each sample of `from` moved by itself, as the angles say.
fn one_by_one(rotation: i32, mirrored: bool, from: &[u32], [w, h]: [usize; 2]) -> Vec<u32> {
    let mut picture: Vec<Vec<u32>> = from.chunks(w).map(<[u32]>::to_vec).collect();
    assert_eq!(picture.len(), h);
    if mirrored {
        picture.reverse();
    }
    for _ in 0..rotation.rem_euclid(360) / 90 {
        let wide = picture[0].len();
        picture = (0..wide)
            .rev()
            .map(|x| picture.iter().map(|line| line[x]).collect())
            .collect();
    }
    picture.concat()
}

#[test]
fn every_size_and_sample_comes_out_as_moved_one_by_one() {
    for size @ [w, h] in [[1, 1], [16, 16], [17, 33], [48, 15], [5, 64], [100, 37]] {
        let from: Vec<u32> = (0..(w * h) as u32)
            .map(|n| n.wrapping_mul(0x9E37_79B9))
            .collect();
        for (rotation, mirrored, turn) in turns() {
            let want = one_by_one(rotation, mirrored, &from, size);
            let place = format!("{size:?} {rotation} {mirrored}");
            let bytes = |of: &[u32], n: usize| -> Vec<u8> {
                of.iter()
                    .flat_map(|v| v.to_le_bytes()[..n].to_vec())
                    .collect()
            };
            assert_eq!(
                plane::<1>(turn, &bytes(&from, 1), size, 3),
                bytes(&want, 1),
                "{place}"
            );
            assert_eq!(
                plane::<2>(turn, &bytes(&from, 2), size, 0),
                bytes(&want, 2),
                "{place}"
            );
            assert_eq!(
                plane::<4>(turn, &bytes(&from, 4), size, 5),
                bytes(&want, 4),
                "{place}"
            );
            // And back.
            let back = plane::<4>(turn.back(), &bytes(&want, 4), turn.sides(size), 0);
            assert_eq!(back, bytes(&from, 4), "{place}");
        }
    }
}

#[test]
fn a_rectangle_is_placed_where_its_samples_go() {
    let (within, at, size) = ([40u32, 24u32], [5, 3], [7, 4]);
    let mut from = vec![0u8; 40 * 24];
    for y in 3..7 {
        from[y * 40 + 5..y * 40 + 12].fill(1);
    }
    for (rotation, mirrored, turn) in turns() {
        let to = plane::<1>(turn, &from, [40, 24], 0);
        let [x, y] = turn.place(at, size, within);
        let ([w, h], [wide, _]) = (turn.sides(size), turn.sides(within));
        let first = to.iter().position(|&s| s == 1).unwrap() as i32;
        let last = to.iter().rposition(|&s| s == 1).unwrap() as i32;
        let wide = wide as i32;
        assert_eq!(
            [first % wide, first / wide],
            [x, y],
            "{rotation} {mirrored}"
        );
        let corner = [x + w as i32 - 1, y + h as i32 - 1];
        assert_eq!([last % wide, last / wide], corner, "{rotation} {mirrored}");
        assert_eq!(turn.back().place([x, y], [w, h], turn.sides(within)), at);
    }
    // One hanging over an edge stays as far over it.
    let half = Turn::new(180, false).unwrap();
    assert_eq!(half.place([-3, 20], [10, 10], [40, 24]), [33, -6]);
}

#[test]
fn takes_whole_quarter_turns_alone() {
    assert_eq!(Turn::new(89, false), Turn::new(90, false));
    assert_eq!(Turn::new(-179, true), Turn::new(180, true));
    for other in [1, 45, -30, 88, 91, i32::MIN, i32::MAX] {
        assert_eq!(Turn::new(other, false), None, "{other}");
    }
    let changes: Vec<bool> = turns().map(|(.., t)| t.changes()).collect();
    assert_eq!(changes.iter().filter(|c| !**c).count(), 1);
    assert!(!Turn::new(0, false).unwrap().changes());
}

#[test]
fn a_plane_cut_short_is_turned_as_far_as_it_goes() {
    for (.., turn) in turns() {
        let mut to = [9u8; 12];
        turn.plane::<1>((&[1, 2, 3, 4, 5], 4), [4, 3], &mut to);
        assert_eq!(to.iter().filter(|&&s| s != 9 && s != 0).count(), 4);
        turn.plane::<1>((&[], 0), [0, 0], &mut to);
        turn.plane::<1>((&[1; 12], 4), [4, 3], &mut to[..5]);
    }
}
