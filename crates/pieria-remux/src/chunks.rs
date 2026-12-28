//! Frames grouped into chunks, a video keyframe and what follows it up to the next, each frame
//! with its duration: what one fMP4 fragment holds, and how ffmpeg's HLS copies Melete makes
//! split a stream (`docs/observations/remux-timing.md`).

use std::collections::VecDeque;

use crate::{Clock, Packet, Role};

/// A frame ready to write.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Frame {
    /// When it's shown, in its track's ticks.
    pub pts: i64,
    /// When it's decoded, in its track's ticks.
    pub dts: i64,
    /// How long it lasts in ticks: up to the next frame of its track (by decode time for
    /// video, presentation time for audio); for the last of its track in its chunk, as the
    /// file says where it says, or for the track's last frame as long as the frame before it.
    pub duration: u64,
    /// Whether playback can start at it.
    pub keyframe: bool,
    /// Its bytes, as stored.
    pub data: Vec<u8>,
}

/// A video keyframe and the frames after it up to the next, with the audio placed among them.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Chunk {
    /// The segment it's in.
    pub segment: usize,
    /// Its video frames, in decode order.
    pub video: Vec<Frame>,
    /// Its audio frames, in order.
    pub audio: Vec<Frame>,
}

/// How many seconds of sound a chunk takes where the video has stopped.
const ALONE: i64 = 60;

/// Groups placed frames into chunks.
#[derive(Debug, Default)]
pub struct Chunker {
    /// Chunks still taking frames, the newest last, with their numbers.
    open: VecDeque<(usize, Chunk)>,
    /// Chunks made so far.
    made: usize,
    /// Each track's last frame, waiting for the next to give its duration, with its chunk.
    waiting: [Option<(usize, Packet)>; 2],
    /// Each track's last duration, for a last frame the file gives none.
    last_duration: [u64; 2],
    /// How many seconds a frame waits for the next of its track, and the tracks' clocks; any
    /// number without.
    wait: Option<(u32, [Clock; 2])>,
}

impl Chunker {
    /// An empty chunker.
    pub fn new() -> Self {
        Self::default()
    }

    /// Holds no chunk for a frame whose track has none for `seconds` after it, by the tracks'
    /// clocks, the video's then the audio's: the frame lasts as long as the one before it.
    pub fn waiting_at_most(mut self, seconds: u32, clocks: (Clock, Option<Clock>)) -> Self {
        self.wait = Some((seconds, [clocks.0, clocks.1.unwrap_or(clocks.0)]));
        self
    }

    /// Takes the next placed frame, as the [`Segmenter`](crate::Segmenter) gives them, and
    /// gives back the chunks now complete.
    pub fn push(&mut self, segment: usize, packet: Packet) -> Vec<Chunk> {
        // Audio decoded before the copy's first keyframe goes in that keyframe's chunk, as
        // ffmpeg's first chunk holds it, rather than in a chunk of its own.
        let leading_audio = self.made == 1
            && self.waiting[0].is_none()
            && self.open.back().is_some_and(|(_, c)| c.segment == segment);
        let starts_chunk = self.open.is_empty()
            || self.sound_alone(&packet)
            || (packet.role == Role::Video && packet.keyframe && !leading_audio)
            || self.open.back().is_some_and(|(_, c)| c.segment != segment);
        if starts_chunk {
            self.open.push_back((
                self.made,
                Chunk {
                    segment,
                    ..Chunk::default()
                },
            ));
            self.made = self.made.saturating_add(1);
        }
        let current = self.made.saturating_sub(1);
        let track = usize::from(packet.role == Role::Audio);
        self.let_go(track, packet.dts);
        let time = |p: &Packet| if p.role == Role::Video { p.dts } else { p.pts };
        if let Some(slot) = self.waiting.get_mut(track)
            && let Some((chunk, previous)) = slot.replace((current, packet))
        {
            let next = slot.as_ref().map_or(time(&previous), |(_, p)| time(p));
            let duration = u64::try_from(next.saturating_sub(time(&previous))).unwrap_or(0);
            if let Some(last) = self.last_duration.get_mut(track) {
                *last = duration;
            }
            // A chunk's last frame of a track lasts as the file says, where it says, as in
            // ffmpeg's fMP4 fragments: the next fragment then starts where it ends.
            let duration = match previous.duration {
                Some(stored) if chunk != current => stored,
                _ => duration,
            };
            self.file(chunk, previous, duration);
        }
        self.complete()
    }

