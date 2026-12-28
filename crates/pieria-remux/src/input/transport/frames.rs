//! Cutting a transport stream's audio into frames. Its PES packets may start and end anywhere in
//! them, so the frames are found by their headers, each giving its length, and timed by the
//! packets: a packet's time is that of the first frame to start in it (H.222.0, 2.4.3.7), and
//! the frames after count on from there by their samples.

use pieria_core::{Error, Limits};
use pieria_headers::ac3::{SyncFrame, parse_syncframe};
use pieria_headers::{aac, latm};
use pieria_probe::Codec;
use pieria_ts::Stamps;

use super::{CLOCK, JUMPS_BACK, REORDER, unsupported};

/// The most bytes of E-AC-3 substreams kept as one frame: past any program's (8 independent
/// substreams of 8 dependent ones have 4 KiB at most each, but one program in one is what's
/// broadcast).
const GROUP: usize = 128 << 10;

/// How a stream's frames start.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    Adts,
    /// AAC in LATM: LOAS frames.
    Loas,
    /// AC-3 and E-AC-3.
    Ac3,
    /// MPEG audio, layers I to III.
    Mpeg,
}

impl Kind {
    pub(super) fn of(codec: &Codec) -> Result<Self, Error> {
        match codec {
            Codec::Aac => Ok(Self::Adts),
            Codec::AacLatm => Ok(Self::Loas),
            Codec::Ac3 | Codec::Eac3 => Ok(Self::Ac3),
            Codec::Mp1 | Codec::Mp2 | Codec::Mp3 => Ok(Self::Mpeg),
            _ => Err(unsupported(
                "copying audio other than AAC, AC-3, E-AC-3 or MPEG audio from a transport stream",
            )),
        }
    }
}

/// What a frame's header says of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Head {
    len: usize,
    /// Samples a second, and in the frame. A LOAS frame may leave its rate to an earlier one: 0.
    rate: u32,
    samples: u32,
    /// Whether it belongs to the frame before: an E-AC-3 substream after the first.
    joins: bool,
    /// What fMP4's setup says once for every frame: the object type or coding mode, and the
    /// channels.
    shape: (u8, u8),
}

impl Head {
    /// Whether it says all a track is set up from.
    pub(super) fn known(&self) -> bool {
        self.rate > 1
    }

    /// Samples a second.
    pub(super) fn rate(&self) -> u32 {
        self.rate
    }
}

/// What a place in the stream holds.
enum Look {
    Frame(Head),
    /// More data is needed to tell.
    More,
    Nothing,
}

fn look(kind: Kind, data: &[u8]) -> Look {
    let head = match kind {
        Kind::Adts => aac::parse_adts(data).map(|h| Head {
            len: h.frame_length,
            rate: h.sample_rate,
            samples: 1024 * u32::from(h.raw_blocks),
            joins: false,
            shape: (h.object_type, h.channel_configuration),
        }),
        Kind::Loas => return loas(data),
        Kind::Ac3 => parse_syncframe(data).map(|f| match f {
            SyncFrame::Ac3(f) => Head {
                len: f.size,
                rate: f.sample_rate,
                samples: 1536,
                joins: false,
                shape: (f.acmod, u8::from(f.lfe)),
            },
            SyncFrame::Eac3(f) => Head {
                len: f.size,
                rate: f.sample_rate,
                samples: 256 * u32::from(f.blocks),
                // Type 1 is a dependent substream.
                joins: f.stream_type == 1 || f.substream_id != 0,
                shape: (f.acmod, u8::from(f.lfe)),
            },
        }),
        Kind::Mpeg => pieria_mp3::Header::parse(data).map(|h| Head {
            len: h.frame_length(),
            rate: h.sample_rate(),
            samples: u32::try_from(h.samples()).unwrap_or(0),
            joins: false,
            shape: (h.layer, 0),
        }),
    };
    match head {
        Ok(h) if h.len > 0 && h.rate > 0 => Look::Frame(h),
        Err(Error::Truncated { .. }) => Look::More,
        _ => Look::Nothing,
    }
}

/// [`look`] for a LOAS frame, by its sync word and length alone.
fn loas(data: &[u8]) -> Look {
    let [a, b, c, ..] = *data else {
        return Look::More;
    };
    if (u16::from(a) << 3) | u16::from(b >> 5) != latm::LOAS_SYNC {
        return Look::Nothing;
    }
    Look::Frame(Head {
        len: latm::LOAS_HEADER + (usize::from(b & 0x1F) << 8 | usize::from(c)),
        rate: 0,
        samples: 1024,
        joins: false,
        shape: (0, 0),
    })
}

