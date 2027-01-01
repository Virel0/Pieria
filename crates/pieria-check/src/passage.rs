//! One passage of one track: its samples as they decode, and what is kept of them.

use std::ops::{ControlFlow, Range};

use pieria_audio::Audio;
use pieria_core::audio::FloatBlock;
use pieria_core::{Error, Limits};
use pieria_probe::speakers::{C, L, LFE1, LFE2, R};
use pieria_resample::Resampler;

use crate::cover::Cover;
use crate::likeness;
use crate::report::Reason;
use crate::scan::{self, Finding, Kind, Scan, Window};
use crate::shelf::{self, Top};

/// The length of the frames speech is told by, in ms, and how many make the second it's told
/// over.
const FRAME_MS: usize = 25;
const SECOND: usize = 1000 / FRAME_MS;

/// How much must come for anything to be told by it.
const LEAST_MS: usize = 500;

/// The track's samples between two times, planar.
pub(crate) struct Take {
    from_ms: u64,
    length_ms: u64,
    rate: u32,
    speakers: Vec<u32>,
    channels: Vec<Vec<f32>>,
    /// How much of the passage is in, in samples.
    have: usize,
    cover: Cover,
    scan: Option<Scan>,
}

/// What is kept of a passage.
pub(crate) struct Heard {
    pub(crate) from_ms: u64,
    /// Where its sound starts, which may be later, how long it goes on, and how much of that came.
    pub(crate) sounds_ms: u64,
    pub(crate) length_ms: u64,
    pub(crate) heard_ms: u64,
    /// The stretches of it that no sound came for, in ms from `from_ms`.
    pub(crate) holes: Vec<Range<usize>>,
    /// Which parts of it came.
    pub(crate) cover: Cover,
    /// Why an edge of it wasn't heard, if one wasn't: for the caller to say, who knows the film.
    pub(crate) unheard: Option<Reason>,
    /// The largest sample of any channel, and the mean power of the loudest; 1 is full scale.
    pub(crate) peak: f32,
    pub(crate) power: f64,
    /// How many of its frames are much quieter than the second around them.
    pub(crate) pauses: f32,
    /// What its scan found.
    pub(crate) scan: Option<scan::Report>,
    pub(crate) tops: Vec<Top>,
    /// All channels together and the centre alone, at [`likeness::RATE`].
    pub(crate) mix: Vec<f32>,
    pub(crate) centre: Option<Vec<f32>>,
}

impl Take {
    pub(crate) fn new(from_ms: u64, length_ms: u64) -> Self {
        Self {
            from_ms,
            length_ms,
            rate: 0,
            speakers: Vec::new(),
            channels: Vec::new(),
            have: 0,
            cover: Cover::new(length_ms),
            scan: None,
        }
    }

    /// The passage's length in samples.
    fn length(&self) -> usize {
        usize::try_from(self.length_ms * u64::from(self.rate) / 1000).unwrap_or(0)
    }

    /// Takes a block that starts `at` samples from the file's start, and says whether more is
    /// wanted.
    pub(crate) fn push(
        &mut self,
        audio: &Audio<'_>,
        speakers: &[u32],
        at: i64,
    ) -> Result<ControlFlow<()>, Error> {
        let window = Window {
            start_ms: self.from_ms,
            duration_ms: self.length_ms,
        };
        // Refuses what the rest here relies on: a sane rate, and one layout throughout.
        let more = scan::push(&mut self.scan, window, audio, speakers, at)?;
        if self.channels.is_empty() {
            self.rate = match audio {
                Audio::Int(b) => b.sample_rate,
                Audio::Float(b) => b.sample_rate,
            };
            self.speakers = speakers.to_vec();
            self.channels = vec![vec![0.0; self.length()]; speakers.len()];
        }
        let from = (self.from_ms * u64::from(self.rate)).div_ceil(1000);
        let place = at.saturating_sub(i64::try_from(from).unwrap_or(i64::MAX));
        let skip = usize::try_from(place.min(0).unsigned_abs()).unwrap_or(usize::MAX);
        let to = usize::try_from(place.max(0)).unwrap_or(usize::MAX);
        for (c, kept) in self.channels.iter_mut().enumerate() {
            let room = kept.get_mut(to..).unwrap_or_default();
            match audio {
                Audio::Int(b) => {
                    let from = b.channel_f32(c).into_iter().flatten().skip(skip);
                    room.iter_mut().zip(from).for_each(|(k, s)| *k = s);
                }
                Audio::Float(b) => {
                    let from = b.channel(c).unwrap_or_default().iter().skip(skip);
                    room.iter_mut().zip(from).for_each(|(k, s)| *k = *s);
                }
            }
        }
        self.cover.add(place, audio.len(), self.rate);
        let end = to.saturating_add(audio.len().saturating_sub(skip));
        if audio.len() > skip {
            self.have = self.have.max(end.min(self.length()));
        }
        Ok(more)
    }

