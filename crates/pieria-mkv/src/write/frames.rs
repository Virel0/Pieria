//! Frames into blocks, and blocks into clusters (RFC 9559, sections 5.1.3 and 10).

use std::io::{Seek, Write};

use pieria_core::Error;

use super::blocks::{self, MAX_LACE};
use super::cues::Cue;
use super::element::{self, as_u64};
use super::{Cluster, WriteError, Writer, invalid};
use crate::{Frame, TrackKind, ids};

impl<W: Write + Seek> Writer<W> {
    /// Adds a frame, after any frames stored before it. Frames laced into one block come one
    /// after another, each with its place in the lace, as [`each_frame`](crate::each_frame)
    /// gives them, and are written as one block, with the first frame's duration, discard padding
    /// and block additions; additions on any other frame of a lace, or with a BlockAddID of 0,
    /// which RFC 9559 rules out, are refused. A frame with any of those goes in a BlockGroup,
    /// which carries them; any other in a SimpleBlock. A track whose MaxBlockAdditionID is lower
    /// than its frames' highest BlockAddID has it raised when the file is finished.
    pub fn frame(&mut self, frame: Frame) -> Result<(), WriteError> {
        self.close_attachments();
        self.started = true;
        let count = usize::from(frame.lace.count);
        if count > MAX_LACE {
            return Err(invalid("a lace of more than 256 frames").into());
        }
        if frame.lace.index > 0 && !frame.additions.is_empty() {
            return Err(invalid("block additions on a laced frame other than the first").into());
        }
        if frame.additions.iter().any(|m| m.id == 0) {
            return Err(invalid("a block addition with a BlockAddID of 0").into());
        }
        let same_block = self.pending.first().is_none_or(|first| {
            first.track == frame.track
                && first.timestamp == frame.timestamp
                && first.lace.count == frame.lace.count
        });
        if usize::from(frame.lace.index) != self.pending.len() || !same_block {
            return Err(invalid("a laced frame out of its place in its block").into());
        }
        if count <= 1 {
            self.block(std::slice::from_ref(&frame))?;
            pieria_core::buffers::give(frame.data);
            return Ok(());
        }
        self.pending.push(frame);
        if self.pending.len() == count {
            let mut frames = std::mem::take(&mut self.pending);
            let written = self.block(&frames);
            frames
                .drain(..)
                .for_each(|f| pieria_core::buffers::give(f.data));
            self.pending = frames;
            written?;
        }
        Ok(())
    }

    /// Writes one block of `frames`, which share a track and a timestamp.
    fn block(&mut self, frames: &[Frame]) -> Result<(), WriteError> {
        let Some(first) = frames.first() else {
            return Ok(());
        };
        let t = self
            .tracks
            .iter()
            .position(|t| t.number == first.track)
            .ok_or(invalid("a frame of a track the file doesn't list"))?;
        if let (Some(state), Some(highest)) = (
            self.tracks.get_mut(t),
            first.additions.iter().map(|m| m.id).max(),
        ) {
            state.max_addition = state.max_addition.max(highest);
        }
        let (kind, last) = self.tracks.get(t).map(|s| (s.kind, s.last)).unzip();
        let kind = kind.unwrap_or(TrackKind::Other(0));
        let video = kind == TrackKind::Video;
        let cluster = self.place(first.timestamp, video && first.keyframe)?;
        if let Some(open) = self.cluster.as_mut() {
            open.video |= video;
        }
        let relative = i16::try_from(first.timestamp.saturating_sub(cluster.timestamp))
            .map_err(|_| invalid("a block too far from its cluster's time"))?;
        let block_at = self.out.at;
        let group = first.duration.is_some()
            || first.discard_padding.is_some()
            || !first.additions.is_empty();
        self.scratch.clear();
        blocks::header(
            &mut self.scratch,
            frames,
            relative,
            first.keyframe && !group,
        )?;
        let data: u64 = frames.iter().map(|f| as_u64(f.data.len())).sum();
        let block_size = as_u64(self.scratch.len()).saturating_add(data);
        let mut head = Vec::with_capacity(24);
        if group {
            // The track's block before, relative to this one; else 0, which RFC 9559 reserves
            // for a block that can't be decoded alone but whose reference isn't known.
            let reference = (!first.keyframe).then(|| {
                last.flatten()
                    .map_or(0, |l| l.saturating_sub(first.timestamp))
            });
            self.rest.clear();
            blocks::group_rest(&mut self.rest, first, reference)?;
            let mut block = Vec::with_capacity(12);
            element::head(&mut block, ids::BLOCK, block_size)?;
            let group_size = as_u64(block.len())
                .saturating_add(block_size)
                .saturating_add(as_u64(self.rest.len()));
            element::head(&mut head, ids::BLOCK_GROUP, group_size)?;
            head.extend_from_slice(&block);
        } else {
            element::head(&mut head, ids::SIMPLE_BLOCK, block_size)?;
        }
        self.out.put(&head)?;
        self.out.put(&self.scratch)?;
        for f in frames {
            self.out.put(&f.data)?;
        }
        if group {
            self.out.put(&self.rest)?;
        }
        self.after_block(t, first, frames.len(), cluster, block_at)
    }

