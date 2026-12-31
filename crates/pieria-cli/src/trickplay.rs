//! `pieria trickplay FILE DIR --width W [--height H] [--interval SECONDS] [--columns N] [--rows N]
//! [--stream N] [--api auto|vulkan|vaapi|nvdec|cpu] [--threads N]`: seek-bar previews, as Melete
//! has ffmpeg make them (`docs/decisions/trickplay.md`). Keyframes alone are decoded: the first,
//! then each shown at least `--interval` seconds (10 by default) after the last one taken. Each is
//! resized to W by H (H keeps the picture's shape, even, by default), widened to full range, and
//! tiled left to right and top to bottom into sheets of `--columns` by `--rows` (10 by 10), written
//! to DIR as `0.jpg`, `1.jpg`… with the tiles left over black. The sheets are baseline JPEG from
//! `pieria-jpeg`, at T.81's example tables scaled to 40 percent, which matches the quality of
//! ffmpeg's `-q:v 5`.
//!
//! It prints Melete's index of them as one line of JSON: the pictures' `width` and `height`,
//! the `columns` and `rows`, the number of `sheets`, and each picture's time in seconds
//! (`times`), as ffmpeg's `showinfo` gives it: from the file's start, or in a transport stream
//! from the video stream's first frame. `decoder` names what decoded them: `vulkan`, `vaapi`,
//! `nvdec`, or `cpu` for MPEG-2 and for H.264, H.265 and AV1 decoded on the processor: with
//! `--api cpu`, or with `auto` where the machine has no GPU interface at all, and H.264 of 9 or
//! 10 bits, or said to be High 10 or High 4:2:2, with `auto` on every machine, as `gpu-decode`
//! chooses.
//! Where decoding stops part way, as at a picture the processor's decoder refuses or a GPU's
//! failure, the sheets already full stay written and the exit status says why.

use std::cell::Cell;
use std::ffi::OsString;
use std::path::PathBuf;
use std::rc::Rc;

use pieria_core::{Limits, Threads};
use pieria_jpeg::{Picture, Settings};
use serde::Serialize;

use crate::gpu_decode::Api;
use crate::stills::decoding::{Plan, Shown, Want, decode};
use crate::stills::reading::open_video;
use crate::stills::scale::{Range, resize};
use crate::{Failure, USAGE, print_json};

/// The table scale that matches ffmpeg's `-q:v 5` (`docs/decisions/jpeg-encoder.md`).
const SCALE: u16 = 40;

/// What the command was asked to do.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Options {
    pub(crate) input: OsString,
    pub(crate) dir: PathBuf,
    width: usize,
    height: Option<usize>,
    interval_ns: i64,
    columns: usize,
    rows: usize,
    stream: Option<usize>,
    pub(crate) api: Api,
    threads: Option<Threads>,
}

/// Melete's index of the previews, as printed.
#[derive(Debug, Clone, PartialEq, Serialize)]
struct Index {
    width: usize,
    height: usize,
    columns: usize,
    rows: usize,
    sheets: usize,
    times: Vec<f64>,
    decoder: &'static str,
}

/// Runs the command on its arguments (those after `trickplay`).
pub(crate) fn run(args: &[OsString]) -> Result<(), Failure> {
    let options = options(args).ok_or_else(|| Failure::new(2, USAGE.trim_end()))?;
    print_json(&make(&options)?)
}

