//! Writing what the encoder put out: each part of a segment split into its pictures, with the
//! audio shown beside them.

use super::{Encoded, Encoding, frame_ns};
use crate::cut::Cut;
use crate::transcode::audio::Queue;
use crate::transcode::encoders::Shape;
use crate::transcode::hls::{Picture as Shown, Segment, VideoSetup};
use crate::transcode::order;
use crate::transcode::output::Output;
use crate::transcode::setup::Described;
use crate::transcode::units::{self, ParameterSets, Saying};
use crate::{Failure, failure};

/// A part of a segment, as one call of the encoder put it out.
pub(super) struct Part {
    /// The segment's number.
    pub(super) segment: usize,
    /// The encoder's output.
    pub(super) bytes: Vec<u8>,
    /// Each picture's time, in the order they were coded.
    pub(super) times: Vec<i64>,
    /// The time of the picture after it, if one came.
    pub(super) next_ns: Option<i64>,
    /// Whether the segment ends with it.
    pub(super) ends: bool,
}

/// The last segment's number, where the run must reach one.
#[derive(Clone, Copy)]
pub(super) struct Last<'a> {
    pub(super) number: Option<usize>,
    /// Where the source is noted as cut short.
    pub(super) cut: Option<&'a Cut>,
}

impl Last<'_> {
    /// Whether pictures that ended in segment `number` went as far as they must: to the last
    /// one, or to the end of a source cut short.
    pub(super) fn reached(self, number: Option<usize>) -> bool {
        self.number.is_none_or(|last| number == Some(last))
            || self.cut.is_some_and(|cut| cut.at().is_some())
    }
}

/// The segments being written, and what's been written so far.
pub(super) struct Writing<'a> {
    output: Box<dyn Output + 'a>,
    audio: Option<Queue>,
    video: VideoSetup,
    delay: i64,
    pub(super) last: Option<usize>,
    pub(super) cut: Option<&'a Cut>,
    frame_ns: i64,
    sets: ParameterSets,
    described: Described,
    /// What the encoder's units are made to say of it.
    saying: Option<Saying>,
    done: Encoded,
}

impl<'a> Writing<'a> {
    /// The segments of the pictures of `shape` that the encoder of interface `api` on `device`
    /// makes; to show them in order, a decoder holds back `reordered` at most.
    pub(super) fn new(
        encoding: Encoding<'a>,
        (api, device): (&'static str, String),
        (shape, reordered): (&Shape, usize),
    ) -> Self {
        let Encoding {
            wanted,
            frame_rate,
            colour,
            last,
            cut,
            output,
            audio,
            ..
        } = encoding;
        let video = VideoSetup {
            codec: wanted.codec,
            size: shape.size,
            colour,
            aspect: shape.aspect,
        };
        Self {
            output,
            audio,
            video,
            delay: order::delay(reordered, frame_ns(frame_rate)),
            last,
            cut,
            frame_ns: frame_ns(frame_rate),
            sets: ParameterSets::default(),
            described: Described::default(),
            saying: None,
            done: Encoded {
                api,
                device,
                size: shape.size,
                depth: shape.depth,
                ..Encoded::default()
            },
        }
    }

    /// The same, of pictures `described`, `saying` what the encoder's units don't.
    pub(super) fn describing(self, described: Described, saying: Option<Saying>) -> Self {
        Self {
            described,
            saying,
            ..self
        }
    }

    /// Sets the segments up, waiting for the audio's setup and, in a later run whose first picture is
    /// shown at `first_ns`, for the audio before it.
    pub(super) fn start(&mut self, first_ns: i64) -> Result<(), Failure> {
        let audio_setup = self.audio.as_mut().map(Queue::setup).transpose()?;
        self.output.set_streams(self.video, audio_setup);
        self.output.set_delay(self.delay);
        self.output.set_described(self.described);
        match &mut self.audio {
            Some(queue) => queue.start(first_ns),
            None => Ok(()),
        }
    }

    /// Writes `part`, with the audio shown before the next picture's time (or all that's left,
    /// without one).
    pub(super) fn write(&mut self, part: Part) -> Result<(), Failure> {
        let Part {
            segment,
            bytes,
            times,
            next_ns,
            ends,
        } = part;
        let codec = self.video.codec;
        let samples = match &self.saying {
            Some(saying) => units::samples_saying(codec, &bytes, &mut self.sets, Some(saying)),
            None => units::samples(codec, &bytes, &mut self.sets),
        };
        let samples = samples.map_err(failure)?;
        // The samples are copies: a segment isn't held in memory twice while it's written.
        drop(bytes);
        if samples.len() != times.len() {
            return Err(Failure::new(
                5,
                "the encoder put out other pictures than it took",
            ));
        }
        let frames = match &mut self.audio {
            Some(queue) => queue.until(next_ns)?,
            None => Vec::new(),
        };
        let pictures: Vec<Shown> = times
            .into_iter()
            .zip(samples)
            .map(|(ns, sample)| Shown { ns, sample })
            .collect();
        let last_ns = pictures.iter().map(|p| p.ns).max().unwrap_or(0);
        let segment = Segment {
            number: segment,
            pictures: &pictures,
            end_ns: next_ns.unwrap_or(last_ns.saturating_add(self.frame_ns)),
            audio: &frames,
            ends,
        };
        self.output.write(&segment, &self.sets)?;
        let done = &mut self.done;
        done.segments += u64::from(ends);
        done.pictures += pictures.len() as u64;
        done.video_bytes += pictures
            .iter()
            .map(|p| p.sample.data.len() as u64)
            .sum::<u64>();
        done.audio_frames += frames.len() as u64;
        Ok(())
    }

    pub(super) fn finish(self) -> Result<Encoded, Failure> {
        self.output.finish()?;
        Ok(self.done)
    }
}
