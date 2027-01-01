//! What the subtitle tracks hold: how many lines and when, from the file's index, and what a few
//! of them look like, read one by one. Dialogue runs through a film in plain lines at its foot;
//! signs and songs come now and then, put where the sign is.

mod read;

use std::collections::BTreeMap;

use pieria_core::{Error, Limits, Source};
use pieria_mkv::{CuePoint, Matroska};
use pieria_mp4::Movie;
use pieria_probe::{Codec, Details, Report};

use crate::bounded::{Bounded, Stop};
use crate::listen::source_failed;
use crate::places::{Place, Stretch, Way};
use crate::report::{Counted, Reason, SubtitleTrack};
use read::Look;

const MINUTE: u64 = 60_000;

/// The share of a film's minutes that plain lines start in from which on a track holds its
/// dialogue, and up to which it may hold signs or songs alone.
const THROUGHOUT: f64 = 0.35;
const NOW_AND_THEN: f64 = 0.20;

/// Lines for each minute that has any, at the least, for a track of dialogue.
const TALK: u64 = 2;

/// The fewest minutes a film must have for its lines to be judged.
const JUDGED: u64 = 10;

/// The first minutes, which a track cut short may still have lines in.
const FIRST: u64 = 5 * MINUTE;

/// The most lines looked at, of all tracks: a film has a few thousand in a language, and tens of
/// thousands where each syllable of a song is one.
const MOST_LINES: usize = 1 << 18;

/// How many lines are looked at between two looks at the time.
const STEP: usize = 4096;

/// One entry of a track: when, and where its data is.
#[derive(Debug, Clone)]
pub(crate) struct Entry {
    /// From the film's start.
    at_ms: u64,
    from: From,
}

#[derive(Debug, Clone)]
enum From {
    Cue(CuePoint),
    Data(Vec<u8>),
    Nowhere,
}

/// A subtitle track being looked into.
pub(crate) struct Track {
    stream: usize,
    codec: Codec,
    /// Its own number in the container.
    id: u64,
    counted: Counted,
    /// In order of time.
    entries: Vec<Entry>,
    look: Look,
    /// Why its lines weren't read, if they weren't.
    unread: Option<Reason>,
    /// Why it may have more lines than were counted, if it may.
    lost: Option<Reason>,
}

/// When a track's lines start, for moving the places sound is heard at to where somebody speaks.
pub(crate) struct Lines {
    starts: Vec<u64>,
    /// Entries to a line.
    each: usize,
}

impl Lines {
    /// Of lines that start at these times, in order.
    #[cfg(test)]
    pub(crate) fn of(starts: Vec<u64>) -> Self {
        Self { starts, each: 1 }
    }

    /// How many lines start between two times from the film's start, in ms.
    pub(crate) fn within(&self, from: u64, to: u64) -> usize {
        let before = |t: u64| self.starts.partition_point(|&s| s < t);
        before(to).saturating_sub(before(from)).div_ceil(self.each)
    }
}

/// The containers' own indexes, as far as the file has them.
pub(crate) struct Index<'a> {
    pub(crate) mkv: Option<(&'a Matroska, &'a [CuePoint])>,
    pub(crate) movie: Option<&'a Movie>,
    /// Why either couldn't be read, if so.
    pub(crate) lost: Option<Reason>,
}