    /// Whether `packet` is sound more than [`ALONE`] seconds into a chunk whose video has stopped,
    /// where nothing is to wait for the video: the chunk would hold the rest of the file.
    fn sound_alone(&self, packet: &Packet) -> bool {
        let Some((_, [_, clock])) = self.wait else {
            return false;
        };
        let first = (self.open.back()).and_then(|(_, c)| c.audio.first());
        packet.role == Role::Audio
            && self.waiting[0].is_none()
            && first.is_some_and(|f| {
                packet.dts.saturating_sub(f.dts) > ALONE.saturating_mul(i64::from(clock.timescale))
            })
    }

    /// Files the frame the other track waits with, where one of track `track` decoded at `dts`
    /// comes more than the longest wait after it.
    fn let_go(&mut self, track: usize, dts: i64) {
        let Some((seconds, [video, audio])) = self.wait else {
            return;
        };
        let (own, clock) = if track == 0 {
            (video, audio)
        } else {
            (audio, video)
        };
        let other = 1 - track.min(1);
        let in_time = |waits: &Packet| {
            let latest = i128::from(waits.dts) * i128::from(own.timescale)
                + i128::from(seconds) * i128::from(own.timescale) * i128::from(clock.timescale);
            i128::from(dts) * i128::from(clock.timescale) <= latest
        };
        let slot = self.waiting.get_mut(other);
        if let Some((chunk, packet)) = slot.and_then(|s| s.take_if(|(_, p)| !in_time(p))) {
            let lasts = self.last_duration.get(other).copied().unwrap_or(0);
            self.file(chunk, packet, lasts);
        }
    }

    /// Gives back the chunks still open, at the end of the copy.
    pub fn finish(&mut self) -> Vec<Chunk> {
        for track in 0..2 {
            let last = self.last_duration.get(track).copied().unwrap_or(0);
            if let Some((chunk, packet)) = self.waiting.get_mut(track).and_then(Option::take) {
                let duration = packet.duration.unwrap_or(last);
                self.file(chunk, packet, duration);
            }
        }
        self.open.drain(..).map(|(_, c)| c).collect()
    }

    /// Puts a frame, its duration now known, in its chunk.
    fn file(&mut self, chunk: usize, packet: Packet, duration: u64) {
        let Some((_, c)) = self.open.iter_mut().find(|(n, _)| *n == chunk) else {
            return;
        };
        let frame = Frame {
            pts: packet.pts,
            dts: packet.dts,
            duration,
            keyframe: packet.keyframe,
            data: packet.data,
        };
        match packet.role {
            Role::Video => c.video.push(frame),
            Role::Audio => c.audio.push(frame),
        }
    }

    /// The chunks before the newest that no waiting frame still belongs to.
    fn complete(&mut self) -> Vec<Chunk> {
        let oldest_waiting = self
            .waiting
            .iter()
            .flatten()
            .map(|(chunk, _)| *chunk)
            .min()
            .unwrap_or(usize::MAX);
        let mut out = Vec::new();
        while self.open.len() > 1 {
            match self.open.front() {
                Some((n, _)) if *n < oldest_waiting => {
                    if let Some((_, c)) = self.open.pop_front() {
                        out.push(c);
                    }
                }
                _ => break,
            }
        }
        out
    }
}

#[cfg(test)]
mod tests;