    /// What is kept of it; `None` if nothing came, or too little to tell anything by.
    pub(crate) fn heard(mut self, limits: &Limits) -> Result<Option<Heard>, Error> {
        let rate = self.rate as usize;
        let holes = self.cover.holes();
        let missing: usize = holes.iter().map(Range::len).sum();
        let whole = usize::try_from(self.length_ms).unwrap_or(0);
        let came = whole.saturating_sub(missing);
        if rate == 0 || came < LEAST_MS {
            return Ok(None);
        }
        let spans = spans(&holes, whole);
        let starts = spans.first().map_or(0, |s| s.start);
        for channel in &mut self.channels {
            channel.truncate(self.have);
        }
        let is = |s: u32, set: u32| s & set != 0;
        let full: Vec<&[f32]> = self
            .channels
            .iter()
            .zip(&self.speakers)
            .filter(|(_, s)| !is(**s, LFE1 | LFE2))
            .map(|(c, _)| c.as_slice())
            .collect();
        let at = |ms: usize, rate: usize| ms * rate / 1000;
        // Each run of sound by itself: the edge of a hole sounds at every frequency.
        let tops = spans.iter().flat_map(|span| {
            let span = at(span.start, rate)..at(span.end, rate).min(self.have);
            let run: Vec<&[f32]> = full.iter().filter_map(|c| c.get(span.clone())).collect();
            shelf::tops(&run, self.rate)
        });
        let tops: Vec<Top> = tops.collect();
        let mix = self.mix(|s| match s {
            _ if is(s, LFE1 | LFE2) => 0.0,
            _ if is(s, C) => std::f32::consts::SQRT_2,
            0 => 1.0,
            _ if is(s, L | R) => 1.0,
            _ => std::f32::consts::FRAC_1_SQRT_2,
        });
        let has = |set: u32| self.speakers.iter().any(|&s| is(s, set));
        let centre = (has(C) && has(L)).then(|| self.mix(|s| f32::from(u8::from(is(s, C)))));
        let mix = resample(&mix, self.rate, limits)?;
        let centre = centre
            .map(|c| resample(&c, self.rate, limits))
            .transpose()?;
        let (mut peak, mut power) = (0f32, 0f64);
        for channel in &self.channels {
            peak = channel.iter().fold(peak, |p, s| p.max(s.abs()));
            let sum: f64 = channel.iter().map(|&s| f64::from(s).powi(2)).sum();
            power = power.max(sum / at(came, rate) as f64);
        }
        Ok(Some(Heard {
            from_ms: self.from_ms,
            sounds_ms: self.from_ms + starts as u64,
            length_ms: spans.last().map_or(0, |s| s.end).saturating_sub(starts) as u64,
            heard_ms: came as u64,
            unheard: None,
            peak,
            power,
            pauses: pauses(&runs(centre.as_ref().unwrap_or(&mix), &spans)),
            tops,
            holes,
            cover: self.cover,
            mix,
            centre,
            scan: self.scan.and_then(|s| s.finish(0).ok()),
        }))
    }