/// Reads the arguments, or `None` where they aren't understood. Sizes are even and at least 2,
/// and the sheets they make within [`sheet_size`]'s bounds as far as they're known.
pub(crate) fn options(args: &[OsString]) -> Option<Options> {
    let [input, dir, flags @ ..] = args else {
        return None;
    };
    let mut o = Options {
        input: input.clone(),
        dir: PathBuf::from(dir),
        width: 0,
        height: None,
        interval_ns: 10_000_000_000,
        columns: 10,
        rows: 10,
        stream: None,
        api: Api::Auto,
        threads: None,
    };
    for pair in flags.chunks(2) {
        let [flag, value] = pair else { return None };
        let value = value.to_str()?;
        let count = || value.parse::<usize>().ok().filter(|&n| n > 0);
        let even = || count().filter(|&n| n % 2 == 0 && n <= 8192);
        match flag.to_str()? {
            "--width" => o.width = even()?,
            "--height" => o.height = Some(even()?),
            "--interval" => {
                o.interval_ns = crate::gpu_decode::seconds_ns(value).filter(|&n| n > 0)?
            }
            "--columns" => o.columns = count().filter(|&n| n <= 64)?,
            "--rows" => o.rows = count().filter(|&n| n <= 64)?,
            "--stream" => o.stream = Some(value.parse().ok()?),
            "--api" => o.api = Api::named(value)?,
            "--threads" => o.threads = Some(Threads::new(count()?)),
            _ => return None,
        }
    }
    let sizes = (o.width, o.height.unwrap_or(2), o.columns, o.rows);
    (o.width > 0 && sheet_size(sizes).is_ok()).then_some(o)
}

/// The most bytes a sheet's planes may take: 128 MiB holds a 10×10 sheet of 640-wide pictures of
/// portrait 4K video (640×1138, 6400×11380, about 109 MB), the largest Melete asks for. Sheets
/// are the command's own allocation, sized by its options, not by the file.
const SHEET_BYTES: u64 = 128 << 20;

/// The width and height of a sheet of `columns` by `rows` pictures `width` by `height`: at most
/// 65535 a side, as JPEG's frame header holds, and its planes within [`SHEET_BYTES`]. Refused
/// with status 2.
fn sheet_size(
    (width, height, columns, rows): (usize, usize, usize, usize),
) -> Result<(usize, usize), Failure> {
    let (sw, sh) = (width.saturating_mul(columns), height.saturating_mul(rows));
    if sw > 65535 || sh > 65535 {
        return Err(Failure::new(2, "sheets of at most 65535 pixels a side"));
    }
    if (sw * sh * 3 / 2) as u64 > SHEET_BYTES {
        return Err(Failure::new(2, "sheets of more than 128 MiB"));
    }
    Ok((sw, sh))
}

/// The height of a picture `wide` pixels wide in the shape of a video `width` by `height`: even,
/// as Melete works it out.
pub(crate) fn picture_height(wide: usize, (width, height): (u32, u32)) -> usize {
    let h = (wide as f64 * f64::from(height) / f64::from(width.max(1)) / 2.0).round() as usize * 2;
    h.clamp(2, wide * 4)
}

/// Whether the picture `at` nanoseconds after the file's start is taken, the last taken at
/// `last`: the first one at or after the start, then each `interval` or more after the last.
/// Pictures before the start are ones an edit list leaves out, as ffmpeg does.
fn takes(at: i64, last: Option<i64>, interval: i64) -> bool {
    at >= 0 && last.is_none_or(|l| at.saturating_sub(l) >= interval)
}

/// One sheet being filled: its planes, full range, black where no picture is.
struct Sheet {
    luma: Vec<u8>,
    cb: Vec<u8>,
    cr: Vec<u8>,
    held: usize,
}

