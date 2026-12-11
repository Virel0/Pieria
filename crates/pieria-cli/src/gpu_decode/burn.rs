//! `pieria gpu-decode`'s burn-in: `--subtitles FILE` (ASS, SSA, SubRip or WebVTT, as
//! `pieria-subs` reads them) drawn by `pieria-ass` and burned into each picture on the GPU after
//! scaling and tone mapping, as Melete's `subtitles` filter is; `--fonts DIR` names a folder of
//! font files to draw with (every file in it, as `pieria fonts` saves a video's attachments,
//! whatever their names). Each picture's time is its place among the pictures put out times
//! the stream's frame duration (from H.264's or H.265's VUI timing or AV1's timing info): a
//! stream from its start, as a raw stream has no other timestamps.
//!
//! Colours are coded into Y'CbCr as the script's `YCbCr Matrix` setting says, as ffmpeg's
//! `subtitles` filter codes them ([`coding`]), so pictures come out as Melete's do today.

use std::ffi::OsString;
use std::io::Read;

use pieria_ass::Renderer;
use pieria_core::Limits;
use pieria_gpu::decode::DecodeError;
use pieria_gpu::picture::Matrix;
use pieria_gpu::picture::burn::{Bitmap, Coding, Overlays};
use pieria_subs::Subtitles;
use pieria_subs::styles::{YcbcrMatrix, ycbcr_matrix};

use crate::{Failure, failure, open};

/// The most font files taken from `--fonts`: as many faces as `pieria-ass` takes from
/// attached fonts.
const MAX_FONTS: usize = 1000;

/// The script and fonts to burn in.
#[derive(Clone)]
pub(crate) struct Script {
    subtitles: Subtitles,
    fonts: Vec<Vec<u8>>,
    /// What its `YCbCr Matrix` setting says; a file without a script (SubRip, WebVTT) says
    /// nothing, as an ASS script without the setting.
    pub(crate) ycbcr: YcbcrMatrix,
}

/// How subtitle colours are coded into the output's Y'CbCr for a script whose `YCbCr Matrix`
/// says `ycbcr`, the output's own being `own`, as ffmpeg's `subtitles` filter codes them
/// (docs/observations/subtitle-burn-in.md): the matrix and range the setting names, put out as
/// they come whatever the output's; `None`, the output's own; missing or unknown, BT.601's
/// narrow range. FCC's matrix is taken as BT.601's and SMPTE 240M's as BT.709's, the nearest
/// Pieria has (their codes differ by a code value or two).
pub(crate) fn coding(ycbcr: YcbcrMatrix, own: Coding) -> Coding {
    let (matrix, full_range) = match ycbcr {
        YcbcrMatrix::Video => return own,
        YcbcrMatrix::Bt601 { full_range } | YcbcrMatrix::Fcc { full_range } => {
            (Matrix::Bt601, full_range)
        }
        YcbcrMatrix::Bt709 { full_range } | YcbcrMatrix::Smpte240m { full_range } => {
            (Matrix::Bt709, full_range)
        }
    };
    Coding { matrix, full_range }
}

/// A file's bytes, refused past `limits`.
fn read(path: &std::path::Path, limits: &Limits) -> Result<Vec<u8>, Failure> {
    let file = open(&path.as_os_str().to_owned())?;
    let size = file.metadata().map(|m| m.len()).unwrap_or(0);
    limits.allocation(size, 0).map_err(failure)?;
    let mut data = Vec::new();
    file.take(limits.max_allocation)
        .read_to_end(&mut data)
        .map_err(|e| Failure::new(3, format!("can't read a file: {}", e.kind())))?;
    Ok(data)
}

impl Script {
    /// Reads `subtitles` and every regular file in `fonts`, in name order.
    pub(crate) fn read(subtitles: &OsString, fonts: Option<&OsString>) -> Result<Self, Failure> {
        let limits = Limits::default();
        let text = read(std::path::Path::new(subtitles), &limits)?;
        let subtitles = pieria_subs::read_file(&text, &limits).map_err(failure)?;
        let ycbcr = subtitles
            .script
            .as_ref()
            .map_or(YcbcrMatrix::Bt601 { full_range: false }, ycbcr_matrix);
        let mut files = Vec::new();
        if let Some(dir) = fonts {
            let entries = std::fs::read_dir(dir)
                .map_err(|e| Failure::new(3, format!("can't read the fonts: {}", e.kind())))?;
            for entry in entries.flatten() {
                if entry.file_type().is_ok_and(|t| t.is_file()) {
                    files.push(entry.path());
                }
                if files.len() > MAX_FONTS {
                    return Err(Failure::new(4, format!("more than {MAX_FONTS} font files")));
                }
            }
        }
        files.sort();
        let fonts = files
            .iter()
            .map(|f| read(f, &limits))
            .collect::<Result<_, _>>()?;
        Ok(Self {
            subtitles,
            fonts,
            ycbcr,
        })
    }
}

/// The bitmaps of each picture: the script drawn at the picture's time, at its size.
pub(crate) struct Burner {
    script: Script,
    /// Seconds per frame, as a fraction.
    frame: (u64, u64),
    renderer: Option<(Renderer, [u32; 2])>,
}

impl Burner {
    /// Draws `script` over pictures `frame.0 / frame.1` seconds apart.
    pub(crate) fn new(script: Script, frame: (u64, u64)) -> Self {
        Self {
            script,
            frame,
            renderer: None,
        }
    }
}

/// The time of picture `index`, `frame.0 / frame.1` seconds apart from 0, in nanoseconds to
/// the nearest.
pub(crate) fn time(index: u64, (num, den): (u64, u64)) -> i64 {
    let ticks = u128::from(index) * u128::from(num);
    let den = u128::from(den.max(1));
    ticks
        .checked_mul(1_000_000_000)
        .and_then(|ns| i64::try_from((ns + den / 2) / den).ok())
        .unwrap_or(i64::MAX)
}

impl Overlays for Burner {
    fn bitmaps(&mut self, index: u64, size: [u32; 2]) -> Result<Vec<Bitmap>, DecodeError> {
        let renderer = match self.renderer.take() {
            Some((renderer, made)) if made == size => renderer,
            _ => Renderer::new(
                &self.script.subtitles,
                self.script.fonts.clone(),
                None,
                size[0],
                size[1],
                &Limits::default(),
            )?,
        };
        let (renderer, _) = self.renderer.insert((renderer, size));
        let images = renderer.render(time(index, self.frame))?;
        Ok(images
            .into_iter()
            .map(|i| Bitmap {
                x: i.x,
                y: i.y,
                width: i.width,
                height: i.height,
                pixels: i.pixels,
                alpha: i.alpha,
            })
            .collect())
    }
}

#[cfg(test)]
mod tests;
