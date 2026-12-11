use pieria_core::{Error, Limits};

use super::{Picture, compose, luma_at_chroma, to_hdr10};
use crate::testing::{
    BT2020_LMS, DENOM, dm, frame, identity, mmr, picture, plain_dm, poly, sequence,
};
use crate::{Composer, Conversion, pq_inverse};

const KR: f64 = 0.2627;
const KB: f64 = 0.0593;

#[test]
fn luma_downsampling_follows_ccm() {
    // 4 x 4 samples of 4x + 16y.
    let luma: Vec<u16> = (0..16).map(|k| 4 * (k % 4) + 16 * (k / 4)).collect();
    // Chroma (0, 0): row 0 is (0 + 0 + 4 + 2) >> 2 = 1, the left edge repeated; row 1 is
    // (16 + 32 + 20 + 2) >> 2 = 17; their mean is (1 + 17 + 1) >> 1 = 9.
    assert_eq!(luma_at_chroma(&luma, [4, 4], [0, 0]), 9);
    // Chroma (1, 0): (4 + 16 + 12 + 2) >> 2 = 8 and (20 + 48 + 28 + 2) >> 2 = 24, so 16.
    assert_eq!(luma_at_chroma(&luma, [4, 4], [1, 0]), 16);
    // Chroma (1, 1): rows 2 and 3, (36 + 80 + 44 + 2) >> 2 = 40 and 56, so 48.
    assert_eq!(luma_at_chroma(&luma, [4, 4], [1, 1]), 48);
    // A 3 x 3 picture's last chroma column and row reach past the edge, which repeats.
    let small: Vec<u16> = (0..9).map(|k| 100 * k).collect();
    // Chroma (1, 1) reads row 2 and row 3, which repeats row 2: (700 + 1600 + 800 + 2) >> 2 is
    // 775, with column 3 repeating column 2.
    assert_eq!(luma_at_chroma(&small, [3, 3], [1, 1]), 775);
    assert_eq!(luma_at_chroma(&[777], [1, 1], [0, 0]), 777);
    assert_eq!(luma_at_chroma(&[1023; 6], [3, 2], [1, 0]), 1023);
}

#[test]
fn composing_maps_each_plane() {
    let c = Composer::new(&sequence(10, 12, DENOM), &identity()).unwrap();
    let bl = picture([5, 3], |p, x, y| (100 * p as u32 + 37 * x + 11 * y) as u16);
    let ipt = compose(&c, &bl, &Limits::default()).unwrap();
    assert_eq!(ipt.size, [5, 3]);
    for (got, sent) in ipt.planes.iter().zip(&bl.planes) {
        assert_eq!(got.len(), sent.len());
        assert!(got.iter().zip(sent).all(|(g, s)| *g == 4 * s));
    }
}

#[test]
fn regression_reads_the_downsampled_luma() {
    let only_s0 = [[1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0]];
    let f = frame(
        [vec![0, 1023], vec![0, 1023], vec![0, 1023]],
        [
            vec![poly(&[0.0, 1.0])],
            vec![mmr(0.0, &only_s0)],
            vec![mmr(0.5, &[[0.0; 7]])],
        ],
    );
    let c = Composer::new(&sequence(10, 12, DENOM), &f).unwrap();
    let bl = picture([6, 4], |p, x, y| {
        if p == 0 {
            (90 * x + 41 * y) as u16
        } else {
            512
        }
    });
    let ipt = compose(&c, &bl, &Limits::default()).unwrap();
    for j in 0..2 {
        for i in 0..3 {
            let s0 = luma_at_chroma(&bl.planes[0], bl.size, [i, j]);
            assert_eq!(ipt.planes[1][(3 * j + i) as usize], 4 * s0);
            assert_eq!(ipt.planes[2][(3 * j + i) as usize], 2048);
        }
    }
}

/// HDR10's 10-bit narrow-range codes for PQ R'G'B'.
fn hdr10_codes(rgb: [f64; 3]) -> [f64; 3] {
    let [r, g, b] = rgb;
    let y = KR * r + (1.0 - KR - KB) * g + KB * b;
    [
        876.0 * y + 64.0,
        896.0 * (b - y) / (2.0 * (1.0 - KB)) + 512.0,
        896.0 * (r - y) / (2.0 * (1.0 - KR)) + 512.0,
    ]
}

