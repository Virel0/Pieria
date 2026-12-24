//! Whether a seek into Matroska lost the start of its audio. A keyframe is decoded before it's
//! shown, and a muxer that orders blocks by the time they're shown stores the audio between the
//! two ahead of the keyframe: in the cluster before, where the keyframe starts one. The cue
//! names only the keyframe's cluster.

use pieria_core::{Error, Limits, Source};
use pieria_mkv::Matroska;
use pieria_remux::{Clock, Packet, Role, Tracks};

/// The longest AC-3 or E-AC-3 frame, 32 ms: for audio whose file gives no duration.
const LONGEST_FRAME_NS: i128 = 32_000_000;
/// Matroska's usual tick, by which two rounded times may be nearer than they are.
const TICK_NS: i128 = 1_000_000;

pub(super) struct Lead<'a> {
    mkv: &'a Matroska,
    clocks: (Clock, Clock),
    /// How long one of the audio's frames lasts, where its codec says.
    frame_ns: Option<i128>,
    /// The cluster the seek reads from.
    at: u64,
    /// The decode times of the first video and audio frames, in nanoseconds.
    first: (Option<i128>, Option<i128>),
}

impl<'a> Lead<'a> {
    pub(super) fn new(
        mkv: &'a Matroska,
        tracks: &Tracks,
        clocks: (Clock, Option<Clock>),
        at: u64,
    ) -> Self {
        Self {
            mkv,
            clocks: (clocks.0, clocks.1.unwrap_or(clocks.0)),
            frame_ns: tracks.audio_samples.map(|(rate, samples)| {
                i128::from(samples) * 1_000_000_000 / i128::from(rate.max(1))
            }),
            at,
            first: (None, None),
        }
    }

    /// Takes the seek's next frame. Once both tracks have come, whether another audio frame
    /// would fit between the keyframe's decode time and the first one read.
    pub(super) fn missing(&mut self, packet: &Packet) -> Option<bool> {
        let ns = |t: i128, c: Clock| t * 1_000_000_000 / i128::from(c.timescale.max(1));
        match packet.role {
            Role::Video => {
                let time = ns(packet.dts.into(), self.clocks.0);
                self.first.0.get_or_insert(time);
            }
            Role::Audio => {
                let time = ns(packet.dts.into(), self.clocks.1);
                self.first.1.get_or_insert(time);
                let stored = packet.duration.filter(|&d| d > 0);
                let stored = stored.map(|d| ns(d.into(), self.clocks.1));
                self.frame_ns = self.frame_ns.or(stored);
            }
        }
        let (video, audio) = (self.first.0?, self.first.1?);
        let frame = self.frame_ns.unwrap_or(LONGEST_FRAME_NS);
        Some(audio - video + TICK_NS >= frame)
    }

    /// The nearest cluster before the seek's that a cue names.
    pub(super) fn cluster_before(
        &self,
        source: &impl Source,
        limits: &Limits,
    ) -> Result<Option<u64>, Error> {
        Ok(pieria_mkv::read_cues(source, self.mkv, limits)?
            .iter()
            .map(|cue| cue.cluster_at)
            .filter(|&at| at < self.at)
            .max())
    }
}