/// A frame cut out, E-AC-3's with the substreams that follow it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Cut {
    /// When it's shown, on the file's timeline.
    pub(super) time: i64,
    pub(super) head: Head,
    /// Its bytes, as the stream has them.
    pub(super) data: Vec<u8>,
}

impl Cut {
    /// Its bytes as an fMP4 sample whose track is set up for `first`: AAC without its ADTS
    /// header. A frame that the setup doesn't describe is refused.
    pub(super) fn sample(mut self, kind: Kind, first: &Head) -> Result<Vec<u8>, Error> {
        if (self.head.rate, self.head.shape) != (first.rate, first.shape) {
            return Err(unsupported(
                "audio that changes part way through a transport stream, in fMP4",
            ));
        }
        match kind {
            Kind::Adts if self.head.samples != 1024 => {
                return Err(unsupported("ADTS frames of several AAC frames, in fMP4"));
            }
            Kind::Adts => drop(self.data.drain(..aac_header(&self.data))),
            // A sample is six blocks (ETSI TS 102 366, F.2).
            Kind::Ac3 if self.head.samples != 1536 => {
                return Err(unsupported(
                    "E-AC-3 frames of fewer than six blocks, in fMP4",
                ));
            }
            Kind::Loas | Kind::Ac3 | Kind::Mpeg => {}
        }
        Ok(self.data)
    }

    /// An ADTS frame's AudioSpecificConfig, from its header: the object type in 5 bits, the
    /// rate's index and the channel configuration in 4 each, as an ADTS header has them.
    pub(super) fn aac_config(&self) -> Result<[u8; 2], Error> {
        let [_, _, b2, b3, ..] = *self.data else {
            return Err(unsupported("an ADTS frame without its header"));
        };
        let (object_type, rate) = ((b2 >> 6) + 1, (b2 >> 2) & 0x0F);
        let channels = (b2 & 1) << 2 | b3 >> 6;
        if channels == 0 {
            return Err(unsupported(
                "AAC whose channels its frames give, from a transport stream into fMP4",
            ));
        }
        Ok([object_type << 3 | rate >> 1, rate << 7 | channels << 3])
    }
}

fn aac_header(data: &[u8]) -> usize {
    aac::parse_adts(data).map_or(0, |h| h.header_size.min(data.len()))
}

/// Where the frames counted from last started.
#[derive(Debug, Clone, Copy)]
struct Base {
    time: i64,
    /// The samples since, at `rate`.
    samples: u64,
    rate: u32,
}

/// Cuts a stream's packets into frames.
#[derive(Debug)]
pub(super) struct Cutter {
    kind: Kind,
    data: Vec<u8>,
    /// How many bytes of `data` were gone over.
    at: usize,
    stamps: Stamps,
    /// Whether `at` is where a frame ended.
    synced: bool,
    /// None before the first time stated.
    base: Option<Base>,
    /// The rate of the last frame that gave one.
    rate: u32,
    /// The frame that substreams may still join.
    open: Option<Cut>,
    /// When the last frame given out is shown.
    last: Option<i64>,
}

impl Cutter {
    /// For frames of `kind`, at `rate` until one says its own.
    pub(super) fn new(kind: Kind, rate: u32) -> Self {
        Self {
            kind,
            data: Vec::new(),
            at: 0,
            stamps: Stamps::default(),
            synced: false,
            base: None,
            rate,
            open: None,
            last: None,
        }
    }

    /// Takes the next packet's data and stated time.
    pub(super) fn push(
        &mut self,
        data: &[u8],
        pts: Option<u64>,
        limits: &Limits,
    ) -> Result<(), Error> {
        self.data.drain(..self.at);
        self.stamps.drop(self.at);
        self.at = 0;
        let held = self.data.len().saturating_add(data.len());
        limits.allocation(u64::try_from(held).unwrap_or(u64::MAX), 0)?;
        self.stamps.note(self.data.len(), pts);
        self.data.extend_from_slice(data);
        Ok(())
    }

