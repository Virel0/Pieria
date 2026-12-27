//! A schedule proposes times for a regular transport. It makes no claim
//! about unseen pictures. Each requested interval must prove its own IDRs,
//! complete presentation order and soundtrack before anything is written.
use super::*;
use pieria_ts::WindowMap;
impl Mode {
    fn tracks(
        self,
        bytes: &[u8],
        limits: &Limits,
        first: bool,
        last: bool,
    ) -> Result<(WindowMap, [Vec<Payload>; 2]), Error> {
        match self {
            Mode::Avc => pieria_ts::avc_window(bytes, limits, first, last),
            Mode::Hevc => pieria_ts::hevc_window(bytes, limits, first, last),
        }
    }
}

const BLOCK: usize = 192 * 1024;
const LIMIT: usize = 64 * BLOCK;
const STEP: usize = BLOCK / 4;
// A host read carries at most 256 KiB. Check clocks on the original
// 48 KiB boundaries even when several steps travel together.
const BATCH: usize = 5 * STEP;
const SECOND: i64 = 90_000;
const DAY: i64 = 86_400 * SECOND;

#[derive(serde::Serialize)]
pub(in super::super) struct Schedule {
    schema: u32,
    starts_ns: Vec<i64>,
    end_ns: i64,
}

enum Hint {
    Clock(i64, u64),
    End,
    Budget,
}

struct Opening {
    size: u64,
    tables: WindowMap,
    mode: Mode,
    config: Config,
    origin: i64,
    video: i64,
    audio: i64,
    clock: Clock,
    channels: u8,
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

fn size(source: &impl Source) -> Result<u64, Error> {
    source
        .size()
        .filter(|&n| n > LIMIT as u64 && n <= 64 << 30 && n.is_multiple_of(192))
        .ok_or_else(unsupported)
}

fn extend(source: &impl Source, bytes: &mut Vec<u8>, at: u64, count: usize) -> Result<(), Error> {
    let before = bytes.len();
    bytes.resize(before + count, 0);
    read_exact_at(source, at, bytes.get_mut(before..).ok_or_else(unsupported)?)
}

impl Opening {
    fn parse(
        size: u64,
        bytes: &[u8],
        limits: &Limits,
        mode: Mode,
    ) -> Result<(Self, Vec<Payload>), Error> {
        let (tables, [frames, audio]) = mode.tracks(bytes, limits, true, false)?;
        let first = frames.first().ok_or_else(unsupported)?;
        let video = pts(first)?;
        let audio = pts(audio.first().ok_or_else(unsupported)?)?;
        let origin = audio.min(video);
        let (_, clock, channels) = format(&pieria_probe::probe(bytes, limits)?, first, mode)?;
        let config = Config::new(mode, &first.data, limits)?;
        if video.abs_diff(audio) > 1920 || !config.picture(&first.data, limits)?.0 {
            return Err(unsupported());
        }
        Ok((
            Self {
                size,
                tables,
                mode,
                config,
                origin,
                video,
                audio,
                clock,
                channels,
            },
            frames,
        ))
    }

    // A large picture can fill an entire probe. Missing a PES start
    // says nothing about its time. Look ahead under the same total search
    // budget, without accepting the scanned bytes as a verified cut.
    fn hint(&self, source: &impl Source, mut at: u64, budget: &mut usize) -> Result<Hint, Error> {
        let mut left = 8 * BLOCK;
        while left > 0 && at < self.size {
            let batch = if left == 8 * BLOCK { STEP } else { BATCH };
            let count = batch.min(left).min(
                usize::try_from((self.size - at).min(BATCH as u64)).map_err(|_| unsupported())?,
            );
            let Some(remaining) = budget.checked_sub(count) else {
                return Ok(Hint::Budget);
            };
            *budget = remaining;
            let bytes = read(source, at, count)?;
            // Remember the step containing the clock. The probe
            // itself may start deep inside the preceding picture.
            for step in bytes.chunks(STEP) {
                if let Some(time) = self.tables.clock(step)? {
                    return Ok(Hint::Clock(
                        time.try_into().map_err(|_| unsupported())?,
                        at / STEP as u64,
                    ));
                }
                at += step.len() as u64;
            }
            left -= count;
        }
        if at < self.size {
            return Err(unsupported());
        }
        Ok(Hint::End)
    }

