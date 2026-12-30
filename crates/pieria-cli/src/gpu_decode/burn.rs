//! `pieria gpu-decode`'s burn-in: `--subtitles FILE` (ASS, SSA, SubRip or WebVTT, as
//! `pieria-subs` reads them) drawn by `pieria-ass` and burned into each picture on the GPU after
//! scaling and tone mapping, as Melete's `subtitles` filter is. FILE may instead be a Matroska
//! or WebM file, whose subtitle stream `--subtitle-stream N` names (by its place in `pieria
//! probe`'s streams; the first subtitle stream by default), text or pictures, with the fonts
//! attached to it ([`track`]). `--fonts DIR` names a folder of
//! font files to draw with (every file in it, as `pieria fonts` saves a video's attachments,
//! whatever their names, that start as TrueType, OpenType or collections do). Fonts are
//! searched as `pieria-ass` searches [`FontSources`]: the Matroska file's attached fonts, then
//! those of `--fonts`, then the system's font folders, read only when a family or character is
//! missing from both, then Noto Sans, built in. A stream read
//! from a Matroska, WebM, MP4 or QuickTime file times each picture by the file's timestamps,
//! from its first picture's ([`super::container::Presented`]). An elementary stream's picture
//! time is its place among the pictures put out times the stream's frame duration (from
//! H.264's or H.265's VUI timing, H.265's video parameter set, or AV1's timing info), from the
//! stream's start; an AV1 stream in IVF without timing info takes IVF's own timestamps.
//! `--subtitle-offset SECONDS` is added to that time to find the subtitles each picture shows
//! ([`shifted`]), for a stream cut from a file part-way in: with its first picture's time in
//! the file (on the subtitles' timeline) as the offset, each picture shows what it showed in
//! the whole file.
//!
//! Colours are coded into Y'CbCr as the script's `YCbCr Matrix` setting says, as ffmpeg's
//! `subtitles` filter codes them ([`coding`]), so pictures come out as Melete's do today.

use std::ffi::OsString;
use std::io::Read;

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

use pieria_ass::{FontSources, Renderer};
use pieria_core::Limits;
use pieria_gpu::decode::DecodeError;
use pieria_gpu::picture::burn::{Bitmap, Coding, Overlays};
use pieria_gpu::picture::{MAX_SIDE, Matrix};
use pieria_scale::Turn;
use pieria_subs::Subtitles;
use pieria_subs::styles::{YcbcrMatrix, ycbcr_matrix};

use self::turned::Turned;
use super::container::Presented;
use crate::{Failure, failure, open};

mod pictures;
mod track;
mod turned;

/// The most font files taken from `--fonts`: as many faces as `pieria-ass` takes from
/// attached fonts.
const MAX_FONTS: usize = 1000;

/// The most bytes of fonts taken from `--fonts` in all, in allocations of `Limits`: each file
/// may take one, and a video's fonts together four (a few large CJK fonts).
const FONT_ALLOCATIONS: u64 = 4;

/// The first four bytes of a Matroska or WebM file: EBML's header ID (RFC 8794).
const EBML: [u8; 4] = [0x1A, 0x45, 0xDF, 0xA3];

/// The first four bytes of the font files `pieria-ass` reads: TrueType (version 1.0 and
/// Apple's `true`), OpenType with CFF outlines (`OTTO`), and collections (`ttcf`).
const FONT_TAGS: [[u8; 4]; 4] = [[0, 1, 0, 0], *b"true", *b"OTTO", *b"ttcf"];

/// What's burned in: text drawn by `pieria-ass`, or a picture subtitle track.
#[derive(Clone)]
pub(crate) enum Kind {
    Text(Arc<Subtitles>),
    Pictures(Arc<pictures::Track>),
}

/// The streams of a Matroska file named on the command line, by their places in `pieria
/// probe`'s report: the subtitles to burn in (`--subtitle-stream`), and the video the decoded
/// stream came from (`--video-stream`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Streams {
    pub(crate) subtitles: Option<usize>,
    pub(crate) video: Option<usize>,
}

/// What burning in passed over, for the summary: pictures of a picture subtitle track that
/// couldn't be laid on the output within the limits, and pictures asked for at a time before
/// one already asked for, which were drawn at that later time instead.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Passed {
    pub(crate) pictures: u64,
    pub(crate) times: u64,
}

