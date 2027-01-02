//! What the passages heard tell of each audio track, and of each two.

use pieria_core::Source;
use pieria_probe::{AudioProfile, Codec, Container, Details, Stream};

use crate::bounded::Bounded;
use crate::clock::Clock;
use crate::likeness::{Comparer, Fit, RATE, Voice};
use crate::listen::Track;
use crate::passage::{Heard, misses_sound};
use crate::report::{AudioTrack, Finds, NotTold, Pair, Passage, Reason, Report};
use crate::shelf;
use crate::subtitles::Lines;

/// A passage whose largest sample is under this is silent: −60 dB, below any sound made to be
/// heard and above the noise of dither or of a lossy encoder fed silence.
const SILENT: f32 = 0.001;

/// From what likeness on a bit is alike, and up to which it isn't.
const ALIKE: f32 = 0.9;
const UNLIKE: f32 = 0.6;

/// The share of bits alike, and of those that aren't, for two tracks to be the same.
const SAME: f32 = 0.95;
const STRAY: f32 = 0.01;

/// The share of bits not alike from which on two tracks differ, and how many at the least.
const DIFFERENT: f32 = 0.10;
const FEWEST: usize = 4;

/// How many bits two tracks called the same must have been compared by: twelve seconds.
const ENOUGH: usize = 30;

/// How many passages must have somebody speaking in them for two tracks to be called the same: by
/// the lines of a subtitle track, or by their pauses, which music may have too.
const SPOKEN_BY_LINES: usize = 3;
const SPOKEN_BY_PAUSES: usize = 4;

/// The share of pauses speech has at the least.
const PAUSES: f32 = 0.25;

/// Lines starting in a passage for somebody to speak in it.
const LINES: usize = 2;

/// The bit rate for each channel, in bits a second, from which on a lossy codec has no need to cut
/// off the top, and up to where it shouldn't have.
const AMPLE: u64 = 128_000;
const NEEDLESS: u32 = 17_000;

/// Fills in what the report says of sound.
pub(crate) fn judge<S: Source + ?Sized>(
    source: &Bounded<'_, S>,
    file: &pieria_probe::Report,
    tracks: &mut [Track],
    lines: Option<&Lines>,
    report: &mut Report,
) {
    let clock = Clock::of(file);
    for track in tracks.iter() {
        let Some(stream) = file.streams.get(track.stream) else {
            continue;
        };
        let mut found = AudioTrack {
            stream: track.stream,
            passages: heard(track).map(|h| passage(h, &clock)).collect(),
            silent: None,
            damaged: None,
            cut_off: None,
            cut_off_hz: None,
        };
        found.passages.sort_by_key(|p| p.at_ms);
        let mut told = |finding, result: Result<bool, Reason>| {
            report.not_told.extend(result.err().map(|reason| NotTold {
                finding,
                streams: vec![track.stream],
                reason,
            }));
            result.ok()
        };
        found.silent = told(Finds::Silent, silent(track));
        found.damaged = told(
            Finds::Damaged,
            damaged(track, &stream.codec, file.container),
        );
        let edge = cut_off(track, stream);
        found.cut_off = told(Finds::CutOff, edge.map(|e| e.is_some()));
        found.cut_off_hz = edge.ok().flatten();
        report.audio.push(found);
    }
    pairs(source, tracks, lines, &clock, report);
}

fn heard(track: &Track) -> impl Iterator<Item = &Heard> {
    track.passages.iter().filter_map(|p| p.as_ref().ok())
}

/// Why a place went unheard, if one did; the limits before anything else.
fn missed(track: &Track) -> Option<Reason> {
    let mut reasons = track.passages.iter().filter_map(|p| p.as_ref().err());
    let limit = |r: &&Reason| matches!(r, Reason::Bytes | Reason::Time);
    let first = reasons.clone().next().copied();
    reasons.find(limit).copied().or(first)
}

/// Why not all of a track was heard that should have been, if that's so.
fn partly(track: &Track) -> Option<Reason> {
    let edge = || heard(track).find_map(|h| h.unheard);
    let none = || heard(track).next().is_none().then_some(Reason::Empty);
    missed(track).or(track.harm.cut).or_else(edge).or_else(none)
}

/// Whether sound is missing from among what was heard of a track.
fn broken(track: &Track) -> bool {
    let moved = |h: &Heard| {
        let findings = h.scan.as_ref().map(|s| &s.evidence.findings);
        findings.is_some_and(|f| f.iter().any(misses_sound))
    };
    track.harm.breaks + track.harm.partly + track.harm.undecodable > 0
        || heard(track).any(|h| h.cover.broken() || moved(h))
}

