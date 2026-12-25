//! MPEG-2 video cut into its frames. A program stream cuts video into packets anywhere, and gives
//! a time only to some: to the first picture whose start code begins in the packet (ITU-T
//! H.222.0, 2.4.3.7). The others' times are counted from those, in the order the frames are shown.

use std::ops::ControlFlow;

use pieria_core::{Error, Limits, Source};
use pieria_headers::mpeg2;

use super::{ProgramStream, chunks, clock};

mod splitter;

use splitter::{Coded, SEQUENCE, Splitter, next_code};

/// The most frames held for the time of the one shown after them, more than the B-pictures any
/// encoder puts in a row.
const HELD: usize = 64;
/// The most of their bytes held, far more than such a run takes at any rate MPEG-2 allows.
const HELD_BYTES: usize = 32 << 20;

/// One coded frame, or both fields of one coded as two pictures, with the sequence and group
/// headers before it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Picture {
    /// Where the packet its picture header starts in starts in the file.
    pub offset: u64,
    /// When it's shown, in ticks of the timeline: as its packet says, or counted from the
    /// nearest frame whose packet does. None where no frame yet had a time.
    pub pts: Option<i64>,
    /// When it's decoded, where its packet says and it differs.
    pub dts: Option<i64>,
    /// Whether it's an I-picture, or a frame whose first field is one.
    pub keyframe: bool,
    /// Its bytes.
    pub data: Vec<u8>,
}

impl Picture {
    /// Whether decoding can start at it: a keyframe with a sequence header before it.
    fn starts_decoding(&self) -> bool {
        self.keyframe && matches!(next_code(&self.data, 0), Some((_, SEQUENCE)))
    }

    /// Says to stop at a frame shown over a second after `from`, as no frame stored after it is
    /// shown before that.
    fn shown_long_after(&self, from: i64) -> ControlFlow<()> {
        match self.pts {
            Some(pts) if pts > from.saturating_add(90_000) => ControlFlow::Break(()),
            _ => ControlFlow::Continue(()),
        }
    }
}

/// Calls `each` with every frame of the MPEG-2 video stream `id`, in decoding order, until the
/// file ends or `each` says to stop. What comes before the first header is left out. A frame can
/// take up to `limits`' allocation.
pub fn each_picture<S: Source + ?Sized>(
    source: &S,
    ps: &ProgramStream,
    id: u16,
    limits: &Limits,
    mut each: impl FnMut(Picture) -> Result<ControlFlow<()>, Error>,
) -> Result<(), Error> {
    pictures((source, ps, id), (0, Kept::Whole), limits, &mut |p, _| {
        each(p)
    })
}

/// [`each_picture`], each frame's data cut short after its picture headers: for its time and
/// kind alone.
pub fn each_picture_header<S: Source + ?Sized>(
    source: &S,
    ps: &ProgramStream,
    id: u16,
    limits: &Limits,
    mut each: impl FnMut(Picture) -> Result<ControlFlow<()>, Error>,
) -> Result<(), Error> {
    pictures((source, ps, id), (0, Kept::Headers), limits, &mut |p, _| {
        each(p)
    })
}

/// [`each_picture`] from near `from`, in ticks of the timeline: far enough before it that a
/// keyframe with a sequence header, shown at or before it, comes first, or from the start of the
/// file.
pub fn each_picture_from<S: Source + ?Sized>(
    source: &S,
    ps: &ProgramStream,
    id: u16,
    from: i64,
    limits: &Limits,
    mut each: impl FnMut(Picture) -> Result<ControlFlow<()>, Error>,
) -> Result<(), Error> {
    let mut before = BEFORE;
    let start = loop {
        let start = clock::before(source, &ps.pieces, from.saturating_sub(before))?;
        if start == 0 || decodes_by((source, ps, id), start, from, limits)? {
            break start;
        }
        before = before.saturating_mul(4);
    };
    pictures(
        (source, ps, id),
        (start, Kept::Whole),
        limits,
        &mut |p, _| each(p),
    )
}

/// [`each_picture`] from the first pack at or after byte `start` of the file, as
/// [`keyframe_before`] gives one.
pub fn each_picture_at<S: Source + ?Sized>(
    source: &S,
    ps: &ProgramStream,
    id: u16,
    start: u64,
    limits: &Limits,
    mut each: impl FnMut(Picture) -> Result<ControlFlow<()>, Error>,
) -> Result<(), Error> {
    pictures(
        (source, ps, id),
        (start, Kept::Whole),
        limits,
        &mut |p, _| each(p),
    )
}

