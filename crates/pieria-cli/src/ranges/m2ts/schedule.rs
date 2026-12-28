//! A schedule proposes times for a regular transport. It makes no claim
//! about unseen pictures. Each requested interval must prove its own IDRs,
//! complete presentation order and soundtrack before anything is written.
use super::*;
use pieria_ts::WindowMap;

mod search;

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

// End of the final complete PES on the same 48 kHz clock. A single
// PES can contain multiple frames and straddle the requested boundary.
fn packed_end(p: &Payload, origin: i64, channels: u8) -> Option<i64> {
    let mut time = pts(p).ok()?;
    if p.dts.is_some() || p.data.is_empty() || time < origin || (time - origin) % 1920 != 0 {
        return None;
    }
    let mut data = p.data.as_slice();
    while !data.is_empty() {
        let (_, rest) = adts_frame(data, channels).ok()?;
        data = rest;
        time = time.checked_add(1920)?;
    }
    Some(time)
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

    // A dense group can push the soundtrack past the window even
    // when the last picture fits. Only a complete audio PES on the
    // opening clock can prove that the audio ends too soon. An
    // inconclusive suffix leaves every decision to the full window.
    fn short_audio(&self, bytes: &[u8], end: i64, limits: &Limits) -> bool {
        let Ok((map, [_, audio])) = self.mode.tracks(bytes, limits, false, false) else {
            return false;
        };
        map == self.tables
            && audio
                .last()
                .and_then(|p| packed_end(p, self.audio, self.channels))
                .is_some_and(|t| t < self.origin + end)
    }

    fn tracks(
        &self,
        source: &impl Source,
        limits: &Limits,
        start: i64,
        end: Option<i64>,
        mut bytes: Vec<u8>,
    ) -> Result<[Vec<Payload>; 2], Error> {
        let (at, tight) = self.offset(source, start, end)?;
        // When space is tight, read the last 1.5 MiB of this same
        // window first. Fill the gap in order and reuse the suffix.
        const TAIL: usize = LIMIT - 8 * BLOCK;
        let mut stop = LIMIT;
        if tight
            && at != 0
            && at + (LIMIT as u64) < self.size
            && let Some(to) = end
        {
            stop = TAIL;
            bytes.resize(LIMIT, 0);
            let suffix = bytes.get_mut(stop..).ok_or_else(unsupported)?;
            read_exact_at(source, at + stop as u64, suffix)?;
            if self.short_audio(suffix, to, limits) {
                return Err(unsupported());
            }
        }
        let mut filled = if at == 0 { bytes.len() } else { 0 };
        let mut checked = 0;
        while checked < LIMIT {
            if checked == stop {
                filled = LIMIT;
            }
            if checked == filled {
                let pos = at + checked as u64;
                if pos == self.size {
                    break;
                }
                let count = usize::try_from((self.size - pos).min(BATCH as u64))
                    .map_err(|_| unsupported())?;
                filled += count.min(stop - checked);
                if filled > bytes.len() {
                    bytes.resize(filled, 0);
                }
                read_exact_at(
                    source,
                    pos,
                    bytes.get_mut(checked..filled).ok_or_else(unsupported)?,
                )?;
            }
            let step = bytes.get(checked..filled).ok_or_else(unsupported)?;
            let step = step.get(..STEP).unwrap_or(step);
            let clock = self.tables.clock(step)?;
            checked += step.len();
            if end.zip(clock).is_some_and(|(to, t)| {
                i64::try_from(t).is_ok_and(|t| t >= self.origin + to + SECOND / 2)
            }) {
                break;
            }
        }
        bytes.truncate(checked);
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_packed_audio_hint_needs_every_frame_and_the_same_clock() {
        // Two stereo AAC-LC silence frames with 48 kHz ADTS headers.
        let mut p = Payload {
            pid: 257,
            offset: 0,
            pts: Some(126000),
            dts: None,
            data: [255, 241, 76, 128, 1, 191, 252, 33, 16, 4, 96, 140, 28].repeat(2),
        };
        assert_eq!(packed_end(&p, 126000, 2), Some(129840));
        assert_eq!(packed_end(&p, 124080, 2), Some(129840));
        assert_eq!(packed_end(&p, 126000, 6), None);
        assert_eq!(packed_end(&p, 126001, 2), None);
        assert_eq!(packed_end(&p, 125999, 2), None);
        p.dts = Some(126000);
        assert_eq!(packed_end(&p, 126000, 2), None);
        p.dts = None;
        p.data.pop();
        assert_eq!(packed_end(&p, 126000, 2), None);
    }
}