    /// The channels together, each at the level `weight` gives its speaker, no louder than they
    /// were.
    fn mix(&self, weight: impl Fn(u32) -> f32) -> Vec<f32> {
        let weights: Vec<f32> = self.speakers.iter().map(|&s| weight(s)).collect();
        let scale = 1.0 / weights.iter().sum::<f32>().max(1.0);
        let mut out = vec![0.0; self.have];
        for (channel, w) in self
            .channels
            .iter()
            .zip(&weights)
            .filter(|(_, w)| **w > 0.0)
        {
            for (o, s) in out.iter_mut().zip(channel) {
                *o += s * w * scale;
            }
        }
        out
    }
}

/// What lies between `holes` in `whole` ms.
fn spans(holes: &[Range<usize>], whole: usize) -> Vec<Range<usize>> {
    let starts = std::iter::once(0).chain(holes.iter().map(|h| h.end));
    let ends = holes.iter().map(|h| h.start).chain([whole]);
    starts
        .zip(ends)
        .map(|(from, to)| from..to)
        .filter(|span| !span.is_empty())
        .collect()
}

/// The parts of `samples`, at [`likeness::RATE`], that `spans` in ms are.
fn runs<'a>(samples: &'a [f32], spans: &[Range<usize>]) -> Vec<&'a [f32]> {
    let at = |ms: usize| (ms * likeness::RATE as usize / 1000).min(samples.len());
    let part = |span: &Range<usize>| samples.get(at(span.start)..at(span.end));
    spans.iter().filter_map(part).collect()
}

/// One channel at [`likeness::RATE`].
fn resample(samples: &[f32], rate: u32, limits: &Limits) -> Result<Vec<f32>, Error> {
    let mut out = Vec::new();
    let mut each = |b: FloatBlock<'_>| {
        out.extend_from_slice(b.channel(0).unwrap_or_default());
        Ok(())
    };
    let mut resampler = Resampler::new(rate, likeness::RATE, 1, limits)?;
    let block = FloatBlock {
        sample_rate: rate,
        channels: 1,
        len: samples.len(),
        samples,
    };
    resampler.push(&block, &mut each)?;
    resampler.finish(&mut each)?;
    Ok(out)
}

/// The share of 25 ms frames whose power is under half the mean of the second they're in: speech
/// stops between words and syllables, and most music doesn't (Lu, Zhang and Jiang, "Content
/// analysis for audio classification and segmentation", IEEE Transactions on Speech and Audio
/// Processing 10(7), 2002, after Scheirer and Slaney, ICASSP 1997). Of each of `runs` by
/// itself.
fn pauses(runs: &[&[f32]]) -> f32 {
    let frame = likeness::RATE as usize * FRAME_MS / 1000;
    let (mut low, mut all) = (0usize, 0usize);
    for samples in runs {
        let powers: Vec<f64> = samples
            .chunks_exact(frame)
            .map(|f| f.iter().map(|&s| f64::from(s).powi(2)).sum())
            .collect();
        for second in powers.as_chunks::<SECOND>().0 {
            let mean = second.iter().sum::<f64>() / SECOND as f64;
            if mean > 0.0 {
                low += second.iter().filter(|&&p| p < mean / 2.0).count();
                all += SECOND;
            }
        }
    }
    if all == 0 {
        0.0
    } else {
        low as f32 / all as f32
    }
}

/// A break in a track's times this long is a frame that is missing or there twice, the shortest of
/// which last 21 ms. Shorter ones are how some writers round times.
const FRAME_LOST_MS: u64 = 20;

/// Whether a scan's finding says that sound is missing, rather than what it sounds like.
pub(crate) fn misses_sound(finding: &Finding) -> bool {
    matches!(finding.kind, Kind::TimelineGap | Kind::TimelineOverlap)
        && finding.end_ms.saturating_sub(finding.start_ms) >= FRAME_LOST_MS
}

#[cfg(test)]
mod tests;