/// The subtitles and fonts to burn in, shared rather than copied by everything that draws them.
#[derive(Clone)]
pub(crate) struct Script {
    kind: Kind,
    /// What burning them in passed over, shared by every copy.
    pub(crate) passed: Rc<Cell<Passed>>,
    /// The fonts of `--fonts`, then those attached to a Matroska file.
    fonts: Vec<Arc<Vec<u8>>>,
    /// How many of `fonts` came from `--fonts`.
    given: usize,
    /// What its `YCbCr Matrix` setting says; a file without a script (SubRip, WebVTT) says
    /// nothing, as an ASS script without the setting.
    pub(crate) ycbcr: YcbcrMatrix,
    /// Nanoseconds added to each picture's time to find the subtitles it shows
    /// (`--subtitle-offset`); 0 unless set.
    pub(crate) offset_ns: i64,
    /// How the pictures are turned after they're burned in, if they are.
    turn: Option<Turn>,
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
    is_font(&tag).then_some(size)
}

/// Whether `data` starts as a font file does.
fn is_font(data: &[u8]) -> bool {
    data.first_chunk::<4>()
        .is_some_and(|tag| FONT_TAGS.contains(tag))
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

// The command reads a stream ([`Script::read_stream`]); these read a file's first, for tests.
#[cfg(test)]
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
        Self::read_stream(subtitles, Streams::default(), fonts, limits)
    }
}

impl Script {
    /// Reads the subtitles in `subtitles`, a subtitle file or a subtitle stream of a Matroska
    /// or WebM file as `streams` say ([`track::read`]), and the font files in `fonts`, then
    /// the fonts attached to a Matroska file while they fit within the fonts' bounds.
    pub(crate) fn read_stream(
        subtitles: &OsString,
        streams: Streams,
        fonts: Option<&OsString>,
        limits: &Limits,
    ) -> Result<Self, Failure> {
        let file = open(subtitles)?;
        let mut head = Vec::new();
        (&file)
            .take(4096)
            .read_to_end(&mut head)
            .map_err(|e| Failure::new(3, format!("can't read a file: {}", e.kind())))?;
        let mut fonts = match fonts {
            Some(dir) => self::fonts(dir, limits)?,
            None => Vec::new(),
        };
        let given = fonts.len();
        // A Matroska file starts with EBML's magic number, so text in it near its start, such
        // as a title that reads as a SubRip timing line, can't pass for a subtitle file.
        if head.starts_with(&EBML) || pieria_subs::format(&head).is_none() {
            let used: u64 = fonts.iter().map(|f| f.len() as u64).sum();
            let most = limits.max_allocation.saturating_mul(FONT_ALLOCATIONS);
            let room = (
                MAX_FONTS.saturating_sub(fonts.len()),
                most.saturating_sub(used),
            );
            let found = track::read(&file, streams, room, limits)?;
            fonts.extend(found.fonts);
            return Ok(Self {
                kind: found.kind,
                passed: Rc::default(),
                fonts,
                given,
                ycbcr: found.ycbcr,
                offset_ns: 0,
                turn: None,
            });
        }
        if streams.video.is_some() {
            return Err(Failure::new(
                4,
                "--video-stream names a stream of a Matroska file",
            ));
        }
        if streams.subtitles.is_some_and(|s| s != 0) {
            return Err(Failure::new(4, "a subtitle file has only stream 0"));
        }
        let text = read(std::path::Path::new(subtitles), limits)?;
        let subtitles = pieria_subs::read_file(&text, limits).map_err(failure)?;
        let ycbcr = subtitles
            .script
            .as_ref()
            .map_or(YcbcrMatrix::Bt601 { full_range: false }, ycbcr_matrix);
        Ok(Self {
            kind: Kind::Text(Arc::new(subtitles)),
            passed: Rc::default(),
            fonts,
            given,
            ycbcr,
            offset_ns: 0,
            turn: None,
        })
    }
}

impl Script {
    /// The same, drawn so that it's upright once `turn` has turned the pictures it's burned into.
    pub(crate) fn turned(self, turn: Option<Turn>) -> Self {
        Self { turn, ..self }
    }

    /// Where its renderers find fonts: those attached to the Matroska file, then those of
    /// `--fonts`, then the system's font folders, then the built-in font.
    fn sources(&self) -> FontSources {
        let (given, attached) = self.fonts.split_at(self.given.min(self.fonts.len()));
        FontSources {
            attached: attached.to_vec(),
            given: given.to_vec(),
            folders: pieria_ass::system_folders(),
            bundled: true,
        }
    }
}

/// IVF's timestamps of an AV1 stream's temporal units, in order, each shown frame's, and the
/// seconds of one tick, as a fraction; filled as the units are read.
#[derive(Debug, Default)]
pub(crate) struct Stamps {
    pub(crate) tick: (u64, u64),
    pub(crate) pts: Vec<u64>,
}