fn passage(heard: &Heard, clock: &Clock) -> Passage {
    let db = |level: f32| (level > 0.0).then(|| 20.0 * level.log10());
    let scan = heard.scan.as_ref();
    let leads = scan.map_or(&[][..], |s| &s.evidence.findings);
    let mut leads = leads.to_vec();
    for lead in &mut leads {
        lead.start_ms = clock.since(lead.start_ms);
        lead.end_ms = clock.since(lead.end_ms);
    }
    Passage {
        at_ms: clock.since(heard.sounds_ms),
        length_ms: heard.length_ms,
        heard_ms: heard.heard_ms,
        peak_db: db(heard.peak),
        level_db: db(heard.power.sqrt() as f32),
        pauses: heard.pauses,
        leads,
    }
}

fn silent(track: &Track) -> Result<bool, Reason> {
    if heard(track).any(|h| h.peak >= SILENT) {
        return Ok(false);
    }
    match partly(track) {
        Some(reason) => Err(reason),
        // There may have been sound where there's none now.
        None if broken(track) => Err(Reason::Damaged),
        None => Ok(true),
    }
}

fn damaged(track: &Track, codec: &Codec, container: Container) -> Result<bool, Reason> {
    if broken(track) {
        return Ok(true);
    }
    if let Some(reason) = partly(track) {
        return Err(reason);
    }
    if unchecked(codec, container) {
        return Err(Reason::Unchecked);
    }
    Ok(false)
}

/// Whether damage may well go by unnoticed: any bytes are PCM and nearly any are an Opus packet
/// that decodes, and files of these kinds of their own are decoded without a word about frames
/// that were stepped over ([`pieria_audio::Decoded::breaks`]).
fn unchecked(codec: &Codec, container: Container) -> bool {
    use Container::{Ape, Musepack, Ogg, WavPack};
    matches!(codec, Codec::Pcm | Codec::Opus) || matches!(container, Ogg | WavPack | Ape | Musepack)
}

/// Whether a stream keeps every bit of what it was made from; `None` if that isn't known.
fn lossless(stream: &Stream) -> Option<bool> {
    use Codec::{Alac, Ape, Dts, DtsUhd, Flac, Pcm, TrueHd, WavPack};
    let profile = match &stream.details {
        Details::Audio(a) => a.profile,
        _ => None,
    };
    match stream.codec {
        Flac | Alac | Ape | TrueHd | Pcm => Some(true),
        // A WavPack file may be lossy without saying so here.
        WavPack => None,
        Dts | DtsUhd => Some(profile == Some(AudioProfile::DtsHdMa)),
        _ => Some(false),
    }
}

/// Where the track's sound stops, if it does where it needn't.
fn cut_off(track: &Track, stream: &Stream) -> Result<Option<u32>, Reason> {
    let audio = match &stream.details {
        Details::Audio(a) => a,
        _ => return Err(Reason::Codec),
    };
    if missed(track) == Some(Reason::Codec) {
        return Err(Reason::Codec);
    }
    let lossless = lossless(stream).unwrap_or(true);
    if !lossless {
        // The low-frequency channel of 5.1 and above takes next to nothing.
        let channels = u64::from(audio.channels.unwrap_or(2).max(1));
        let full = if channels > 5 { channels - 1 } else { channels };
        let rate = stream.bit_rate.ok_or(Reason::RateUnknown)?;
        if rate / full < AMPLE {
            return Err(Reason::Lossy);
        }
    }
    if audio.sample_rate.is_some_and(|r| r < 44_100) {
        return Err(Reason::SampleRate);
    }
    let tops: Vec<_> = heard(track).map(|h| h.tops.clone()).collect();
    match shelf::judge(&tops) {
        Some(Some(hz)) if !lossless && hz >= NEEDLESS => Err(Reason::Lossy),
        Some(edge) => Ok(edge),
        None => Err(partly(track).unwrap_or(Reason::Dull)),
    }
}

/// The sound of a passage: all channels, and the centre where there is one.
type Voices = (Voice, Option<Voice>);