    /// The cluster a block at `timestamp` goes in: the open one, or a new one if the block is
    /// a video keyframe and the cluster holds video already, comes five seconds or more after
    /// the cluster's start, or is too far from it for a block's 16-bit relative time. Audio
    /// stored just before a keyframe so shares its cluster.
    fn place(&mut self, timestamp: i64, keyframe: bool) -> Result<Cluster, WriteError> {
        if let Some(cluster) = self.cluster {
            let since = timestamp.saturating_sub(cluster.timestamp);
            let fits = i16::try_from(since).is_ok() && since < self.cluster_ticks;
            if fits && !(keyframe && cluster.video) {
                return Ok(cluster);
            }
            self.close_cluster()?;
        }
        let cluster_time = timestamp.max(0);
        if timestamp.saturating_sub(cluster_time) < i64::from(i16::MIN) {
            return Err(Error::Unsupported {
                at: 0,
                what: "a block more than 32,768 ticks before the file's start",
            }
            .into());
        }
        let mut buf = Vec::with_capacity(24);
        element::id(&mut buf, ids::CLUSTER);
        buf.extend_from_slice(&element::UNKNOWN_SIZE);
        let at = self.out.at;
        let data_at = at.saturating_add(as_u64(buf.len()));
        element::uint(
            &mut buf,
            ids::CLUSTER_TIMESTAMP,
            cluster_time.unsigned_abs(),
        )?;
        self.out.put(&buf)?;
        let cluster = Cluster {
            at,
            data_at,
            timestamp: cluster_time,
            video: false,
            video_cued: false,
        };
        self.cluster = Some(cluster);
        Ok(cluster)
    }

    /// Notes what a block written at `block_at` changes: its track's last time, where the file
    /// ends, and the cues. Video keyframes are cued, and every subtitle block with its duration;
    /// each audio track's first keyframe in a cluster is cued if no video keyframe in that
    /// cluster is, which is settled when the cluster closes.
    fn after_block(
        &mut self,
        t: usize,
        first: &Frame,
        count: usize,
        cluster: Cluster,
        block_at: u64,
    ) -> Result<(), WriteError> {
        let scale = self.scale as f64;
        let Some(track) = self.tracks.get_mut(t) else {
            return Ok(());
        };
        let lasts = match (first.duration, track.default_duration_ns, track.last) {
            (Some(ticks), _, _) => ticks as f64,
            (None, Some(ns), _) => count as f64 * ns as f64 / scale,
            (None, None, Some(before)) => first.timestamp.saturating_sub(before).max(0) as f64,
            (None, None, None) => 0.0,
        };
        track.last = Some(first.timestamp);
        self.end_ticks = self.end_ticks.max(first.timestamp as f64 + lasts);
        let cued = match track.kind {
            TrackKind::Video | TrackKind::Audio => first.keyframe,
            TrackKind::Subtitle => true,
            _ => false,
        };
        let (Ok(time), true) = (u64::try_from(first.timestamp), cued) else {
            return Ok(());
        };
        let cue = Cue {
            time,
            track: track.number,
            cluster: cluster.at.saturating_sub(self.segment_at),
            relative: block_at.saturating_sub(cluster.data_at),
            duration: first.duration.filter(|_| track.kind == TrackKind::Subtitle),
        };
        match track.kind {
            TrackKind::Audio if track.cued_in == Some(cluster.at) => return Ok(()),
            TrackKind::Audio => {
                track.cued_in = Some(cluster.at);
                self.audio_cues.push(cue);
                return Ok(());
            }
            TrackKind::Video => {
                if let Some(open) = self.cluster.as_mut() {
                    open.video_cued = true;
                }
            }
            _ => {}
        }
        self.limits
            .elements(as_u64(self.cues.len()).saturating_add(1), 0)?;
        self.cues.push(cue);
        Ok(())
    }
}