/// The file's subtitle tracks with their lines counted, and a few of them read: from the index, or
/// by reading a file of no more than `whole` bytes. Fails only as the source does.
pub(crate) fn count<S: Source + ?Sized>(
    source: &Bounded<'_, S>,
    report: &Report,
    index: &Index<'_>,
    whole: u64,
    limits: &Limits,
) -> Result<Vec<Track>, Error> {
    let mut tracks: Vec<Track> = report
        .streams
        .iter()
        .filter(|s| matches!(s.details, Details::Subtitle(_)))
        .map(|s| Track {
            stream: s.index,
            codec: s.codec.clone(),
            id: s.id,
            counted: Counted::Passages,
            entries: Vec::new(),
            look: Look::default(),
            unread: None,
            lost: None,
        })
        .collect();
    let start_ns = i128::from(report.start_ns.unwrap_or(0));
    let size = source.size().unwrap_or(u64::MAX);
    if let Some((mkv, cues)) = index.mkv {
        let at_ms = |ticks: u64| {
            let ns = i128::from(ticks) * i128::from(mkv.info.timestamp_scale);
            ms(ns - start_ns)
        };
        cued(source, cues, &mut tracks, at_ms);
        if size <= whole && tracks.iter().any(|t| t.entries.is_empty()) {
            let read = read::walk(source, mkv, &mut tracks, at_ms, limits);
            let cut = mkv.segment_end().is_some_and(|end| end > size);
            let missing = cut.then_some(Reason::Missing);
            let lost = match read {
                Ok(lost) => lost.or(missing),
                Err(e) => match source_failed(source.stopped(), e)? {
                    // The file's end, in the middle of an element.
                    Reason::Damaged => missing.or(Some(Reason::Damaged)),
                    reason => Some(reason),
                },
            };
            for track in tracks.iter_mut().filter(|t| t.counted == Counted::Whole) {
                track.lost = lost;
            }
        }
    }
    if let Some(movie) = index.movie.filter(|m| !m.fragmented) {
        let mut looked = 0;
        for track in &mut tracks {
            let own = movie.tracks.iter().find(|t| u64::from(t.id) == track.id);
            let Some(own) = own else {
                continue;
            };
            let entries = read::tabled(source, own, track, &mut looked, |ns| ms(ns - start_ns));
            track.fill(entries.into_iter());
            // The tables are all there is: a track with no lines in them has none.
            track.counted = Counted::Index;
        }
    }
    for track in &mut tracks {
        if track.counted == Counted::Passages {
            track.lost = track.lost.or(index.lost);
        }
    }
    Ok(tracks)
}

/// Why no more lines are looked at after `looked` of them, if so.
fn enough<S: Source + ?Sized>(source: &Bounded<'_, S>, looked: usize) -> Option<Reason> {
    if looked >= MOST_LINES {
        return Some(Reason::TooMany);
    }
    let late = looked.is_multiple_of(STEP) && source.stopped() == Some(Stop::Time);
    late.then_some(Reason::Time)
}

/// Gives each track the lines that the cues have of it and the file still holds.
fn cued<S: Source + ?Sized>(
    source: &Bounded<'_, S>,
    cues: &[CuePoint],
    tracks: &mut [Track],
    at_ms: impl Fn(u64) -> u64,
) {
    let size = source.size().unwrap_or(u64::MAX);
    let mut own: BTreeMap<u64, (Vec<Entry>, Option<Reason>)> =
        tracks.iter().map(|t| (t.id, Default::default())).collect();
    let mut all = None;
    for (i, cue) in cues.iter().enumerate() {
        all = enough(source, i);
        if all.is_some() {
            break;
        }
        let Some((entries, lost)) = own.get_mut(&cue.track) else {
            continue;
        };
        if cue.cluster_at >= size {
            *lost = Some(Reason::Missing);
            continue;
        }
        entries.push(Entry {
            at_ms: at_ms(cue.time),
            from: From::Cue(*cue),
        });
    }
    for track in tracks {
        if let Some((entries, lost)) = own.remove(&track.id) {
            track.fill(entries.into_iter());
            track.lost = lost.or(all);
        }
    }
}

fn ms(ns: i128) -> u64 {
    u64::try_from(ns.max(0) / 1_000_000).unwrap_or(u64::MAX)
}

/// Reads a few lines of each track, of those whose lines can be read one by one.
pub(crate) fn look<S: Source + ?Sized>(
    source: &Bounded<'_, S>,
    mkv: Option<&Matroska>,
    tracks: &mut [Track],
    limits: &Limits,
) -> Result<(), Error> {
    let Some(mkv) = mkv else {
        return Ok(());
    };
    for track in tracks.iter_mut().filter(|t| t.text()) {
        if source.stopped() == Some(Stop::Time) {
            track.unread = Some(Reason::Time);
        } else if let Err(e) = read::read(source, mkv, track, limits) {
            track.unread = Some(source_failed(source.stopped(), e)?);
        }
    }
    Ok(())
}