/// Compares every two tracks.
fn pairs<S: Source + ?Sized>(
    source: &Bounded<'_, S>,
    tracks: &[Track],
    lines: Option<&Lines>,
    clock: &Clock,
    report: &mut Report,
) {
    if tracks.len() < 2 {
        return;
    }
    let comparer = Comparer::new();
    let ready: Vec<Vec<Option<Voices>>> = tracks
        .iter()
        .map(|track| {
            let voices = |h: &Heard| {
                let voice = |samples| comparer.voice_but_for(samples, &h.holes);
                (voice(&h.mix), h.centre.as_deref().map(voice))
            };
            let late = || {
                source
                    .stopped()
                    .is_some_and(|s| s == crate::bounded::Stop::Time)
            };
            track
                .passages
                .iter()
                .map(|p| p.as_ref().ok().filter(|_| !late()).map(voices))
                .collect()
        })
        .collect();
    for (i, (a, ready_a)) in tracks.iter().zip(&ready).enumerate() {
        for (b, ready_b) in tracks.iter().zip(&ready).skip(i + 1) {
            let mut sum = Sum::default();
            let late = source.stopped() == Some(crate::bounded::Stop::Time);
            for (place, voices) in ready_a.iter().zip(ready_b).enumerate() {
                let (Some(x), Some(y)) = voices else {
                    continue;
                };
                // The rest would only say again that they differ.
                if late || sum.differ() {
                    break;
                }
                let (Some(Ok(heard_a)), Some(Ok(heard_b))) =
                    (a.passages.get(place), b.passages.get(place))
                else {
                    continue;
                };
                sum.add(&comparer, (x, y), spoken(heard_a, heard_b, lines, clock));
            }
            let quiet = [a, b].iter().any(|t| silent(t) == Ok(true));
            let why = if late {
                Some(Reason::Time)
            } else if quiet {
                Some(Reason::Silent)
            } else {
                partly(a).or_else(|| partly(b))
            };
            let pair = sum.pair([a.stream, b.stream], why, lines.is_some());
            report.not_told.extend(pair.1.map(|reason| NotTold {
                finding: Finds::Same,
                streams: vec![a.stream, b.stream],
                reason,
            }));
            report.alike.push(pair.0);
        }
    }
}

/// Whether somebody seems to speak in a passage.
fn spoken(a: &Heard, b: &Heard, lines: Option<&Lines>, clock: &Clock) -> bool {
    match lines {
        Some(lines) => {
            let from = clock.since(a.sounds_ms);
            lines.within(from, from.saturating_add(a.length_ms)) >= LINES
        }
        None => a.pauses.min(b.pauses) >= PAUSES,
    }
}

/// What the passages of two tracks add up to.
#[derive(Default)]
struct Sum {
    bits: Vec<f32>,
    passages: usize,
    spoken: usize,
    later: Vec<i64>,
}

impl Sum {
    fn add(&mut self, comparer: &Comparer, (a, b): (&Voices, &Voices), spoken: bool) {
        let all = comparer.compare(&a.0, &b.0);
        // Where both have a centre, that's where speech is: it must be the same as well.
        let centre = match (&a.1, &b.1) {
            (Some(a), Some(b)) => Some(comparer.compare(a, b)),
            _ => None,
        };
        let any = |f: &Fit| !f.bits.is_empty();
        if any(&all) || centre.as_ref().is_some_and(any) {
            self.passages += 1;
            self.spoken += usize::from(spoken);
            self.later.push(all.later);
        }
        self.bits.extend(all.bits);
        self.bits.extend(centre.into_iter().flat_map(|c| c.bits));
    }

    fn share(&self, is: impl Fn(f32) -> bool) -> f32 {
        let count = self.bits.iter().filter(|&&b| is(b)).count();
        count as f32 / self.bits.len().max(1) as f32
    }

    fn unlike(&self) -> f32 {
        self.share(|b| b < UNLIKE)
    }

    fn differ(&self) -> bool {
        let unlike = self.bits.iter().filter(|&&b| b < UNLIKE).count();
        self.unlike() >= DIFFERENT && unlike >= FEWEST
    }

    /// The pair's entry, and why `same` isn't told. `why` is what kept either track from being
    /// heard whole, and `indexed` says whether lines told who speaks.
    fn pair(
        mut self,
        streams: [usize; 2],
        why: Option<Reason>,
        indexed: bool,
    ) -> (Pair, Option<Reason>) {
        let (alike, unlike) = (self.share(|b| b >= ALIKE), self.unlike());
        let speech = if indexed {
            SPOKEN_BY_LINES
        } else {
            SPOKEN_BY_PAUSES
        };
        let same = if why == Some(Reason::Silent) {
            Err(Reason::Silent)
        } else if self.differ() {
            Ok(false)
        } else if self.bits.is_empty() {
            Err(why.unwrap_or(Reason::Empty))
        } else if alike < SAME || unlike > STRAY {
            Err(why.unwrap_or(Reason::Unclear))
        } else if self.bits.len() < ENOUGH {
            Err(why.unwrap_or(Reason::Short))
        } else if self.spoken < speech {
            Err(why.unwrap_or(Reason::NoSpeech))
        } else {
            Ok(true)
        };
        self.bits.sort_by(f32::total_cmp);
        self.later.sort_unstable();
        let later = self.later.get(self.later.len() / 2);
        let pair = Pair {
            streams,
            same: same.ok(),
            passages: self.passages,
            spoken: self.spoken,
            bits: self.bits.len(),
            alike,
            unlike,
            likeness: self.bits.get(self.bits.len() / 2).copied(),
            later_ms: later.map(|&l| l as f32 * 1000.0 / RATE as f32),
        };
        (pair, same.err())
    }
}

#[cfg(test)]
mod tests;
