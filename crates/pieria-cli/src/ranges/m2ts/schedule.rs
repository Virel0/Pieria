//! A schedule proposes times for a regular transport. It makes no claim
//! about unseen pictures. Each requested interval must prove its own IDRs,
//! complete presentation order and soundtrack before anything is written.
use super::*;
use pieria_ts::{AvcMap, avc_window};

const BLOCK: usize = 192 * 1024;
const LIMIT: usize = 64 * BLOCK;
const STEP: usize = BLOCK / 4;
const SECOND: i64 = 90_000;
const DAY: i64 = 86_400 * SECOND;

#[derive(serde::Serialize)]
pub(in super::super) struct Schedule {
    schema: u32,
    starts_ns: Vec<i64>,
    end_ns: i64,
}

struct Opening {
    size: u64,
    tables: AvcMap,
    config: Config,
    origin: i64,
    video: i64,
    audio: i64,
    step: i64,
    delay: i64,
}

fn read(source: &impl Source, at: u64, count: usize) -> Result<Vec<u8>, Error> {
    let mut data = vec![0; count];
    read_exact_at(source, at, &mut data)?;
    Ok(data)
}

fn dts(p: &Payload) -> Result<i64, Error> {
    p.dts
        .or(p.pts)
        .and_then(|t| t.try_into().ok())
        .ok_or_else(unsupported)
}

impl Opening {
    fn new(
        source: &impl Source,
        limits: &Limits,
        blocks: usize,
    ) -> Result<(Self, Vec<Payload>), Error> {
        let size = source
            .size()
            .filter(|&n| n > LIMIT as u64 && n <= 64 << 30 && n.is_multiple_of(192))
            .ok_or_else(unsupported)?;
        let bytes = read(source, 0, blocks * BLOCK)?;
        let (tables, [frames, audio]) = avc_window(&bytes, limits, true, false)?;
        let first = frames.first().ok_or_else(unsupported)?;
        let video = pts(first)?;
        let audio = pts(audio.first().ok_or_else(unsupported)?)?;
        let origin = audio.min(video);
        let (_, step) = format(&pieria_probe::probe(&bytes, limits)?)?;
        let delay = video - dts(first)?;
        let config = Config::new(&first.data, limits)?;
        if video.abs_diff(audio) > 1920
            || !(0..=16 * step).contains(&delay)
            || !config.picture(&first.data, limits)?.0
        {
            return Err(unsupported());
        }
        Ok((
            Self {
                size,
                tables,
                config,
                origin,
                video,
                audio,
                step,
                delay,
            },
            frames,
        ))
    }

