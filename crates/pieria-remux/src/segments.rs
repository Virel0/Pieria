//! Which segment each frame goes in, and in what order: frames are put in decode-time order
//! across the two tracks, as a muxer interleaves them, and a segment starts at the video
//! keyframe shown at its start time. Audio decoded before that keyframe stays in the segment
//! before, as in ffmpeg's HLS copies Melete makes, where a segment is split at the keyframe's
//! packet (`docs/observations/remux-timing.md`).

use std::collections::VecDeque;

use crate::{Clock, Packet, Role};

/// Puts frames into segments.
#[derive(Debug)]
pub struct Segmenter {
    /// Each segment's start: its keyframe's presentation time in the video's ticks.
    starts: Vec<i64>,
    /// The segment being filled, once the copy's first keyframe has come.
    current: Option<usize>,
    /// The segment the copy starts with.
    first: usize,
    clocks: (Clock, Option<Clock>),
    video: VecDeque<Packet>,
    audio: VecDeque<Packet>,
    /// Whether every audio frame has come.
    audio_ended: bool,
    /// How many seconds of a track wait for the other's frames; any number without.
    wait: Option<u32>,
}

impl Segmenter {
    /// For segments starting at `starts` (keyframe presentation times in the video's ticks, in
    /// order), copying from segment `first` on. From the first segment, every frame from the
    /// file's start goes in it; from a later one, frames before its keyframe are dropped.
    pub fn new(starts: Vec<i64>, first: usize, clocks: (Clock, Option<Clock>)) -> Self {
        Self {
            current: (first == 0).then_some(0),
            starts,
            first,
            clocks,
            video: VecDeque::new(),
            audio: VecDeque::new(),
            audio_ended: false,
            wait: None,
        }
    }

    /// Holds no more than `seconds` of a track while the other's frames don't come: for a file
    /// where one may stop part way, whose rest would all be held.
    pub fn waiting_at_most(mut self, seconds: u32) -> Self {
        self.wait = Some(seconds);
        self
    }

    /// Takes the next frame of a track, in its decode order, and gives back the frames now
    /// placed, in order, each with its segment.
    pub fn push(&mut self, packet: Packet) -> Vec<(usize, Packet)> {
        match packet.role {
            Role::Video => self.video.push_back(packet),
            Role::Audio => self.audio.push_back(packet),
        }
        self.place(false)
    }

    /// Says that no more audio comes, and gives back the video frames that waited for it: those
    /// after them aren't held.
    pub fn end_audio(&mut self) -> Vec<(usize, Packet)> {
        self.audio_ended = true;
        self.place(false)
    }

    /// Places the frames still held, at the end of the copy.
    pub fn finish(&mut self) -> Vec<(usize, Packet)> {
        self.place(true)
    }

    /// Whether the copy has reached its last segment. It hasn't when a start isn't the time of
    /// a keyframe the copy met, and the segments from there on would be missing.
    pub fn reached_last(&self) -> bool {
        self.current == Some(self.starts.len().saturating_sub(1))
    }

    fn place(&mut self, end: bool) -> Vec<(usize, Packet)> {
        let has_audio = self.clocks.1.is_some();
        let mut out = Vec::new();
        loop {
            let take_video = match (self.video.front(), self.audio.front()) {
                (Some(v), Some(a)) => !self.before(a, v),
                (Some(_), None) => {
                    !has_audio || self.audio_ended || end || self.waited(&self.video, self.clocks.0)
                }
                (None, Some(_)) => false,
                (None, None) => break,
            };
            let packet = if take_video {
                self.video.pop_front()
            } else if end
                || self.video.front().is_some()
                || self.waited(&self.audio, self.clocks.1.unwrap_or(self.clocks.0))
            {
                self.audio.pop_front()
            } else {
                None
            };
            let Some(packet) = packet else {
                break;
            };
            if packet.role == Role::Video {
                self.maybe_cut(&packet);
            }
            if let Some(segment) = self.current {
                out.push((segment, packet));
            }
        }
        out
    }

    /// Whether the first frame of `track` has waited as long as one may.
    fn waited(&self, track: &VecDeque<Packet>, clock: Clock) -> bool {
        let (Some(wait), Some(first), Some(last)) = (self.wait, track.front(), track.back()) else {
            return false;
        };
        let most = i64::from(wait).saturating_mul(i64::from(clock.timescale));
        last.dts.saturating_sub(first.dts) > most
    }

    /// Whether audio frame `a` is decoded before video frame `v`; a tie puts the video first.
    fn before(&self, a: &Packet, v: &Packet) -> bool {
        let video = i128::from(self.clocks.0.timescale);
        let audio = i128::from(self.clocks.1.map_or(1, |c| c.timescale));
        i128::from(a.dts) * video < i128::from(v.dts) * audio
    }

    /// Starts the next segment when `v` is its keyframe.
    fn maybe_cut(&mut self, v: &Packet) {
        if !v.keyframe {
            return;
        }
        let next = self.current.map_or(self.first, |c| c.saturating_add(1));
        // Within a tick: start times come in nanoseconds and are rounded to the track's ticks.
        let starts_here = self
            .starts
            .get(next)
            .is_some_and(|s| s.abs_diff(v.pts) <= 1);
        if starts_here {
            self.current = Some(next);
        }
    }
}

#[cfg(test)]
mod tests;