    /// The next whole frame, its stated times put on the file's timeline by `timeline`; none
    /// until more data comes, or at the stream's `end`.
    pub(super) fn next(
        &mut self,
        end: bool,
        timeline: impl Fn(u64) -> i64,
    ) -> Result<Option<Cut>, Error> {
        while let Some(head) = self.find(end) {
            let data = self.data.get(self.at..self.at + head.len);
            let data = data.unwrap_or_default();
            if head.joins {
                // A time for it is none for the frame after it.
                self.stamps.at(self.at);
                if let Some(open) = &mut self.open
                    && open.data.len() + data.len() <= GROUP
                {
                    open.data.extend_from_slice(data);
                }
                self.at += head.len;
                continue;
            }
            let data = data.to_vec();
            let stated = self.stamps.at(self.at).map(&timeline);
            self.at += head.len;
            let next = self.timed(stated, head, data);
            let whole = std::mem::replace(&mut self.open, next);
            if let Some(cut) = self.in_order(whole)? {
                return Ok(Some(cut));
            }
        }
        let last = if end { self.open.take() } else { None };
        self.in_order(last)
    }

    /// Times a frame by the time `stated` for it, or by the samples since the last such time.
    /// One before any is left out.
    fn timed(&mut self, stated: Option<i64>, mut head: Head, data: Vec<u8>) -> Option<Cut> {
        if self.kind == Kind::Loas {
            let element = data.get(latm::LOAS_HEADER..).unwrap_or_default();
            head.rate = latm::element_config(element).map_or(self.rate, |c| c.audio.sample_rate);
        }
        let rate = head.rate.max(1);
        self.rate = rate;
        let mut base = match (stated, self.base) {
            (Some(time), _) => Base {
                time,
                samples: 0,
                rate,
            },
            (None, Some(b)) if b.rate == rate => b,
            (None, Some(b)) => Base {
                time: b.now(),
                samples: 0,
                rate,
            },
            (None, None) => return None,
        };
        let time = base.now();
        base.samples = base.samples.saturating_add(u64::from(head.samples));
        self.base = Some(base);
        Some(Cut { time, head, data })
    }

    /// `cut`, unless it isn't shown after the last: a frame sent again, or one that overlaps
    /// another by a clock set back a little. One set back further is refused.
    fn in_order(&mut self, cut: Option<Cut>) -> Result<Option<Cut>, Error> {
        let Some(cut) = cut else {
            return Ok(None);
        };
        if let Some(last) = self.last.filter(|&last| cut.time <= last) {
            if cut.time < last.saturating_sub(REORDER) {
                return Err(unsupported(JUMPS_BACK));
            }
            return Ok(None);
        }
        self.last = Some(cut.time);
        Ok(Some(cut))
    }

    /// Goes to the next frame there is all of. A header is taken for a frame's where another
    /// follows at the frame's end. After a frame, one that none follows is a frame too, damage
    /// having come after it, unless a frame starts inside: then bytes of this one were lost.
    fn find(&mut self, end: bool) -> Option<Head> {
        while let Some(rest) = self.data.get(self.at..).filter(|r| !r.is_empty()) {
            let sure = match self.sure(rest, end) {
                Look::Frame(head) => return self.found(head),
                Look::More if !end => return None,
                Look::More | Look::Nothing => false,
            };
            if self.synced
                && !sure
                && let Look::Frame(head) = look(self.kind, rest)
                && rest.len() >= head.len
            {
                let mut inside = false;
                for from in 1..head.len {
                    match self.sure(rest.get(from..).unwrap_or_default(), end) {
                        Look::Frame(_) => {
                            inside = true;
                            break;
                        }
                        Look::More if !end => return None,
                        Look::More | Look::Nothing => {}
                    }
                }
                if !inside {
                    return self.found(head);
                }
            }
            self.at += 1;
            self.synced = false;
        }
        None
    }

    fn found(&mut self, head: Head) -> Option<Head> {
        self.synced = true;
        Some(head)
    }

    /// A frame at the start of `data` that another follows, or the stream's `end`.
    fn sure(&self, data: &[u8], end: bool) -> Look {
        let Look::Frame(head) = look(self.kind, data) else {
            return look(self.kind, data);
        };
        match data.get(head.len..) {
            None => Look::More,
            Some([]) if end => Look::Frame(head),
            Some(next) => match look(self.kind, next) {
                Look::Frame(_) => Look::Frame(head),
                other => other,
            },
        }
    }
}

impl Base {
    fn now(&self) -> i64 {
        let ticks = u128::from(self.samples) * u128::from(CLOCK) / u128::from(self.rate.max(1));
        self.time
            .saturating_add(i64::try_from(ticks).unwrap_or(i64::MAX))
    }
}

#[cfg(test)]
mod tests;
