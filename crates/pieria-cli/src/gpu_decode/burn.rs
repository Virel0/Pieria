//! `pieria gpu-decode`'s burn-in: `--subtitles FILE` (ASS, SSA, SubRip or WebVTT, as
//! `pieria-subs` reads them) drawn by `pieria-ass` and burned into each picture on the GPU after
//! scaling and tone mapping, as Melete's `subtitles` filter is; `--fonts DIR` names a folder of
//! font files to draw with (every file in it, as `pieria fonts` saves a video's attachments,
//! whatever their names, that start as TrueType, OpenType or collections do). Each picture's
//! time is its place among the pictures put out times the stream's frame duration (from
//! H.264's or H.265's VUI timing, H.265's video parameter set, or AV1's timing info), from the
//! stream's start; an AV1 stream in IVF without timing info takes IVF's own timestamps.
//!
//! Colours are coded into Y'CbCr as the script's `YCbCr Matrix` setting says, as ffmpeg's
//! `subtitles` filter codes them ([`coding`]), so pictures come out as Melete's do today.

use std::ffi::OsString;
use std::io::Read;

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use pieria_ass::Renderer;
use pieria_core::Limits;
use pieria_gpu::decode::DecodeError;
use pieria_gpu::picture::burn::{Bitmap, Coding, Overlays};
use pieria_gpu::picture::{MAX_SIDE, Matrix};
use pieria_subs::Subtitles;
use pieria_subs::styles::{YcbcrMatrix, ycbcr_matrix};

use crate::{Failure, failure, open};

/// The most font files taken from `--fonts`: as many faces as `pieria-ass` takes from
/// attached fonts.
const MAX_FONTS: usize = 1000;

/// The most bytes of fonts taken from `--fonts` in all, in allocations of `Limits`: each file
/// may take one, and a video's fonts together four (a few large CJK fonts).
const FONT_ALLOCATIONS: u64 = 4;

/// The first four bytes of the font files `pieria-ass` reads: TrueType (version 1.0 and
/// Apple's `true`), OpenType with CFF outlines (`OTTO`), and collections (`ttcf`).
const FONT_TAGS: [[u8; 4]; 4] = [[0, 1, 0, 0], *b"true", *b"OTTO", *b"ttcf"];

/// The script and fonts to burn in, shared rather than copied by everything that draws them.
#[derive(Clone)]
pub(crate) struct Script {
    subtitles: Arc<Subtitles>,
    fonts: Vec<Arc<Vec<u8>>>,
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

/// Whether the file at `path` starts as a font file does; its size if so.
fn font_size(path: &std::path::Path) -> Option<u64> {
    let mut file = std::fs::File::open(path).ok()?;
    let mut tag = [0u8; 4];
    file.read_exact(&mut tag).ok()?;
    let size = file.metadata().ok()?.len();
    FONT_TAGS.contains(&tag).then_some(size)
}

/// The font files in `dir`, in name order: regular files that start as fonts do, at most
/// [`MAX_FONTS`], each within `limits` and all within [`FONT_ALLOCATIONS`] of them.
fn fonts(dir: &OsString, limits: &Limits) -> Result<Vec<Arc<Vec<u8>>>, Failure> {
    let entries = std::fs::read_dir(dir)
        .map_err(|e| Failure::new(3, format!("can't read the fonts: {}", e.kind())))?;
    let mut files = Vec::new();
    for entry in entries.flatten() {
        if !entry.file_type().is_ok_and(|t| t.is_file()) {
            continue;
        }
        let path = entry.path();
        if let Some(size) = font_size(&path) {
            files.push((path, size));
        }
        if files.len() > MAX_FONTS {
            return Err(Failure::new(4, format!("more than {MAX_FONTS} font files")));
        }
    }
    let total: u64 = files.iter().map(|(_, size)| size).sum();
    let most = limits.max_allocation.saturating_mul(FONT_ALLOCATIONS);
    if total > most {
        return Err(Failure::new(
            4,
            format!("{total} bytes of fonts, more than the {most} taken"),
        ));
    }
    files.sort();
    files
        .iter()
        .map(|(f, _)| read(f, limits).map(Arc::new))
        .collect()
}

impl Script {
    /// Reads `subtitles` and the font files in `fonts`.
    pub(crate) fn read(subtitles: &OsString, fonts: Option<&OsString>) -> Result<Self, Failure> {
        Self::read_within(subtitles, fonts, &Limits::default())
    }