/// The time of the last keyframe with a sequence header shown at or before `from`, in ticks of the
/// timeline, and a byte of the file at most some seconds before it from which [`each_picture_at`]
/// gives it, and all after it, the times [`each_picture`] does. None where there is no such
/// keyframe.
pub fn keyframe_before<S: Source + ?Sized>(
    source: &S,
    ps: &ProgramStream,
    id: u16,
    from: i64,
    limits: &Limits,
) -> Result<Option<(u64, i64)>, Error> {
    let mut before = BEFORE;
    loop {
        let start = clock::before(source, &ps.pieces, from.saturating_sub(before))?;
        let mut found = None;
        pictures(
            (source, ps, id),
            (start, Kept::Headers),
            limits,
            &mut |p, sure| {
                let Some(pts) = p.pts else {
                    return Ok(ControlFlow::Continue(()));
                };
                if (sure || start == 0) && pts <= from && p.starts_decoding() {
                    found = Some((start, pts));
                }
                Ok(p.shown_long_after(from))
            },
        )?;
        if found.is_some() || start == 0 {
            return Ok(found);
        }
        before = before.saturating_mul(4);
    }
}

/// How long before the time asked for a seek starts reading: 5 seconds, several times what
/// groups of pictures last.
const BEFORE: i64 = 5 * 90_000;

/// Whether a stream read from byte `start` has a keyframe decoding can start at, shown at or
/// before `from`, ahead of any frame shown a second after it.
fn decodes_by<S: Source + ?Sized>(
    video: (&S, &ProgramStream, u16),
    start: u64,
    from: i64,
    limits: &Limits,
) -> Result<bool, Error> {
    let mut found = false;
    pictures(video, (start, Kept::Headers), limits, &mut |p, _| {
        let Some(pts) = p.pts else {
            return Ok(ControlFlow::Continue(()));
        };
        found = pts <= from && p.starts_decoding();
        Ok(if found {
            ControlFlow::Break(())
        } else {
            p.shown_long_after(from)
        })
    })?;
    Ok(found)
}

/// How much of each frame's data is kept.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Kept {
    Whole,
    Headers,
}

/// Cuts the stream `id` of `ps` in `source` into frames from byte `start` on, keeping of each
/// what's asked for.
fn pictures<S: Source + ?Sized>(
    (source, ps, id): (&S, &ProgramStream, u16),
    (start, kept): (u64, Kept),
    limits: &Limits,
    each: &mut Each<'_>,
) -> Result<(), Error> {
    let mut splitter = Splitter::default();
    let mut run = Run::default();
    let mut stopped = false;
    chunks(source, ps, id, start, |chunk| {
        let held = splitter.data.len().saturating_add(chunk.data.len());
        limits.allocation(held as u64, chunk.offset)?;
        let marks = splitter.marks.len().saturating_add(1);
        limits.elements(marks as u64, chunk.offset)?;
        splitter.push(chunk);
        while let Some(coded) = splitter.next(false) {
            if run.take(coded, each)?.is_break() {
                stopped = true;
                return Ok(ControlFlow::Break(()));
            }
        }
        if kept == Kept::Headers {
            splitter.drop_slices();
        }
        Ok(ControlFlow::Continue(()))
    })?;
    if stopped {
        return Ok(());
    }
    if let Some(coded) = splitter.next(true)
        && run.take(coded, each)?.is_break()
    {
        return Ok(());
    }
    let _ = run.finish(each)?;
    Ok(())
}

/// The frames since the last one others are decoded from, that one first. It's shown after the
/// B-pictures that follow it, so its time can come from theirs.
#[derive(Default)]
struct Run {
    /// A field whose frame's other field may come next.
    field: Option<Coded>,
    /// The next frame's time and decoding time, which came with a field before it.
    passed: Option<(i64, Option<i64>)>,
    /// Each with the fields it's shown for, and whether its time is sure.
    held: Vec<(Coded, i64, bool)>,
    /// How many bytes those are.
    bytes: usize,
    /// Frames per second, and whether every frame is progressive, as the last sequence says.
    rate: Option<(u32, u32)>,
    progressive: bool,
    /// When the next frame is shown: a stated time, and the fields shown since.
    next: Option<(i64, i64)>,
    /// Whether that was counted on from a stated time at a known rate. Read from midway, the first
    /// frames may have theirs counted back from a later one's, or not at all before the first
    /// sequence header.
    sure: bool,
}

/// Takes a frame, and whether its time is the one a reading from the file's start gives it.
type Each<'a> = dyn FnMut(Picture, bool) -> Result<ControlFlow<()>, Error> + 'a;

impl Run {
    /// Takes the next picture, giving `each` those whose times it settles.
    fn take(&mut self, mut coded: Coded, each: &mut Each<'_>) -> Result<ControlFlow<()>, Error> {
        if let Some((pts, dts)) = self.passed.take()
            && coded.picture.pts.is_none()
        {
            (coded.picture.pts, coded.picture.dts) = (Some(pts), dts);
        }
        if let Some(mut first) = self.field.take() {
            if first.pairs_with(&coded) {
                first.picture.data.extend_from_slice(&coded.picture.data);
                self.second_field(&mut first.picture, &coded);
                return self.frame(first, 2, each);
            }
            if self.frame(first, 1, each)?.is_break() {
                return Ok(ControlFlow::Break(()));
            }
        }
        // Only a picture with a sequence header before it has one to read.
        if let Some((_, SEQUENCE)) = next_code(&coded.picture.data, 0)
            && let Ok(Some(s)) = mpeg2::find_sequence(&coded.picture.data)
        {
            if s.frame_rate.is_some()
                && s.frame_rate != self.rate
                && self.new_rate(each)?.is_break()
            {
                return Ok(ControlFlow::Break(()));
            }
            self.rate = s.frame_rate.or(self.rate);
            self.progressive = s.progressive_sequence == Some(true);
        }
        if coded.is_field() {
            self.field = Some(coded);
            return Ok(ControlFlow::Continue(()));
        }
        // How long it's shown (ITU-T H.262, 6.3.10): in a progressive sequence once, twice or
        // three times over; otherwise its two fields, and the first again.
        let fields = match (self.progressive, coded.repeat, coded.top_first) {
            (_, false, _) => 2,
            (true, true, false) => 4,
            (true, true, true) => 6,
            (false, true, _) => 3,
        };
        self.frame(coded, fields, each)
    }