/// Where an input's own times come from, besides its stream's frame rate.
#[derive(Clone)]
pub(crate) enum Times {
    /// IVF's timestamps, taken where the stream gives no frame rate.
    Ivf(Rc<RefCell<Stamps>>),
    /// A Matroska or MP4 file's timestamps, taken before the stream's frame rate.
    Container(Rc<RefCell<Presented>>),
}

/// Where each picture's time comes from.
pub(crate) enum Timing {
    /// Pictures this many seconds apart, as a fraction, from 0.
    Rate((u64, u64)),
    /// IVF's timestamps.
    Stamps(Rc<RefCell<Stamps>>),
    /// A Matroska or MP4 file's timestamps, from the first picture's: each picture's is that
    /// of the frame it came from, by the tag the decoder reports.
    Presented(Rc<RefCell<Presented>>),
}

impl Timing {
    /// The time of picture `index`, in nanoseconds, whatever frame it came from: what the
    /// tests ask; the decoders give each picture's frame ([`Timing::of_tagged`]).
    #[cfg(test)]
    fn of(&self, index: u64) -> Result<i64, DecodeError> {
        self.of_tagged(index, None)
    }

    /// The time of picture `index`, of the frame tagged `tag`, in nanoseconds.
    fn of_tagged(&self, index: u64, tag: Option<u64>) -> Result<i64, DecodeError> {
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
            Self::Presented(presented) => presented.borrow_mut().of(tag),
        }
    }
}

/// The bitmaps of each picture: the subtitles showing at the picture's time, at its size.
pub(crate) struct Burner {
    script: Script,
    timing: Timing,
    drawing: Drawing,
    turned: Option<Turned>,
}

/// What draws them: a renderer made for one size, or a picture track as it shows.
enum Drawing {
    Text(Option<(Renderer, [u32; 2])>),
    Pictures(pictures::Shown),
}

impl Burner {
    /// Draws `script` over pictures timed as `timing` says.
    pub(crate) fn new(script: Script, timing: Timing) -> Self {
        let drawing = match &script.kind {
            Kind::Text(_) => Drawing::Text(None),
            Kind::Pictures(track) => {
                Drawing::Pictures(pictures::Shown::new(track.clone(), script.passed.clone()))
            }
        };
        Self {
            turned: script.turn.map(Turned::new),
            script,
            timing,
            drawing,
        }
    }

    /// The bitmaps to lay over a picture of `size` shown at `time`.
    fn drawn(&mut self, time: i64, size: [u32; 2]) -> Result<Vec<Bitmap>, DecodeError> {
        let (Drawing::Text(made), Kind::Text(subtitles)) = (&mut self.drawing, &self.script.kind)
        else {
            return match &mut self.drawing {
                Drawing::Pictures(shown) => shown.bitmaps(time, size),
                Drawing::Text(_) => Ok(Vec::new()),
            };
        };
        let renderer = match made.take() {
            Some((renderer, at)) if at == size => renderer,
            _ => Renderer::with_sources(
                subtitles,
                self.script.sources(),
                size[0],
                size[1],
                &renderer_limits(size),
            )?,
        };
        let (renderer, _) = made.insert((renderer, size));
        let images = renderer.render(time)?;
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

/// The time of `index` ticks of `num / den` seconds, in nanoseconds to the nearest.
pub(crate) fn time(index: u64, (num, den): (u64, u64)) -> i64 {
    let ticks = u128::from(index) * u128::from(num);
    let den = u128::from(den.max(1));
    ticks
        .checked_mul(1_000_000_000)
        .and_then(|ns| i64::try_from((ns + den / 2) / den).ok())
        .unwrap_or(i64::MAX)
}

/// The time on the subtitles' timeline of a picture at `picture_ns`: `offset_ns` later,
/// held at the largest time there is rather than wrapping. Both are at least 0 from the command
/// line (`--subtitle-offset` takes no sign, and pictures' times count up from 0 or from IVF's
/// unsigned timestamps).
pub(crate) fn shifted(picture_ns: i64, offset_ns: i64) -> i64 {
    picture_ns.saturating_add(offset_ns)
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
        self.tagged_bitmaps(index, None, size)
    }

    fn tagged_bitmaps(
        &mut self,
        index: u64,
        tag: Option<u64>,
        size: [u32; 2],
    ) -> Result<Vec<Bitmap>, DecodeError> {
        let time = shifted(self.timing.of_tagged(index, tag)?, self.script.offset_ns);
        let Some(turned) = &self.turned else {
            return self.drawn(time, size);
        };
        let upright = turned.upright(size);
        let drawn = self.drawn(time, upright)?;
        Ok(match &mut self.turned {
            Some(turned) => turned.laid(drawn, upright),
            None => drawn,
        })
    }
}

#[cfg(test)]
mod tests;