fn solve(m: [[f64; 3]; 3], v: [f64; 3]) -> [f64; 3] {
    let det = |m: [[f64; 3]; 3]| {
        m[0][0] * (m[1][1] * m[2][2] - m[1][2] * m[2][1])
            - m[0][1] * (m[1][0] * m[2][2] - m[1][2] * m[2][0])
            + m[0][2] * (m[1][0] * m[2][1] - m[1][1] * m[2][0])
    };
    let d = det(m);
    [0, 1, 2].map(|k| {
        let mut mk = m;
        for row in 0..3 {
            mk[row][k] = v[row];
        }
        det(mk) / d
    })
}

/// Colours coded as profile 5 codes them, in the test's own floats (BT.2020 linear RGB to LMS,
/// cross-talk, PQ, then an opponent matrix), and turned back into HDR10: within 1.5 codes of the
/// colour's own HDR10 codes, as rounding I, P and T to 12-bit codes moves a saturated colour by
/// up to about that. The RPU's LMS matrix undoes the cross-talk; the opponent matrix
/// is made up. What is checked is the chain.
#[test]
fn ipt_pq_c2_comes_back_as_its_bt2020_colour() {
    let k0 = [0, 1, 2].map(|r| [0, 1, 2].map(|k| f64::from(BT2020_LMS[3 * r + k]) / 16384.0));
    // US 9,936,199 B2's cross-talk with c = 0.02, and its inverse at 1/16384 for the RPU.
    let c: f64 = 0.02;
    let a = 1.0 - 3.0 * c;
    let undo = [0, 1, 2].map(|r| [0, 1, 2].map(|k| (if r == k { 1.0 } else { 0.0 } - c) / a));
    let lms: [i16; 9] =
        [0, 1, 2, 3, 4, 5, 6, 7, 8].map(|k| (undo[k / 3][k % 3] * 16384.0).round() as i16);
    let undo_q = [0, 1, 2].map(|r| [0, 1, 2].map(|k| f64::from(lms[3 * r + k]) / 16384.0));
    let ycc: [i16; 9] = [8192, 819, 1638, 8192, -819, 819, 8192, 205, -4915];
    let d = dm(ycc, [0, 1 << 27, 1 << 27], lms);
    let conversion = Conversion::new(&d, 12).unwrap();
    let ycc_m = [0, 1, 2].map(|r| [0, 1, 2].map(|k| f64::from(ycc[3 * r + k]) / 8192.0));
    let colours = [
        [0.0, 0.0, 0.0],
        [0.01, 0.01, 0.01],
        [0.1, 0.1, 0.1],
        [0.02, 0.005, 0.001],
        [0.001, 0.03, 0.004],
        [0.0005, 0.002, 0.05],
        [0.4, 0.3, 0.2],
    ];
    for rgb in colours {
        let lms_l = k0.map(|row| (0..3).map(|k| row[k] * rgb[k]).sum::<f64>());
        let crossed = solve(undo_q, lms_l);
        let ipt = solve(ycc_m, crossed.map(pq_inverse));
        let codes = [
            ipt[0] * 4095.0,
            ipt[1] * 4095.0 + 2048.0,
            ipt[2] * 4095.0 + 2048.0,
        ];
        let codes = codes.map(|v| v.round().clamp(0.0, 4095.0) as u16);
        let pic = picture([4, 2], |p, _, _| codes[p]);
        let out = to_hdr10(&conversion, &pic, &Limits::default()).unwrap();
        let want = hdr10_codes(rgb.map(pq_inverse));
        for (p, w) in want.iter().enumerate() {
            for got in &out.planes[p] {
                assert!(
                    (f64::from(*got) - w).abs() <= 1.5,
                    "{rgb:?} plane {p}: {got} against {w}"
                );
            }
        }
    }
}

#[test]
fn luma_takes_chroma_interpolated_at_its_place() {
    let conversion = Conversion::new(&plain_dm(), 12).unwrap();
    // P changes across, T down; I is flat.
    let pic = picture([5, 4], |p, x, y| match p {
        0 => 2000,
        1 => (1000 + 400 * x) as u16,
        _ => (1500 + 300 * y) as u16,
    });
    let out = to_hdr10(&conversion, &pic, &Limits::default()).unwrap();
    // Chroma columns sit on even luma columns, so P is linear across: 1000 + 200 x.
    let p_at = |x: u32| 1000.0 + 200.0 * f64::from(x);
    // Chroma rows sit half way between luma rows 2j and 2j + 1, so luma row 1 is 3/4 of row 0's
    // chroma and 1/4 of row 1's; row 0 is above the first chroma row, which repeats.
    let t_at = |y: u32| match y {
        0 => 1500.0,
        3 => 1800.0,
        y => 1500.0 + 300.0 * (f64::from(y) - 0.5) / 2.0,
    };
    for y in 0..4 {
        for x in 0..5 {
            let e = conversion.ycbcr([2000.0, p_at(x), t_at(y)]);
            let want = (876.0 * e[0] + 64.0 + 0.5).floor();
            assert_eq!(
                f64::from(out.planes[0][(5 * y + x) as usize]),
                want,
                "({x}, {y})"
            );
        }
    }
}