    /// Takes the time that came with `second`, the other field of the frame `first`: a field after
    /// the frame's, or, as ffmpeg's muxer counts both fields as one, that of the frame after them
    /// that starts in the same packet.
    fn second_field(&mut self, first: &mut Picture, second: &Coded) {
        let Some(time) = second.picture.pts else {
            return;
        };
        let field = ticks(1, self.rate);
        let own = match first.pts {
            Some(pts) => time.abs_diff(pts.saturating_add(field)) <= field.unsigned_abs() / 2,
            None => !second.shared,
        };
        if own {
            first.pts = first.pts.or(Some(time.saturating_sub(field)));
        } else if second.shared {
            self.passed = Some((time, second.picture.dts));
        }
    }

    /// Settles the frames before a new rate at theirs, and counts on from after them.
    fn new_rate(&mut self, each: &mut Each<'_>) -> Result<ControlFlow<()>, Error> {
        let flow = self.settle(each)?;
        self.next = self
            .next
            .map(|(from, since)| (from.saturating_add(ticks(since, self.rate)), 0));
        Ok(flow)
    }

    fn frame(
        &mut self,
        coded: Coded,
        fields: i64,
        each: &mut Each<'_>,
    ) -> Result<ControlFlow<()>, Error> {
        let own = coded.picture.data.len();
        let bytes = self.bytes.saturating_add(own);
        let ends = coded.kind != 3 || self.held.len() >= HELD || bytes > HELD_BYTES;
        if ends && self.settle(each)?.is_break() {
            return Ok(ControlFlow::Break(()));
        }
        self.bytes = self.bytes.saturating_add(own);
        self.held.push((coded, fields, false));
        Ok(ControlFlow::Continue(()))
    }

    /// Works out the held frames' times and gives them to `each`.
    fn settle(&mut self, each: &mut Each<'_>) -> Result<ControlFlow<()>, Error> {
        // The order they're shown in: the B-pictures, then the frame before them.
        let first_is_b = self.held.first().is_some_and(|(c, ..)| c.kind == 3);
        let count = self.held.len();
        let shown = |i: usize| if first_is_b { i } else { (i + 1) % count };
        if self.next.is_none() {
            // The first time there is, less the fields shown before it.
            let mut before = 0;
            for (coded, fields, _) in (0..count).filter_map(|i| self.held.get(shown(i))) {
                if let Some(pts) = coded.picture.pts {
                    self.next = Some((pts, -before));
                    break;
                }
                before += fields;
            }
        }
        for i in 0..count {
            let Some((coded, fields, sure)) = self.held.get_mut(shown(i)) else {
                continue;
            };
            *sure = self.sure || coded.picture.pts.is_some();
            if let Some(pts) = coded.picture.pts {
                self.next = Some((pts, 0));
                self.sure = self.rate.is_some();
            }
            if let Some((from, since)) = &mut self.next {
                coded.picture.pts = Some(from.saturating_add(ticks(*since, self.rate)));
                *since += *fields;
            }
        }
        self.bytes = 0;
        for (coded, _, sure) in self.held.drain(..) {
            if each(coded.picture, sure)?.is_break() {
                return Ok(ControlFlow::Break(()));
            }
        }
        Ok(ControlFlow::Continue(()))
    }

    fn finish(&mut self, each: &mut Each<'_>) -> Result<ControlFlow<()>, Error> {
        if let Some(field) = self.field.take()
            && self.frame(field, 1, each)?.is_break()
        {
            return Ok(ControlFlow::Break(()));
        }
        self.settle(each)
    }
}

/// How many 90 kHz ticks `fields` fields take, two to a frame, at `rate` frames a second, to the
/// nearest; none where the rate isn't known.
fn ticks(fields: i64, rate: Option<(u32, u32)>) -> i64 {
    let Some((n, d)) = rate.filter(|r| r.0 > 0) else {
        return 0;
    };
    let (n, d) = (i128::from(n), i128::from(d));
    let ticks = (i128::from(fields) * 90_000 * d + n).div_euclid(2 * n);
    i64::try_from(ticks).unwrap_or(0)
}

#[cfg(test)]
mod tests;