    /// As [`Script::read`], within `limits`.
    pub(crate) fn read_within(
        subtitles: &OsString,
        fonts: Option<&OsString>,
        limits: &Limits,
    ) -> Result<Self, Failure> {
        let text = read(std::path::Path::new(subtitles), limits)?;
        let subtitles = pieria_subs::read_file(&text, limits).map_err(failure)?;
        let ycbcr = subtitles
            .script
            .as_ref()
            .map_or(YcbcrMatrix::Bt601 { full_range: false }, ycbcr_matrix);
        let fonts = match fonts {
            Some(dir) => self::fonts(dir, limits)?,
            None => Vec::new(),
        };
        Ok(Self {
            subtitles: Arc::new(subtitles),
            fonts,
            ycbcr,
        })
    }
}

/// IVF's timestamps of an AV1 stream's temporal units, in order, each shown frame's, and the
/// seconds of one tick, as a fraction; filled as the units are read.
#[derive(Debug, Default)]
pub(crate) struct Stamps {
    pub(crate) tick: (u64, u64),
    pub(crate) pts: Vec<u64>,
}

/// Where each picture's time comes from.
pub(crate) enum Timing {
    /// Pictures this many seconds apart, as a fraction, from 0.
    Rate((u64, u64)),
    /// IVF's timestamps.
    Stamps(Rc<RefCell<Stamps>>),
}

impl Timing {
    /// The time of picture `index`, in nanoseconds.
    fn of(&self, index: u64) -> Result<i64, DecodeError> {
        match self {
            Self::Rate(frame) => Ok(time(index, *frame)),
            Self::Stamps(stamps) => {
                let stamps = stamps.borrow();
                let pts = usize::try_from(index)
                    .ok()
                    .and_then(|i| stamps.pts.get(i).copied())
                    .ok_or_else(|| {
                        DecodeError::Unsupported("a picture with no IVF timestamp".to_owned())
                    })?;
                let (num, den) = stamps.tick;
                Ok(time(pts, (num, den)))
            }
        }
    }
}

/// The bitmaps of each picture: the script drawn at the picture's time, at its size.
pub(crate) struct Burner {
    script: Script,
    timing: Timing,
    renderer: Option<(Renderer, [u32; 2])>,
}

impl Burner {
    /// Draws `script` over pictures timed as `timing` says.
    pub(crate) fn new(script: Script, timing: Timing) -> Self {
        Self {
            script,
            timing,
            renderer: None,
        }
    }
}

/// The time of `index` ticks of `num / den` seconds, in nanoseconds to the nearest.
pub(crate) fn time(index: u64, (num, den): (u64, u64)) -> i64 {
    let ticks = u128::from(index) * u128::from(num);
    let den = u128::from(den.max(1));
    ticks
        .checked_mul(1_000_000_000)
        .and_then(|ns| i64::try_from((ns + den / 2) / den).ok())
        .unwrap_or(i64::MAX)
}

/// The limits a renderer for pictures of `size` works within: the default's, raised for large
/// pictures to what `pieria-ass` needs for one picture of the whole frame and its masks (6
/// bytes a pixel) with room for a second, 8 bytes a pixel in all. Sizes are at most the
/// decoders' largest, 16,384 across and down, so this stays within 2 GiB.
pub(crate) fn renderer_limits([width, height]: [u32; 2]) -> Limits {
    let [w, h] = [width, height].map(|s| u64::from(s.min(MAX_SIDE)));
    let defaults = Limits::default();
    Limits {
        max_allocation: defaults.max_allocation.max(w * h * 8),
        ..defaults
    }
}

impl Overlays for Burner {
    fn bitmaps(&mut self, index: u64, size: [u32; 2]) -> Result<Vec<Bitmap>, DecodeError> {
        let renderer = match self.renderer.take() {
            Some((renderer, made)) if made == size => renderer,
            _ => Renderer::with_shared_fonts(
                &self.script.subtitles,
                self.script.fonts.clone(),
                None,
                size[0],
                size[1],
                &renderer_limits(size),
            )?,
        };
        let (renderer, _) = self.renderer.insert((renderer, size));
        let images = renderer.render(self.timing.of(index)?)?;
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