    // Search by decode time, which remains ordered in streams with B pictures.
    // One second of lead permits a table repeat and a packed audio PES.
    fn offset(&self, source: &impl Source, start: i64) -> Result<u64, Error> {
        if start <= SECOND {
            return Ok(0);
        }
        let target = self.origin + start - self.delay - SECOND;
        let (mut lo, mut hi) = (0, self.size.div_ceil(STEP as u64));
        for _ in 0..22 {
            if hi - lo <= 1 {
                return Ok(lo * STEP as u64);
            }
            let mid = (lo + hi) / 2;
            let at = mid * STEP as u64;
            let count =
                usize::try_from((self.size - at).min(BLOCK as u64)).map_err(|_| unsupported())?;
            // A few packets suffice for small pictures. Extend only when
            // the search lands in the middle of a larger video PES.
            let prefix = count.min(32 * 192);
            let mut clock = self.tables.clock(&read(source, at, prefix)?)?;
            if clock.is_none() && count > prefix {
                let rest = read(source, at + prefix as u64, count - prefix)?;
                clock = self.tables.clock(&rest)?;
            }
            if clock.is_some_and(|t| i64::try_from(t).is_ok_and(|t| t <= target)) {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        Err(unsupported())
    }

    fn tracks(
        &self,
        source: &impl Source,
        limits: &Limits,
        start: i64,
        end: Option<i64>,
    ) -> Result<[Vec<Payload>; 2], Error> {
        let at = self.offset(source, start)?;
        let mut bytes = Vec::new();
        while bytes.len() < LIMIT {
            let pos = at + bytes.len() as u64;
            if pos == self.size {
                break;
            }
            let count =
                usize::try_from((self.size - pos).min(STEP as u64)).map_err(|_| unsupported())?;
            let next = read(source, pos, count)?;
            let clock = self.tables.clock(&next)?;
            bytes.extend_from_slice(&next);
            if end.zip(clock).is_some_and(|(to, t)| {
                i64::try_from(t).is_ok_and(|t| t >= self.origin + to + SECOND / 2)
            }) {
                break;
            }
        }
        let last = at + bytes.len() as u64 == self.size;
        if end.is_none() && !last {
            return Err(unsupported());
        }
        let (map, tracks) = avc_window(&bytes, limits, at == 0, last)?;
        if map != self.tables {
            return Err(unsupported());
        }
        Ok(tracks)
    }

    fn end(&self, frames: &[Payload]) -> Result<i64, Error> {
        let latest = frames.iter().try_fold(0, |n, p| pts(p).map(|t| n.max(t)))?;
        let end = latest - self.origin + self.step;
        if !(1..=DAY).contains(&end) || (latest - self.video) % self.step != 0 {
            return Err(unsupported());
        }
        Ok(end)
    }
}

pub(in super::super) fn schedule(source: &impl Source, limits: &Limits) -> Result<Schedule, Error> {
    let (head, frames) = Opening::new(source, limits, 32)?;
    let (mut last, mut period) = (head.video, None);
    for (i, p) in frames.iter().enumerate() {
        let expected = head.video + i64::try_from(i).map_err(|_| unsupported())? * head.step;
        if dts(p)? != expected - head.delay {
            return Err(unsupported());
        }
        if head.config.picture(&p.data, limits)?.0 && i != 0 {
            if pts(p)? != expected || *period.get_or_insert(expected - last) != expected - last {
                return Err(unsupported());
            }
            last = expected;
        }
    }
    let period = period
        .filter(|p| (SECOND / 4..=12 * SECOND).contains(p))
        .ok_or_else(unsupported)?;
    let tail = read(source, head.size - (8 * BLOCK) as u64, 8 * BLOCK)?;
    let (tables, [tail, _]) = avc_window(&tail, limits, false, true)?;
    let end = head.end(&tail)?;
    if head.tables != tables || end <= last - head.origin {
        return Err(unsupported());
    }
    let mut starts_ns = Vec::new();
    let mut time = head.video - head.origin;
    while time < end {
        if starts_ns.len() >= 32768 {
            return Err(unsupported());
        }
        starts_ns.push(ns(time));
        time += period;
    }
    Ok(Schedule {
        schema: 1,
        starts_ns,
        end_ns: ns(end),
    })
}

fn ticks(time: i64) -> Result<i64, Error> {
    if !(1..=ns(DAY)).contains(&time) {
        return Err(unsupported());
    }
    let ticks = (time * 9 + 99999) / 100000;
    (ns(ticks) == time).then_some(ticks).ok_or_else(unsupported)
}

pub(in super::super) fn window(
    source: &impl Source,
    limits: &Limits,
    from: Option<i64>,
    to: Option<i64>,
) -> Result<Vec<u8>, Error> {
    let start = from.map(ticks).transpose()?.unwrap_or(0);
    let stop = to.map(ticks).transpose()?;
    if stop.is_some_and(|e| !(1..=15 * SECOND).contains(&(e - start))) {
        return Err(unsupported());
    }
    // Keep a larger opening available for slow table repeats or packed
    // audio. A host read error cannot be retried on this pipe.
    let (head, _) = match Opening::new(source, limits, 1) {
        Err(Error::Unsupported { .. }) => Opening::new(source, limits, 8)?,
        result => result?,
    };
    if from.is_some() && start <= head.video - head.origin {
        return Err(unsupported());
    }
    let [mut frames, audio] = head.tracks(source, limits, start, stop)?;
    let first = if start == 0 {
        head.video
    } else {
        head.origin + start
    };
    let end = match stop {
        Some(e) => e,
        None => head.end(&frames)?,
    };
    let duration = end + head.origin - first;
    if !(1..=15 * SECOND).contains(&duration)
        || duration % head.step != 0
        || (first - head.video) % head.step != 0
    {
        return Err(unsupported());
    }
    let count = usize::try_from(duration / head.step).map_err(|_| unsupported())?;
    let at = frames
        .iter()
        .position(|p| pts(p) == Ok(first))
        .ok_or_else(unsupported)?;
    if at + count > frames.len() {
        return Err(unsupported());
    }
    if stop.is_some() {
        let next = frames.get(at + count).ok_or_else(unsupported)?;
        if pts(next)? != first + duration
            || dts(next)? != first + duration - head.delay
            || !head.config.picture(&next.data, limits)?.0
        {
            return Err(unsupported());
        }
    } else if at + count != frames.len() {
        return Err(unsupported());
    }
    let group = frames.drain(at..at + count).collect();
    let (mut samples, record, _) = pictures(group, first, head.step, limits)?;
    if record != head.config.record || samples.first().is_none_or(|v| v.dts != -head.delay) {
        return Err(unsupported());
    }
    for s in &mut samples {
        s.pts += first - head.origin;
        s.dts += first - head.origin;
    }
    let audio_start = pts(audio.first().ok_or_else(unsupported)?)?;
    if (audio_start - head.audio) % 1920 != 0 || audio_start > head.origin + start + 1919 {
        return Err(unsupported());
    }
    soundtrack(&mut samples, audio, head.origin, start, end, stop.is_none())?;
    samples.sort_by_key(|s| s.dts);
    emit(samples, record, from, to)
}
