//! A picture subtitle laid on video of another size, for burning it in: its frame scaled to fit
//! inside the video's with its shape kept, centred across and on the bottom edge, as Melete
//! places picture subtitles over video it burns them into today (ffmpeg's `scale` with
//! `force_original_aspect_ratio=decrease`, then `overlay` at `(W-w)/2` and `H-h`): a disc's
//! 1920 × 1080 subtitles on a 1920 × 800 picture shrink rather than squash.
//!
//! Each rectangle is scaled by itself, as if with the transparent frame around it, so the
//! result is the whole frame scaled, cut to what each rectangle covers. Colours are scaled
//! multiplied by their alpha, so a rectangle's edges don't darken or fringe, with Catmull-Rom's
//! cubic, the picture shader's default filter, widened when shrinking so every source pixel
//! counts, up to [`MOST_WIDENED`] times.
//!
//! The work is bounded whatever a stream says: frames at most [`MOST_FRAME`] pixels across and
//! down, at most [`MOST_RECTS`] rectangles, at most `4 × MOST_WIDENED + 1` weights for each
//! pixel put out, and the second pass fed in strips of [`STRIP`] rows, so what is held between
//! the passes stays small even for a picture filling a 4K frame.

use pieria_core::{Error, Limit, Limits};

use super::{Picture, Rect};

/// A rectangle placed on the video: its colours multiplied by its alpha.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Placed {
    /// Its left edge, in the video's pixels from its left.
    pub x: u32,
    /// Its top edge, in the video's pixels from its top.
    pub y: u32,
    /// Its width in pixels.
    pub width: u32,
    /// Its height in pixels.
    pub height: u32,
    /// Its pixels, row by row from the top, four bytes each: red, green and blue multiplied by
    /// alpha, then alpha.
    pub rgba: Vec<u8>,
}

/// How the frame maps onto the video, across or down: the scaled frame's size, where it
/// starts, and the frame's own size.
#[derive(Debug, Clone, Copy)]
struct Axis {
    scaled: u32,
    offset: u32,
    frame: u32,
}

/// The largest frame taken, across or down: PGS and DVB code sizes in 16 bits, DVD's
/// sub-pictures in 12.
pub const MOST_FRAME: u32 = 65_535;

/// The most rectangles one picture may have: as many bitmaps as the GPU's burn-in takes.
pub const MOST_RECTS: usize = 4096;

/// The filter is widened at most this many times when shrinking: past it, a frame shrunk
/// further skips source pixels rather than taking more of them for each pixel put out.
pub const MOST_WIDENED: f64 = 16.0;

/// Rows put out by each strip of the second pass.
const STRIP: u32 = 64;

impl Axis {
    /// Source pixels for each pixel put out.
    fn step(self) -> f64 {
        f64::from(self.frame) / f64::from(self.scaled.max(1))
    }

    /// How much the filter is widened: as much as the frame shrinks, within [`MOST_WIDENED`].
    fn widen(self) -> f64 {
        self.step().clamp(1.0, MOST_WIDENED)
    }

    /// The pixels put out that a run of source pixels from `start`, `length` long, reaches
    /// through the filter: from and to, within the scaled frame.
    fn reach(self, start: u32, length: u32) -> (u32, u32) {
        if self.scaled == self.frame {
            // Not scaled: each pixel is its own, and its neighbours' weights are zero.
            return (start, start.saturating_add(length).min(self.scaled));
        }
        let step = self.step();
        let radius = RADIUS * self.widen();
        let scale = 1.0 / step;
        let from = ((f64::from(start) - radius) * scale).floor().max(0.0);
        let to = ((f64::from(start) + f64::from(length) + radius) * scale).ceil();
        (from as u32, (to as u32).min(self.scaled))
    }

    /// The weights of the source pixels from `first` for the pixel put out at `at`, with every
    /// source pixel of the frame in the sum that normalises them, so pixels outside a
    /// rectangle count as transparent.
    fn weights(self, at: u32) -> (u32, Vec<f32>) {
        let step = self.step();
        let widen = self.widen();
        let centre = (f64::from(at) + 0.5) * step;
        let radius = RADIUS * widen;
        let first = (centre - radius).floor().max(0.0) as u32;
        let last = ((centre + radius).ceil() as u32).min(self.frame);
        let raw: Vec<f64> = (first..last)
            .map(|i| catmull_rom((f64::from(i) + 0.5 - centre) / widen))
            .collect();
        let sum: f64 = raw.iter().sum();
        let sum = if sum.abs() < 1e-9 { 1.0 } else { sum };
        (first, raw.iter().map(|w| (w / sum) as f32).collect())
    }
}