/// Counts what lies at `place`, for the tracks the file has no index of.
pub(crate) fn pass<S: Source + ?Sized>(
    source: &Bounded<'_, S>,
    report: &Report,
    mkv: Option<&Matroska>,
    place: &Place,
    tracks: &mut [Track],
    limits: &Limits,
) -> Result<(), Error> {
    let found = match (place.way, mkv) {
        (Way::Cluster(at), Some(mkv)) => read::from_cluster(
            source,
            mkv,
            at,
            place.length_ms,
            report.start_ns.unwrap_or(0),
            tracks,
            limits,
        ),
        (Way::Stretch(at, len, _), _) => {
            let stretch = Stretch::new(source, at, len);
            read::from_stretch(&stretch, place.at_ms, tracks, limits)
        }
        _ => Ok(()),
    };
    match found {
        Err(e) => source_failed(source.stopped(), e).map(|_| ()),
        Ok(()) => Ok(()),
    }
}

impl Track {
    fn fill(&mut self, entries: impl Iterator<Item = Entry>) {
        self.entries = entries.collect();
        self.entries.sort_by_key(|e| e.at_ms);
        if !self.entries.is_empty() {
            self.counted = Counted::Index;
        }
    }

    fn text(&self) -> bool {
        use Codec::{Ass, Ssa, SubRip, WebVtt};
        matches!(self.codec, SubRip | Ass | Ssa | WebVtt)
    }

    /// How many entries a line takes: a Blu-ray's subtitle has one that shows it and one that
    /// clears it.
    fn each(&self) -> usize {
        if self.codec == Codec::Pgs { 2 } else { 1 }
    }

    /// The minutes that have a line, and where each one's entries are.
    fn minutes(&self) -> BTreeMap<u64, std::ops::Range<usize>> {
        let mut minutes: BTreeMap<u64, std::ops::Range<usize>> = BTreeMap::new();
        for (i, entry) in self.entries.iter().enumerate() {
            let range = minutes.entry(entry.at_ms / MINUTE).or_insert(i..i);
            range.end = i + 1;
        }
        minutes
    }

    /// The track's numbers, with nothing judged.
    fn numbers(&self, minutes: u64) -> SubtitleTrack {
        let with_lines = self.minutes().len() as u64;
        let times = |i: usize| self.entries.get(i).map(|e| e.at_ms);
        let together = (0..self.entries.len())
            .filter(|&i| times(i) == times(i + 1) || (i > 0 && times(i) == times(i - 1)))
            .count();
        SubtitleTrack {
            stream: self.stream,
            counted: self.counted,
            lines: self.entries.len().div_ceil(self.each()) as u64,
            first_ms: times(0),
            last_ms: self.entries.last().map(|e| e.at_ms),
            minutes,
            minutes_with_lines: with_lines,
            together: together as u64,
            read: self.look.read,
            placed: self.look.placed,
            blank: self.look.blank,
            minutes_read: self.look.minutes,
            minutes_plain: self.look.minutes_plain,
            after_start: None,
            dialogue: None,
        }
    }
}

/// The lines of the track that most likely holds the film's dialogue, if one seems to.
pub(crate) fn spoken(tracks: &[Track], length_ms: Option<u64>) -> Option<Lines> {
    let minutes = length_ms?.div_ceil(MINUTE);
    let fullest = tracks
        .iter()
        .filter(|t| t.counted != Counted::Passages)
        .map(|t| (plain_share(&t.numbers(minutes)), t))
        .filter(|(share, _)| *share >= THROUGHOUT)
        .max_by(|(a, _), (b, _)| a.total_cmp(b))?
        .1;
    Some(Lines {
        starts: fullest.entries.iter().map(|e| e.at_ms).collect(),
        each: fullest.each(),
    })
}