#[test]
fn chroma_takes_downsampled_luma() {
    let conversion = Conversion::new(&plain_dm(), 12).unwrap();
    let pic = picture([4, 2], |p, x, y| {
        if p == 0 {
            (500 + 700 * x + 90 * y) as u16
        } else {
            2048
        }
    });
    let out = to_hdr10(&conversion, &pic, &Limits::default()).unwrap();
    for i in 0..2 {
        let iv = luma_at_chroma(&pic.planes[0], pic.size, [i, 0]);
        let e = conversion.ycbcr([f64::from(iv), 2048.0, 2048.0]);
        let want = [e[1], e[2]].map(|c| (896.0 * c + 512.0 + 0.5).floor());
        let got = [out.planes[1][i as usize], out.planes[2][i as usize]].map(f64::from);
        assert_eq!(got, want);
    }
}

#[test]
fn pictures_must_match_their_size_and_the_limits() {
    let c = Composer::new(&sequence(10, 12, DENOM), &identity()).unwrap();
    let conversion = Conversion::new(&plain_dm(), 12).unwrap();
    let limits = Limits::default();
    let mut bad = picture([4, 4], |_, _, _| 0);
    bad.planes[2].pop();
    assert!(matches!(
        compose(&c, &bad, &limits),
        Err(Error::Invalid { .. })
    ));
    assert!(matches!(
        to_hdr10(&conversion, &bad, &limits),
        Err(Error::Invalid { .. })
    ));
    let empty = Picture {
        size: [0, 4],
        planes: [vec![], vec![], vec![]],
    };
    assert!(matches!(
        compose(&c, &empty, &limits),
        Err(Error::Invalid { .. })
    ));
    let tight = Limits {
        max_elements: 15,
        ..Limits::default()
    };
    let pic = picture([4, 4], |_, _, _| 0);
    assert!(matches!(
        compose(&c, &pic, &tight),
        Err(Error::TooLarge { .. })
    ));
    assert!(matches!(
        to_hdr10(&conversion, &pic, &tight),
        Err(Error::TooLarge { .. })
    ));
    let one = picture([1, 1], |_, _, _| 1023);
    let ipt = compose(&c, &one, &limits).unwrap();
    assert_eq!(ipt.planes, [vec![4092], vec![4092], vec![4092]]);
    let hdr = to_hdr10(&conversion, &ipt, &limits).unwrap();
    assert_eq!(hdr.planes.map(|p| p.len()), [1, 1, 1]);
}

#[test]
fn luma_downsampling_takes_any_place() {
    let small: Vec<u16> = (0..9).map(|k| 100 * k).collect();
    // Far past both edges: the bottom-right sample, repeated.
    assert_eq!(luma_at_chroma(&small, [3, 3], [u32::MAX, u32::MAX]), 800);
    assert_eq!(luma_at_chroma(&small, [3, 3], [u32::MAX, 0]), 350);
    assert_eq!(
        luma_at_chroma(&small, [u32::MAX, u32::MAX], [u32::MAX, u32::MAX]),
        0
    );
}

/// Samples past the base layer's depth are clamped to its largest value before regression's
/// downsampling, not after: a 4000 beside 0s counts as 1023.
#[test]
fn regression_clamps_luma_before_downsampling_it() {
    let only_s0 = [[1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0]];
    let f = frame(
        [vec![0, 1023], vec![0, 1023], vec![0, 1023]],
        [
            vec![poly(&[0.0, 1.0])],
            vec![mmr(0.0, &only_s0)],
            vec![mmr(0.0, &only_s0)],
        ],
    );
    let c = Composer::new(&sequence(10, 12, DENOM), &f).unwrap();
    let bl = picture([2, 2], |p, x, _| if p == 0 && x == 1 { 4000 } else { 0 });
    let ipt = compose(&c, &bl, &Limits::default()).unwrap();
    // (0 + 2 x 0 + 1023 + 2) >> 2 = 256 on both rows; P = 4 x 256.
    assert_eq!(ipt.planes[1], vec![1024]);
    assert_eq!(ipt.planes[0], vec![0, 4092, 0, 4092]);
}