/// Catmull-Rom's cubic reaches two pixels each way.
const RADIUS: f64 = 2.0;

/// Catmull-Rom's cubic (Mitchell and Netravali's B = 0, C = 1/2) at `x`.
fn catmull_rom(x: f64) -> f64 {
    let x = x.abs();
    if x < 1.0 {
        (1.5 * x - 2.5) * x * x + 1.0
    } else if x < 2.0 {
        ((-0.5 * x + 2.5) * x - 4.0) * x + 2.0
    } else {
        0.0
    }
}

/// A `frame` (width, height) scaled to fit inside `video` with its shape kept: across, then
/// down. A frame wider than the video for its height is as wide as the video; the other side
/// is the nearest whole number of pixels, at least one. Worked out in 128 bits, which no
/// product of four 32-bit sides overflows.
fn axes(frame: [u32; 2], video: [u32; 2]) -> [Axis; 2] {
    let [fw, fh] = frame.map(u128::from);
    let [vw, vh] = video.map(u128::from);
    let (sw, sh) = if vw * fh <= vh * fw {
        (vw, ((fh * vw * 2 + fw) / (fw * 2)).clamp(1, vh))
    } else {
        (((fw * vh * 2 + fh) / (fh * 2)).clamp(1, vw), vh)
    };
    let [sw, sh] = [sw, sh].map(|s| u32::try_from(s).unwrap_or(u32::MAX));
    [
        Axis {
            scaled: sw,
            offset: (video[0] - sw) / 2,
            frame: frame[0],
        },
        Axis {
            scaled: sh,
            offset: video[1] - sh,
            frame: frame[1],
        },
    ]
}

impl Picture {
    /// Its rectangles laid on video of `width` × `height`, its frame scaled to fit as the
    /// module says, each within `limits`: their pixels, and what scaling them holds at once,
    /// take at most one allocation together. Rectangles that cover nothing on the video are
    /// left out; a picture whose frame or video has no pixels has none. Refused: a frame past
    /// [`MOST_FRAME`] or more than [`MOST_RECTS`] rectangles.
    pub fn fitted(&self, width: u32, height: u32, limits: &Limits) -> Result<Vec<Placed>, Error> {
        if [self.width, self.height, width, height].contains(&0) {
            return Ok(Vec::new());
        }
        if self.width > MOST_FRAME || self.height > MOST_FRAME {
            return Err(Error::Invalid {
                at: 0,
                what: "a subtitle frame larger than 65,535 pixels",
            });
        }
        if self.rects.len() > MOST_RECTS {
            return Err(Error::TooLarge {
                at: 0,
                limit: Limit::Elements,
            });
        }
        let axes = axes([self.width, self.height], [width, height]);
        let mut held = 0_u64;
        let mut placed = Vec::new();
        for rect in &self.rects {
            if let Some(p) = fit(rect, axes, &mut held, limits)? {
                placed.push(p);
            }
        }
        Ok(placed)
    }
}

/// A rectangle's visible part in the frame: (x, width, y, height), or None if nothing of it
/// is in the frame or its pixels don't fill it.
fn visible(rect: &Rect, [across, down]: [Axis; 2]) -> Option<[u32; 4]> {
    let within = |start: u32, length: u32, axis: Axis| {
        let end = start.saturating_add(length).min(axis.frame);
        (start < end).then(|| (start, end - start))
    };
    let (x, w) = within(rect.x, rect.width, across)?;
    let (y, h) = within(rect.y, rect.height, down)?;
    let fills = rect.pixels.len() as u64 == u64::from(rect.width) * u64::from(rect.height);
    fills.then_some([x, w, y, h])
}