/// The share of the film's minutes that have a plain line, as far as the lines read tell; all
/// lines count as plain where none were.
fn plain_share(n: &SubtitleTrack) -> f64 {
    let with_lines = n.minutes_with_lines as f64 / n.minutes.max(1) as f64;
    let plain = if n.minutes_read == 0 {
        1.0
    } else {
        n.minutes_plain as f64 / n.minutes_read as f64
    };
    with_lines * plain
}

/// Each track's numbers and findings, with why one is missing.
pub(crate) fn judge(
    tracks: &[Track],
    length_ms: Option<u64>,
) -> Vec<(SubtitleTrack, [Option<Reason>; 2])> {
    let minutes = length_ms.unwrap_or(0).div_ceil(MINUTE);
    let mut judged: Vec<(SubtitleTrack, [Option<Reason>; 2])> = Vec::new();
    for track in tracks {
        let mut n = track.numbers(minutes);
        let after = after_start(&n, track.lost);
        let dialogue = dialogue(
            &n,
            (track.unread, track.lost),
            matches!(track.codec, Codec::Ass | Codec::Ssa),
        );
        n.after_start = after.ok();
        n.dialogue = dialogue.ok();
        judged.push((n, [after.err(), dialogue.err()]));
    }
    // A track with few lines beside one with many doesn't hold the dialogue, whatever it does.
    let most = judged
        .iter()
        .filter(|(n, _)| n.dialogue == Some(true))
        .map(|(n, _)| n.minutes_with_lines)
        .max();
    for ((n, why), track) in judged.iter_mut().zip(tracks) {
        let all = n.counted != Counted::Passages && track.lost.is_none();
        let few = plain_share(n) <= NOW_AND_THEN && all;
        if n.dialogue.is_none()
            && few
            && n.lines > 0
            && most.is_some_and(|most| n.minutes_with_lines * 4 <= most)
        {
            n.dialogue = Some(false);
            if let Some(why) = why.get_mut(1) {
                *why = None;
            }
        }
    }
    judged
}

/// Whether the numbers show lines after the film's start. `lost` is why there may be more than were
/// counted: a track isn't called short for lines that weren't seen.
fn after_start(n: &SubtitleTrack, lost: Option<Reason>) -> Result<bool, Reason> {
    if n.read > 0 && n.blank == n.read {
        return Err(Reason::Empty);
    }
    if n.last_ms.is_some_and(|last| last >= FIRST) {
        return Ok(true);
    }
    if let Some(reason) = lost {
        return Err(reason);
    }
    if n.counted == Counted::Passages {
        return Err(Reason::NoIndex);
    }
    if n.minutes < JUDGED {
        return Err(Reason::Short);
    }
    Ok(false)
}

/// Whether the numbers show a track of dialogue. `placing` says whether lines of its format are
/// commonly put somewhere on the picture, so that unread ones tell little; `unread` is why they
/// weren't read, and `lost` why there may be more.
fn dialogue(
    n: &SubtitleTrack,
    (unread, lost): (Option<Reason>, Option<Reason>),
    placing: bool,
) -> Result<bool, Reason> {
    if n.counted == Counted::Passages {
        return Err(lost.unwrap_or(Reason::NoIndex));
    }
    if n.minutes < JUDGED {
        return Err(Reason::Short);
    }
    if n.lines == 0 || (n.read > 0 && n.blank == n.read) {
        return Err(lost.unwrap_or(Reason::Empty));
    }
    if placing && n.minutes_read == 0 {
        return Err(unread.unwrap_or(Reason::NoIndex));
    }
    let share = plain_share(n);
    if share >= THROUGHOUT && n.lines >= TALK * n.minutes_with_lines {
        return Ok(true);
    }
    if let Some(reason) = lost {
        return Err(reason);
    }
    if share <= NOW_AND_THEN && n.placed * 2 > n.read {
        return Ok(false);
    }
    Err(Reason::Unclear)
}

#[cfg(test)]
mod tests;