/// Makes the previews and their index.
fn make(o: &Options) -> Result<Index, Failure> {
    let limits = Limits::default();
    let opened = open_video(&o.input, o.stream, &limits)?;
    let height = o
        .height
        .unwrap_or_else(|| picture_height(o.width, opened.size));
    let (w, h) = (o.width, height);
    let (sw, sh) = sheet_size((w, h, o.columns, o.rows))?;
    let per_sheet = o.columns * o.rows;
    let blank = || Sheet {
        luma: vec![0; sw * sh],
        cb: vec![128; sw * sh / 4],
        cr: vec![128; sw * sh / 4],
        held: 0,
    };
    let mut sheet = blank();
    let (mut times, mut sheets) = (Vec::new(), 0_usize);
    // The time of the last picture taken, shared with what tells the decoder which to read.
    let last: Rc<Cell<Option<i64>>> = Rc::new(Cell::new(None));
    let (origin, interval, taken) = (opened.origin_ns, o.interval_ns, Rc::clone(&last));
    // Pictures shown before the file's start, which an edit list leaves out as ffmpeg does, are
    // never taken (`docs/observations/stills.md`).
    let want: Want =
        Rc::new(move |pts, _| takes(pts.saturating_sub(origin), taken.get(), interval));
    let full = opened.full_range;
    let mut take = |shown: Shown<'_>| -> Result<(), Failure> {
        if !want(shown.pts_ns, shown.waiting) {
            return Ok(());
        }
        let at = shown.pts_ns.saturating_sub(opened.origin_ns);
        last.set(Some(at));
        times.push(at as f64 / 1e9);
        let p = shown.view.planes().turned(opened.turn);
        let (luma_range, chroma_range) = if full {
            (Range::Same, Range::Same)
        } else {
            (Range::LumaToFull, Range::ChromaToFull)
        };
        let tile = sheet.held;
        let (col, row) = (tile % o.columns, tile / o.columns);
        let y = resize(&p.luma, p.size, (w, h), luma_range);
        place(&mut sheet.luma, sw, &y, w, (col * w, row * h));
        for (plane, out) in [(&p.cb, &mut sheet.cb), (&p.cr, &mut sheet.cr)] {
            let c = resize(plane, p.chroma_size, (w / 2, h / 2), chroma_range);
            place(out, sw / 2, &c, w / 2, (col * w / 2, row * h / 2));
        }
        sheet.held += 1;
        if sheet.held == per_sheet {
            write_sheet(
                &o.dir,
                sheets,
                &std::mem::replace(&mut sheet, blank()),
                (sw, sh),
                &limits,
            )?;
            sheets += 1;
        }
        Ok(())
    };
    let decoder = decode(
        &opened,
        Plan::Keyframes {
            every_ns: o.interval_ns,
            from_ns: opened.origin_ns,
        },
        (o.api, o.threads),
        &limits,
        &want,
        &mut take,
    )?;
    if times.is_empty() {
        // As Melete refuses ffmpeg's previews when it finds no keyframes.
        return Err(Failure::new(
            5,
            "no keyframe in the video stream could be decoded",
        ));
    }
    if sheet.held > 0 {
        write_sheet(&o.dir, sheets, &sheet, (sw, sh), &limits)?;
        sheets += 1;
    }
    Ok(Index {
        width: w,
        height: h,
        columns: o.columns,
        rows: o.rows,
        sheets,
        times,
        decoder,
    })
}

/// Copies a tile `width` samples wide into a plane `stride` samples wide at `(x, y)`.
fn place(plane: &mut [u8], stride: usize, tile: &[u8], width: usize, (x, y): (usize, usize)) {
    for (i, line) in tile.chunks(width.max(1)).enumerate() {
        let at = (y + i) * stride + x;
        if let Some(out) = plane.get_mut(at..at + line.len()) {
            out.copy_from_slice(line);
        }
    }
}

/// Encodes a sheet and writes it as `DIR/N.jpg`.
fn write_sheet(
    dir: &std::path::Path,
    n: usize,
    sheet: &Sheet,
    (sw, sh): (usize, usize),
    limits: &Limits,
) -> Result<(), Failure> {
    let size = |v: usize| {
        u16::try_from(v).map_err(|_| Failure::new(2, "sheets of at most 65535 pixels a side"))
    };
    let picture = Picture {
        width: size(sw)?,
        height: size(sh)?,
        luma: &sheet.luma,
        chroma: Some([&sheet.cb, &sheet.cr]),
    };
    let jpeg = pieria_jpeg::encode(&picture, &Settings { scale: SCALE }, limits)
        .map_err(crate::failure)?;
    std::fs::write(dir.join(format!("{n}.jpg")), jpeg)
        .map_err(|e| Failure::new(1, format!("can't write a sheet: {}", e.kind())))
}

#[cfg(test)]
mod tests;