/// One rectangle scaled onto the video, counted in `held` against `limits` with what scaling
/// it holds at once: the weights of its columns and one strip's rows between the passes.
fn fit(
    rect: &Rect,
    [across, down]: [Axis; 2],
    held: &mut u64,
    limits: &Limits,
) -> Result<Option<Placed>, Error> {
    let Some([x, w, y, h]) = visible(rect, [across, down]) else {
        return Ok(None);
    };
    let (x0, x1) = across.reach(x, w);
    let (y0, y1) = down.reach(y, h);
    if x0 >= x1 || y0 >= y1 {
        return Ok(None);
    }
    let (out_w, out_h) = (x1 - x0, y1 - y0);
    let bytes = u64::from(out_w) * u64::from(out_h) * 4;
    let taps = (4.0 * MOST_WIDENED) as u64 + 2;
    let columns = u64::from(out_w) * (taps * 4 + 32);
    // A strip of rows put out reaches this many source rows, four floats a pixel.
    let strip_rows = ((f64::from(STRIP) * down.step()).ceil() as u64 + taps).min(u64::from(h));
    let between = u64::from(out_w) * strip_rows * 16;
    *held = held.saturating_add(bytes);
    limits.allocation(held.saturating_add(columns).saturating_add(between), 0)?;
    let colours: Vec<[f32; 4]> = rect.palette.iter().map(|&c| premultiplied(c)).collect();
    let width = rect.width as usize;
    let pixel = |col: u32, row: u32| -> [f32; 4] {
        let at = (row as usize) * width + col as usize;
        rect.pixels
            .get(at)
            .and_then(|&i| colours.get(usize::from(i)).copied())
            .unwrap_or_default()
    };
    let columns: Vec<(u32, Vec<f32>)> = (x0..x1).map(|u| across.weights(u)).collect();
    let mut rgba = Vec::with_capacity(bytes as usize);
    let mut from = y0;
    while from < y1 {
        let to = from.saturating_add(STRIP).min(y1);
        let rows: Vec<(u32, Vec<f32>)> = (from..to).map(|v| down.weights(v)).collect();
        // The source rows of the rectangle this strip reaches.
        let lo = rows.iter().map(|r| r.0).min().unwrap_or(y).max(y);
        let hi = rows
            .iter()
            .map(|(first, ws)| first.saturating_add(ws.len() as u32))
            .max()
            .unwrap_or(y)
            .min(y + h);
        let mut across_rows = vec![[0.0_f32; 4]; out_w as usize * hi.saturating_sub(lo) as usize];
        // Across: each source row of the strip's reach, to the columns put out. The visible
        // part starts at the rectangle's own corner; only its right and bottom are cut.
        for (row, line) in (lo..).zip(across_rows.chunks_mut(out_w as usize)) {
            for (out, (first, weights)) in line.iter_mut().zip(&columns) {
                *out = sum(weights, *first, x, w, |i| pixel(i - x, row - y));
            }
        }
        // Down: each column put out, from those rows.
        for (first, weights) in &rows {
            for c in 0..out_w as usize {
                let value = sum(weights, *first, lo, hi.saturating_sub(lo), |i| {
                    across_rows
                        .get((i - lo) as usize * out_w as usize + c)
                        .copied()
                        .unwrap_or_default()
                });
                rgba.extend(quantised(value));
            }
        }
        from = to;
    }
    Ok(Some(Placed {
        x: across.offset + x0,
        y: down.offset + y0,
        width: out_w,
        height: out_h,
        rgba,
    }))
}

/// The weighted sum of the pixels `get` gives, for weights from source pixel `first` on; only
/// pixels from `start`, `length` long, have colour, the rest being transparent.
fn sum(
    weights: &[f32],
    first: u32,
    start: u32,
    length: u32,
    get: impl Fn(u32) -> [f32; 4],
) -> [f32; 4] {
    let mut total = [0.0_f32; 4];
    for (i, w) in (first..).zip(weights) {
        if i < start || i >= start + length {
            continue;
        }
        let p = get(i);
        for (t, c) in total.iter_mut().zip(p) {
            *t += w * c;
        }
    }
    total
}

/// A straight-alpha colour with its colours multiplied by its alpha, 0 to 255.
fn premultiplied([r, g, b, a]: [u8; 4]) -> [f32; 4] {
    let alpha = f32::from(a);
    let times = |c: u8| f32::from(c) * alpha / 255.0;
    [times(r), times(g), times(b), alpha]
}

/// A scaled colour as bytes: alpha to the nearest within 0 to 255, then each colour within 0
/// and that alpha, as the cubic's lobes can overshoot either way.
fn quantised([r, g, b, a]: [f32; 4]) -> [u8; 4] {
    let alpha = a.round().clamp(0.0, 255.0);
    let colour = |c: f32| c.round().clamp(0.0, alpha) as u8;
    [colour(r), colour(g), colour(b), alpha as u8]
}

#[cfg(test)]
mod tests;
