//! Palette colours stored as limited-range Y′CbCr (luma 16 to 235, colour differences 16 to
//! 240), turned into RGB by ITU-R BT.601's or BT.709's matrix. The arithmetic is fixed point
//! with ten fractional bits, rounded once at the end: of the ways tried, the one that gives
//! ffmpeg's colours exactly, on every one of 10,648 colours checked per matrix
//! (`docs/observations/picture-subtitles.md`), so pictures look as they do in players fed by
//! ffmpeg today. Exact real arithmetic differs from it by one step in a few colours in a
//! hundred.

/// Which matrix a stream's colours were made for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Matrix {
    /// ITU-R BT.601, for standard-definition video.
    Bt601,
    /// ITU-R BT.709, for high-definition video.
    Bt709,
}

impl Matrix {
    /// The matrix for video `height` lines tall: BT.709 above 576 lines (high definition),
    /// BT.601 up to it, as ffmpeg chooses.
    pub(crate) fn for_height(height: u32) -> Self {
        if height > 576 {
            Self::Bt709
        } else {
            Self::Bt601
        }
    }

    /// The fixed-point factors, in 1024ths: luma's scale, Cr into red, Cb and Cr out of green,
    /// and Cb into blue. They are 255/219 for luma and 2(1 − K)·255/224 and the like for the
    /// colour differences, with BT.601's Kr = 0.299, Kb = 0.114 and BT.709's Kr = 0.2126,
    /// Kb = 0.0722, each rounded to the nearest 1024th.
    fn factors(self) -> [i32; 5] {
        match self {
            Self::Bt601 => [1192, 1634, 401, 832, 2066],
            Self::Bt709 => [1192, 1836, 218, 546, 2163],
        }
    }
}

/// The RGB of limited-range `y`, `cb`, `cr` by `matrix`, each clamped to 0 to 255.
pub(crate) fn to_rgb(matrix: Matrix, y: u8, cb: u8, cr: u8) -> [u8; 3] {
    const HALF: i32 = 1 << 9;
    let [luma, r_cr, g_cb, g_cr, b_cb] = matrix.factors();
    let y = (i32::from(y) - 16) * luma;
    let (cb, cr) = (i32::from(cb) - 128, i32::from(cr) - 128);
    let channel = |v: i32| u8::try_from((v >> 10).clamp(0, 255)).unwrap_or(0);
    [
        channel(y + r_cr * cr + HALF),
        channel(y - g_cb * cb - g_cr * cr + HALF),
        channel(y + b_cb * cb + HALF),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The factors are the matrices' own, rounded.
    #[test]
    fn factors_come_from_the_matrices() {
        let fix = |x: f64| (x * 1024.0 + 0.5).floor() as i32;
        for (matrix, kr, kb) in [
            (Matrix::Bt601, 0.299, 0.114),
            (Matrix::Bt709, 0.2126, 0.0722),
        ] {
            let kg = 1.0 - kr - kb;
            let c = 255.0 / 224.0;
            assert_eq!(
                matrix.factors(),
                [
                    fix(255.0 / 219.0),
                    fix(2.0 * (1.0 - kr) * c),
                    fix(2.0 * kb * (1.0 - kb) / kg * c),
                    fix(2.0 * kr * (1.0 - kr) / kg * c),
                    fix(2.0 * (1.0 - kb) * c),
                ]
            );
        }
    }

    /// Colours ffmpeg gave for the same palette entries, one row of its output each.
    #[test]
    fn converts_as_ffmpeg_does() {
        assert_eq!(to_rgb(Matrix::Bt709, 235, 128, 128), [255, 255, 255]);
        assert_eq!(to_rgb(Matrix::Bt709, 16, 128, 128), [0, 0, 0]);
        assert_eq!(to_rgb(Matrix::Bt709, 81, 90, 240), [255, 24, 0]);
        assert_eq!(to_rgb(Matrix::Bt709, 120, 200, 100), [71, 121, 255]);
        assert_eq!(to_rgb(Matrix::Bt709, 170, 166, 165), [246, 151, 255]);
        assert_eq!(to_rgb(Matrix::Bt601, 81, 90, 240), [254, 0, 0]);
        assert_eq!(to_rgb(Matrix::Bt601, 120, 200, 100), [76, 116, 255]);
        assert_eq!(to_rgb(Matrix::Bt601, 170, 166, 165), [238, 134, 255]);
        assert_eq!(to_rgb(Matrix::Bt709, 0, 34, 0), [0, 70, 0]);
        assert_eq!(to_rgb(Matrix::Bt601, 0, 34, 0), [0, 122, 0]);
    }

    #[test]
    fn picks_bt709_above_576_lines() {
        assert_eq!(Matrix::for_height(576), Matrix::Bt601);
        assert_eq!(Matrix::for_height(480), Matrix::Bt601);
        assert_eq!(Matrix::for_height(577), Matrix::Bt709);
        assert_eq!(Matrix::for_height(1080), Matrix::Bt709);
    }
}