    // Search by decode time, which remains ordered in streams with B pictures.
    // One second of lead permits a table repeat and a packed audio PES.
    fn offset(&self, source: &impl Source, start: i64) -> Result<u64, Error> {
        if start <= SECOND {
            return Ok(0);
        }
        let target = self.origin + start - (self.video - self.clock.decode(0)) - SECOND;
        let (mut lo, mut hi) = (0, self.size.div_ceil(STEP as u64));
        // A dense burst can fill the whole window before the next IDR
        // or the last audio packet. Keep an observed clock with at least
        // 1/12 s of lead and the upper bound at which we first found it.
        // The lead is only a hint. The cut must still prove both tables,
        // both boundaries and the full soundtrack in one packet window.
        let mut shorter: Option<(u64, u64)> = None;
        let mut budget = 22 * BLOCK;
        let latest = target + SECOND - SECOND / 12;
        let slot = self.clock.slot(self.origin + start)?;
        let requested = self.clock.decode(slot);
        for step in 0..22 {
            if hi - lo <= 1 {
                let Some((mut best, mut upper)) = shorter else {
                    return Ok(lo * STEP as u64);
                };
                // Prefer the full second of history unless we can save at
                // least one MiB. Test that threshold first if necessary.
                let minimum = lo + (1024 * 1024_u64).div_ceil(STEP as u64);
                for _ in step..22 {
                    if upper <= minimum {
                        break;
                    }
                    let pos = if best < minimum {
                        minimum
                    } else {
                        // Bisect the remaining bracket. Limit each jump to
                        // one probe span and stop within one step of the bound.
                        let gap = upper - best;
                        if gap <= 1 {
                            break;
                        }
                        best + (gap / 2).min((8 * BLOCK / STEP) as u64)
                    };
                    match self.hint(source, pos * STEP as u64, &mut budget)? {
                        // At the requested decode clock, keep a preceding
                        // step for repeated tables. At the clock immediately
                        // before it, use the step containing that picture.
                        Hint::Clock(t, found) if t == requested => {
                            best = best.max(found.saturating_sub(1));
                            break;
                        }
                        Hint::Clock(t, found) if t == self.clock.decode(slot - 1) => {
                            best = found;
                            break;
                        }
                        Hint::Clock(t, _) if t > target && t < requested => best = pos,
                        Hint::Clock(..) | Hint::End => upper = pos,
                        Hint::Budget => break,
                    }
                }
                return Ok(if best >= minimum { best } else { lo } * STEP as u64);
            }
            let mid = (lo + hi) / 2;
            let at = mid * STEP as u64;
            match self.hint(source, at, &mut budget)? {
                Hint::Budget => {
                    return shorter
                        .map(|(pos, _)| pos * STEP as u64)
                        .ok_or_else(unsupported);
                }
                Hint::End => hi = mid,
                Hint::Clock(t, _) if t <= target => lo = mid,
                Hint::Clock(t, _) => {
                    if t <= latest && shorter.is_none() {
                        shorter = Some((mid, hi));
                    }
                    hi = mid;
                }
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
        mut bytes: Vec<u8>,
    ) -> Result<[Vec<Payload>; 2], Error> {
        let at = self.offset(source, start)?;
        // A cut at offset zero can consume the opening already checked.
        if at != 0 {
            bytes.clear()
        }
        let mut checked = 0;
        while checked < LIMIT {
            if checked == bytes.len() {
                let pos = at + checked as u64;
                if pos == self.size {
                    break;
                }
                let count = usize::try_from((self.size - pos).min(BATCH as u64))
                    .map_err(|_| unsupported())?;
                extend(source, &mut bytes, pos, count.min(LIMIT - checked))?;
            }
            let step = bytes.get(checked..).ok_or_else(unsupported)?;
            let step = step.get(..STEP).unwrap_or(step);
            let clock = self.tables.clock(step)?;
            checked += step.len();
            if end.zip(clock).is_some_and(|(to, t)| {
                i64::try_from(t).is_ok_and(|t| t >= self.origin + to + SECOND / 2)
            }) {
                bytes.truncate(checked);
                break;
            }
        }
        let last = at + bytes.len() as u64 == self.size;
        if end.is_none() && !last {
            return Err(unsupported());
        }
        let (map, tracks) = self.mode.tracks(&bytes, limits, at == 0, last)?;
        if map != self.tables {
            return Err(unsupported());
        }
        Ok(tracks)
    }

    fn end(&self, frames: &[Payload]) -> Result<i64, Error> {
        let latest = frames.iter().try_fold(0, |n, p| pts(p).map(|t| n.max(t)))?;
        let end = self.clock.presentation(self.clock.slot(latest)? + 1) - self.origin;
        if !(1..=DAY).contains(&end) {
            return Err(unsupported());
        }
        Ok(end)
    }
}

pub(in super::super) fn schedule(
    source: &impl Source,
    limits: &Limits,
    mode: Mode,
) -> Result<Schedule, Error> {
    let (head, frames) =
        Opening::parse(size(source)?, &read(source, 0, 32 * BLOCK)?, limits, mode)?;
    let (mut last, mut period) = (0, None);
    for (i, p) in frames.iter().enumerate() {
        let frame = i64::try_from(i).map_err(|_| unsupported())?;
        if dts(p)? != head.clock.decode(frame) {
            return Err(unsupported());
        }
        if head.config.picture(&p.data, limits)?.0 && i != 0 {
            if pts(p)? != head.clock.presentation(frame)
                || *period.get_or_insert(frame - last) != frame - last
            {
                return Err(unsupported());
            }
            last = frame;
        }
    }
    let period = period
        .filter(|p| {
            (SECOND / 4..=12 * SECOND).contains(&(head.clock.presentation(*p) - head.video))
        })
        .ok_or_else(unsupported)?;
    let tail = read(source, head.size - (8 * BLOCK) as u64, 8 * BLOCK)?;
    let (tables, [tail, _]) = mode.tracks(&tail, limits, false, true)?;
    let end = head.end(&tail)?;
    if head.tables != tables || end <= head.clock.presentation(last) - head.origin {
        return Err(unsupported());
    }
    let mut starts_ns = Vec::new();
    let mut frame = 0;
    while head.clock.presentation(frame) - head.origin < end {
        if starts_ns.len() >= 32768 {
            return Err(unsupported());
        }
        starts_ns.push(ns(head.clock.presentation(frame) - head.origin));
        frame += period;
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

fn opening(source: &impl Source, limits: &Limits, mode: Mode) -> Result<(Opening, Vec<u8>), Error> {
    let size = size(source)?;
    let mut bytes = Vec::new();
    for blocks in [1, 3, 8] {
        let before = bytes.len();
        extend(source, &mut bytes, before as u64, blocks * BLOCK - before)?;
        match Opening::parse(size, &bytes, limits, mode) {
            Ok((head, _)) => return Ok((head, bytes)),
            Err(Error::Unsupported { .. }) => continue,
            Err(e) => return Err(e),
        }
    }
    Err(unsupported())
}

pub(in super::super) fn init(source: &impl Source, limits: &Limits) -> Result<Vec<u8>, Error> {
    let (head, _) = opening(source, limits, Mode::Hevc)?;
    let Config::Hevc(config) = head.config else {
        return Err(unsupported());
    };
    config.init(head.channels)
}

pub(in super::super) fn window(
    source: &impl Source,
    limits: &Limits,
    from: Option<i64>,
    to: Option<i64>,
    sequence: Option<u32>,
) -> Result<Vec<u8>, Error> {
    let start = from.map(ticks).transpose()?.unwrap_or(0);
    let stop = to.map(ticks).transpose()?;
    if stop.is_some_and(|e| !(1..=15 * SECOND).contains(&(e - start))) {
        return Err(unsupported());
    }
    let mode = if sequence.is_some() {
        Mode::Hevc
    } else {
        Mode::Avc
    };
    let (head, prefix) = opening(source, limits, mode)?;
    if from.is_some() && start <= head.video - head.origin {
        return Err(unsupported());
    }
    let [mut frames, audio] = head.tracks(source, limits, start, stop, prefix)?;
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
    if !(1..=15 * SECOND).contains(&duration) {
        return Err(unsupported());
    }
    let after = head.clock.slot(end + head.origin)?;
    let count = usize::try_from(after - head.clock.slot(first)?).map_err(|_| unsupported())?;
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
            || dts(next)? != head.clock.decode(after)
            || !head.config.picture(&next.data, limits)?.0
        {
            return Err(unsupported());
        }
    } else if at + count != frames.len() {
        return Err(unsupported());
    }
    if let Config::Avc(config) = &head.config
        && Avc::new(&frames.get(at).ok_or_else(unsupported)?.data, limits)?.record != config.record
    {
        return Err(unsupported());
    }
    let group = frames.drain(at..at + count).collect();
    let (mut samples, _) = pictures(group, first, head.clock, limits, &head.config)?;
    for s in &mut samples {
        s.pts += first - head.origin;
        s.dts += first - head.origin;
    }
    let audio_start = pts(audio.first().ok_or_else(unsupported)?)?;
    if (audio_start - head.audio) % 1920 != 0 || audio_start > head.origin + start + 1919 {
        return Err(unsupported());
    }
    soundtrack(
        &mut samples,
        audio,
        head.origin,
        start,
        end,
        stop.is_none(),
        head.channels,
    )?;
    samples.sort_by_key(|s| s.dts);
    match (head.config, sequence) {
        (Config::Avc(avc), None) => emit(samples, avc.record, head.channels, from, to),
        (Config::Hevc(_), Some(seq)) => hevc::fragment(
            &samples,
            seq,
            start,
            end,
            head.clock.decode(after) - head.origin,
        ),
        _ => Err(unsupported()),
    }
}
