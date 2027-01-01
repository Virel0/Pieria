//! What the subtitle tracks hold: how many lines and when, from the file's index, and what a few
//! of them look like, read one by one. Dialogue runs through a film in plain lines at its foot;
//! signs and songs come now and then, put where the sign is.

mod read;

use std::collections::BTreeMap;

use pieria_core::{Error, Limits, Source};
use pieria_mkv::{CuePoint, Matroska};
use pieria_mp4::Movie;
use pieria_probe::{Codec, Details, Report};

use crate::bounded::Bounded;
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
}

/// The file's subtitle tracks with their lines counted, and a few of them read: from the index, or
/// by reading a file of no more than `whole` bytes.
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
        })
        .collect();
    let start_ns = i128::from(report.start_ns.unwrap_or(0));
    if let Some((mkv, cues)) = index.mkv {
        let at_ms = |ticks: u64| {
            let ns = i128::from(ticks) * i128::from(mkv.info.timestamp_scale);
            ms(ns - start_ns)
        };
        for track in &mut tracks {
            let id = track.id;
            let own = cues.iter().filter(|c| c.track == id);
            track.fill(own.map(|c| Entry {
                at_ms: at_ms(c.time),
                from: From::Cue(*c),
            }));
        }
        let size = source.size().unwrap_or(u64::MAX);
        if size <= whole && tracks.iter().any(|t| t.entries.is_empty()) {
            read::walk(source, mkv, &mut tracks, at_ms, limits)?;
        }
    }
    if let Some(movie) = index.movie.filter(|m| !m.fragmented) {
        for track in &mut tracks {
            let own = movie.tracks.iter().find(|t| u64::from(t.id) == track.id);
            let Some(own) = own else {
                continue;
            };
            let scale = i128::from(own.timescale.max(1));
            // An entry with no text between two lines is how MP4 says that nothing is shown.
            let empty = match track.codec {
                Codec::MovText => 2,
                Codec::WebVtt => 8,
                _ => 0,
            };
            let samples = pieria_mp4::samples(&own.sample_tables)?;
            let shown = samples
                .map_while(Result::ok)
                .filter(|s| s.size > empty)
                .map(|s| Entry {
                    at_ms: ms(i128::from(s.presentation_time) * 1_000_000_000 / scale - start_ns),
                    from: From::Nowhere,
                });
            track.fill(shown);
            // The tables are all there is: a track with no lines in them has none.
            track.counted = Counted::Index;
        }
    }
    Ok(tracks)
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
        if let Err(e) = read::read(source, mkv, track, limits) {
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
    length_ms: u64,
    tracks: &mut [Track],
    limits: &Limits,
) -> Result<(), Error> {
    let found = match (place.way, mkv) {
        (Way::Cluster(at), Some(mkv)) => read::from_cluster(
            source,
            mkv,
            at,
            length_ms,
            report.start_ns.unwrap_or(0),
            tracks,
            limits,
        ),
        (Way::Stretch(at, len), _) => {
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
pub(crate) fn spoken(tracks: &[Track], duration_ms: Option<u64>) -> Option<Lines> {
    let minutes = duration_ms?.div_ceil(MINUTE);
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
    duration_ms: Option<u64>,
) -> Vec<(SubtitleTrack, [Option<Reason>; 2])> {
    let minutes = duration_ms.unwrap_or(0).div_ceil(MINUTE);
    let mut judged: Vec<(SubtitleTrack, [Option<Reason>; 2])> = Vec::new();
    for track in tracks {
        let mut n = track.numbers(minutes);
        let after = after_start(&n);
        let dialogue = dialogue(
            &n,
            track.unread,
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
    for (n, why) in &mut judged {
        let few = plain_share(n) <= NOW_AND_THEN && n.counted != Counted::Passages;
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

fn after_start(n: &SubtitleTrack) -> Result<bool, Reason> {
    if n.read > 0 && n.blank == n.read {
        return Err(Reason::Empty);
    }
    if n.last_ms.is_some_and(|last| last >= FIRST) {
        return Ok(true);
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
/// commonly put somewhere on the picture, so that unread ones tell little.
fn dialogue(n: &SubtitleTrack, unread: Option<Reason>, placing: bool) -> Result<bool, Reason> {
    if n.counted == Counted::Passages {
        return Err(Reason::NoIndex);
    }
    if n.minutes < JUDGED {
        return Err(Reason::Short);
    }
    if n.lines == 0 || (n.read > 0 && n.blank == n.read) {
        return Err(Reason::Empty);
    }
    if placing && n.minutes_read == 0 {
        return Err(unread.unwrap_or(Reason::NoIndex));
    }
    let share = plain_share(n);
    if share >= THROUGHOUT && n.lines >= TALK * n.minutes_with_lines {
        return Ok(true);
    }
    if share <= NOW_AND_THEN && n.placed * 2 > n.read {
        return Ok(false);
    }
    Err(Reason::Unclear)
}

#[cfg(test)]
mod tests;
