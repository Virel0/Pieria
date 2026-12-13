//! Burning in a picture subtitle track (PGS, DVB or VobSub) from a Matroska file: its packets
//! are held as stored and decoded as the pictures' times reach them, so a long track is never
//! held decoded. The picture showing at each time is laid on the video by
//! `pieria_subs::Picture::fitted`, its frame scaled to fit with its shape kept, centred and on
//! the bottom edge, as Melete places picture subtitles today; it's drawn once and its bitmaps
//! kept for as long as it shows, so the GPU uploads it once.
//!
//! Times only go forward: one before a time already asked for (IVF's timestamps come from the
//! file, in any order) is taken as that time, so no picture makes the track decode again from
//! its start. A picture that can't be laid on the output within the limits is left out, the
//! rest still burned in. Both are counted for the summary ([`Passed`]).

use std::cell::Cell;
use std::collections::VecDeque;
use std::rc::Rc;
use std::sync::Arc;

use pieria_core::Limits;
use pieria_gpu::decode::DecodeError;
use pieria_gpu::picture::burn::Bitmap;
use pieria_subs::{Packet, Picture};

use super::{Passed, renderer_limits};
use crate::pictures::Decoder;

/// One packet as the file stores it: its time on the pictures' timeline, its duration where
/// the file gives one, and its bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Held {
    pub(crate) pts_ns: i64,
    pub(crate) duration_ns: Option<i64>,
    pub(crate) data: Vec<u8>,
}

/// A picture subtitle track: its codec ID and CodecPrivate, which choose its decoder, and its
/// packets in the order stored.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Track {
    pub(crate) codec_id: String,
    pub(crate) private: Vec<u8>,
    pub(crate) packets: Vec<Held>,
}

impl Track {
    /// A fresh decoder for the track, if its codec is one of the picture formats.
    pub(crate) fn decoder(&self) -> Option<Decoder> {
        Decoder::for_matroska(&self.codec_id, &self.private, Limits::default())
    }
}

/// The track as the pictures' times reach it.
pub(crate) struct Shown {
    track: Arc<Track>,
    decoder: Option<Decoder>,
    /// The next packet to decode.
    next: usize,
    /// Pictures decoded that haven't started yet, in the order decoded.
    pending: VecDeque<Picture>,
    /// The last picture started, and its bitmaps once drawn at a size.
    current: Option<Picture>,
    drawn: Option<([u32; 2], Vec<Bitmap>)>,
    /// The time last asked for.
    last: Option<i64>,
    passed: Rc<Cell<Passed>>,
    /// Packets decoded, for tests that count the work.
    #[cfg(test)]
    decoded: usize,
}

impl Shown {
    /// The track from its start, counting what's passed over in `passed`.
    pub(crate) fn new(track: Arc<Track>, passed: Rc<Cell<Passed>>) -> Self {
        let decoder = track.decoder();
        Self {
            track,
            decoder,
            next: 0,
            pending: VecDeque::new(),
            current: None,
            drawn: None,
            last: None,
            passed,
            #[cfg(test)]
            decoded: 0,
        }
    }

    /// Counts what's passed over.
    fn count(&self, pass: impl FnOnce(&mut Passed)) {
        let mut passed = self.passed.get();
        pass(&mut passed);
        self.passed.set(passed);
    }

    /// The bitmaps of what shows at `time` on a picture of `size`.
    pub(crate) fn bitmaps(
        &mut self,
        time: i64,
        size: [u32; 2],
    ) -> Result<Vec<Bitmap>, DecodeError> {
        let time = match self.last {
            Some(last) if time < last => {
                self.count(|p| p.times = p.times.saturating_add(1));
                last
            }
            _ => time,
        };
        self.last = Some(time);
        self.advance(time);
        let Some(picture) = &self.current else {
            return Ok(Vec::new());
        };
        if picture.end_ns.is_some_and(|end| time >= end) {
            return Ok(Vec::new());
        }
        if let Some((drawn_at, bitmaps)) = &self.drawn
            && *drawn_at == size
        {
            return Ok(bitmaps.clone());
        }
        let fitted = picture.fitted(size[0], size[1], &renderer_limits(size));
        let placed = match fitted {
            Ok(placed) => placed,
            Err(_) => {
                // Drawn as nothing while it shows, and counted once.
                self.count(|p| p.pictures = p.pictures.saturating_add(1));
                self.drawn = Some((size, Vec::new()));
                return Ok(Vec::new());
            }
        };
        let bitmaps: Vec<Bitmap> = placed
            .into_iter()
            .map(|p| Bitmap {
                x: i32::try_from(p.x).unwrap_or(i32::MAX),
                y: i32::try_from(p.y).unwrap_or(i32::MAX),
                width: p.width,
                height: p.height,
                pixels: Arc::from(p.rgba),
                alpha: u8::MAX,
            })
            .collect();
        self.drawn = Some((size, bitmaps.clone()));
        Ok(bitmaps)
    }

    /// Makes the last picture started by `time` the current one, decoding packets until one
    /// gives a picture that starts later or none are left. A packet the decoder refuses as
    /// damaged is passed over, as `pieria subtitles --pictures` passes it over.
    fn advance(&mut self, time: i64) {
        loop {
            while let Some(started) = self.pending.pop_front_if(|p| p.start_ns <= time) {
                self.current = Some(started);
                self.drawn = None;
            }
            if !self.pending.is_empty() {
                return;
            }
            let (Some(held), Some(decoder)) =
                (self.track.packets.get(self.next), &mut self.decoder)
            else {
                return;
            };
            self.next += 1;
            #[cfg(test)]
            {
                self.decoded += 1;
            }
            let packet = Packet {
                pts_ns: held.pts_ns,
                duration_ns: held.duration_ns,
                data: &held.data,
            };
            if let Ok(pictures) = decoder.decode(&packet) {
                self.pending.extend(pictures);
            }
        }
    }
}

#[cfg(test)]
pub(crate) mod tests;
