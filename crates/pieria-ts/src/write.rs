//! Writing MPEG transport streams for HLS: the chunks ffmpeg's HLS muxer writes when it copies
//! H.264 or HEVC video and its audio, or audio alone, into MPEG-TS segments, written from ITU-T
//! H.222.0, with what ffmpeg does beyond the specification learned by observing its output
//! (`docs/observations/ts-writing.md`, rules in `docs/decisions/ts-writer.md` and
//! `docs/decisions/ts-audio-only.md`).
//!
//! A [`Writer`] is set up with its streams, then given each chunk's frames in decode order:
//! [`Writer::start_chunk`] writes the program tables, [`Writer::write_frame`] a frame's PES
//! packet (audio frames are held and grouped, as ffmpeg groups them), and [`Writer::end_chunk`]
//! the audio still held. Each chunk is a transport stream of its own, and chunks written one
//! after another join into one: continuity counters run on across them.

mod adts;
mod h264;
mod hevc;
mod packets;

use pieria_core::Error;

use packets::{Start, pes_header};

/// What ffmpeg's muxer adds to every time, even with `-copyts`: 1.4 seconds, in 90 kHz ticks.
/// The writer adds it too.
pub const MUX_DELAY: i64 = 126_000;
/// How far a program clock reference runs behind its frame's decode time, in 90 kHz ticks.
const PCR_LEAD: i64 = 63_000;
/// The most audio data one PES packet holds, unless one frame is larger.
const AUDIO_PES_BYTES: usize = 2930;
/// How long after its first frame a PES packet's audio may start, in 90 kHz ticks.
const AUDIO_PES_SPAN: i64 = 31_500;
/// The stream carrying the program map.
const PMT_PID: u16 = 0x1000;
/// A 33-bit clock's range.
const WRAP: i64 = 1 << 33;

/// A stream to write.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StreamSetup {
    /// Its packet ID: 0x0010 to 0x1FFE, other than 0x1000, which carries the program map.
    /// ffmpeg numbers its streams from 0x0100.
    pub pid: u16,
    /// What it carries.
    pub codec: Codec,
    /// Its language, three lowercase letters of ISO 639-2, given in the program map for an
    /// audio stream. Ignored for video, as ffmpeg gives none there.
    pub language: Option<[u8; 3]>,
}

/// A stream's codec, with what the writer needs to know about it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Codec {
    /// H.264, from frames whose NAL units each follow their length, as MP4 and Matroska store
    /// them; `record` is the stream's configuration record (`avcC`, or Matroska's codec private
    /// data), giving the length's size and the parameter sets.
    H264 {
        /// The configuration record.
        record: Vec<u8>,
    },
    /// HEVC, from frames whose NAL units each follow their length; `record` is the stream's
    /// configuration record (`hvcC`, or Matroska's codec private data), giving the length's
    /// size and the units put before keyframes.
    Hevc {
        /// The configuration record.
        record: Vec<u8>,
    },
    /// H.264 or HEVC, from frames that are Annex B access units already, as a transport stream
    /// carries them: written as they are, after an access unit delimiter where they start with
    /// none (H.222.0, 2.14.1 and 2.17.1).
    AnnexB {
        /// HEVC, rather than H.264.
        hevc: bool,
    },
    /// AAC, from raw frames; `config` is the AudioSpecificConfig, from which each frame's ADTS
    /// header is made. Its object type must be 1 to 4 and its channel configuration 1 to 7, as
    /// an ADTS header has room for no others.
    Aac {
        /// The AudioSpecificConfig.
        config: Vec<u8>,
    },
    /// AAC whose frames each follow their ADTS header already, written as they are.
    Adts,
    /// AAC in LATM, whose LOAS frames are written as they are (stream type 0x11), as ffmpeg
    /// copies them (`docs/observations/aac-latm.md`).
    AacLatm,
    /// AC-3, whose frames are written as they are.
    Ac3,
    /// E-AC-3, whose frames are written as they are.
    Eac3,
    /// MP3, whose frames are written as they are. Its stream type depends on its rate.
    Mp3 {
        /// Samples per second.
        sample_rate: u32,
    },
}

/// One frame to write.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Frame<'a> {
    /// Its stream, by place in the setups the writer was made with.
    pub stream: usize,
    /// When it's shown, in 90 kHz ticks on the source's own timeline: the writer adds
    /// [`MUX_DELAY`] and wraps the result to 33 bits.
    pub pts: i64,
    /// When it's decoded, likewise.
    pub dts: i64,
    /// Whether playback can start from it (for video, an IDR picture or a recovery point).
    pub keyframe: bool,
    /// Its data, as the source container stores it.
    pub data: &'a [u8],
}

/// Writes transport stream chunks; see the [module](self) documentation.
#[derive(Debug, Clone)]
pub struct Writer {
    streams: Vec<Stream>,
    /// The stream whose packets carry the program clock: the first video stream, or without
    /// one the first stream.
    clock: usize,
    pat: Vec<u8>,
    pmt: Vec<u8>,
    pat_counter: u8,
    pmt_counter: u8,
    /// A video frame's PES packet being put together, kept between frames so its memory is
    /// reused.
    pes: Vec<u8>,
}

#[derive(Debug, Clone)]
struct Stream {
    pid: u16,
    counter: u8,
    kind: Kind,
}

#[derive(Debug, Clone)]
enum Kind {
    Video(Video),
    Audio(Audio),
}

/// How a video stream's frames become Annex B access units.
#[derive(Debug, Clone)]
enum Video {
    H264(h264::AnnexB),
    Hevc(hevc::AnnexB),
    /// Frames that are access units already; whether they're HEVC's.
    Whole(bool),
}

impl Video {
    fn convert(&mut self, frame: &[u8], keyframe: bool, out: &mut Vec<u8>) -> Result<(), Error> {
        match self {
            Self::H264(v) => v.convert(frame, keyframe, out),
            Self::Hevc(v) => v.convert(frame, keyframe, out),
            Self::Whole(hevc) => {
                let delimiter = match hevc {
                    true => hevc::delimiter_before(frame),
                    false => h264::delimiter_before(frame),
                };
                out.extend_from_slice(delimiter);
                out.extend_from_slice(frame);
                Ok(())
            }
        }
    }
}

/// An audio stream, and the frames it holds for its next PES packet.
#[derive(Debug, Clone)]
struct Audio {
    stream_id: u8,
    adts: Option<adts::Header>,
    held: Vec<u8>,
    pts: i64,
    dts: i64,
    /// Whether its packets carry the program clock, as they do when there's no video.
    clock: bool,
}

impl Writer {
    /// A writer for `streams`, each on a packet ID of its own: streams including an H.264 or
    /// HEVC one, whose packets carry the program clock (the first's do), or a single audio stream,
    /// whose PES packets each start with a clock reference, as ffmpeg writes audio alone.
    /// Several audio streams without video weren't observed, and are refused.
    pub fn new(streams: &[StreamSetup]) -> Result<Self, Error> {
        let video = streams.iter().position(|s| {
            matches!(
                s.codec,
                Codec::H264 { .. } | Codec::Hevc { .. } | Codec::AnnexB { .. }
            )
        });
        let clock = match (video, streams.len()) {
            (Some(i), _) => i,
            (None, 1) => 0,
            (None, _) => {
                return Err(Error::Unsupported {
                    at: 0,
                    what: "a set of streams without video, other than one audio stream",
                });
            }
        };
        let mut built = Vec::with_capacity(streams.len());
        let mut entries = Vec::new();
        for (i, setup) in streams.iter().enumerate() {
            let pid = setup.pid;
            let taken = streams
                .get(..i)
                .unwrap_or_default()
                .iter()
                .any(|s| s.pid == pid);
            if !(0x0010..=0x1FFE).contains(&pid) || pid == PMT_PID || taken {
                return Err(invalid("a stream's packet ID is reserved or already taken"));
            }
            let (stream_type, mut kind, descriptors) = describe(setup)?;
            if let Kind::Audio(audio) = &mut kind {
                audio.clock = i == clock;
            }
            entries.push((stream_type, pid, descriptors));
            built.push(Stream {
                pid,
                counter: 0,
                kind,
            });
        }
        let clock_pid = built.get(clock).map_or(0, |s| s.pid);
        let pmt = packets::program_map(clock_pid, &entries)?;
        Ok(Self {
            streams: built,
            clock,
            pat: packets::program_association(PMT_PID),
            pmt,
            pat_counter: 0,
            pmt_counter: 0,
            pes: Vec::new(),
        })
    }

    /// Starts a chunk: writes the program association table and the program map to `out`.
    pub fn start_chunk(&mut self, out: &mut Vec<u8>) {
        packets::section(out, 0, &mut self.pat_counter, &self.pat);
        packets::section(out, PMT_PID, &mut self.pmt_counter, &self.pmt);
    }

    /// Writes `frame` to `out`: a video frame as a PES packet of its own, converted to an
    /// Annex B access unit; an audio frame into the PES packet its stream is putting together,
    /// first writing the one held if this frame doesn't fit in it.
    pub fn write_frame(&mut self, frame: &Frame<'_>, out: &mut Vec<u8>) -> Result<(), Error> {
        let clock = frame.stream == self.clock;
        let stream = self.streams.get_mut(frame.stream).ok_or(invalid(
            "a frame for a stream the writer wasn't set up with",
        ))?;
        match &mut stream.kind {
            Kind::Video(annex_b) => {
                let pes = &mut self.pes;
                pes.clear();
                pes.extend_from_slice(&pes_header(packets::VIDEO_ID, frame.pts, frame.dts, None));
                annex_b.convert(frame.data, frame.keyframe, pes)?;
                // A clock reference starts each frame's packet, except before the source's
                // zero time, where ffmpeg writes one only at a keyframe.
                let pcr = (clock && (frame.keyframe || frame.dts >= 0))
                    .then(|| wrap(frame.dts.wrapping_add(MUX_DELAY - PCR_LEAD)));
                let start = Start {
                    random_access: frame.keyframe,
                    pcr,
                };
                packets::pes(out, stream.pid, &mut stream.counter, pes, start);
            }
            Kind::Audio(audio) => audio.push(frame, stream.pid, &mut stream.counter, out)?,
        }
        Ok(())
    }

    /// Ends a chunk: writes the audio each stream still holds to `out`.
    pub fn end_chunk(&mut self, out: &mut Vec<u8>) {
        for stream in &mut self.streams {
            if let Kind::Audio(audio) = &mut stream.kind {
                audio.flush(stream.pid, &mut stream.counter, out);
            }
        }
    }
}

impl Kind {
    fn audio(stream_id: u8, adts: Option<adts::Header>) -> Self {
        Self::Audio(Audio {
            stream_id,
            adts,
            held: Vec::new(),
            pts: 0,
            dts: 0,
            clock: false,
        })
    }
}

impl Audio {
    /// How many bytes a frame of `len` bytes takes in a PES packet, its ADTS header included;
    /// refused when it couldn't fit in one.
    fn frame_size(&self, len: usize) -> Result<usize, Error> {
        let size = len.saturating_add(if self.adts.is_some() { adts::SIZE } else { 0 });
        if size > packets::MAX_AUDIO_PES {
            return Err(invalid("an audio frame too large for a PES packet"));
        }
        Ok(size)
    }

    /// Adds `frame` to the PES packet being put together, first writing the one held to `out`
    /// when the frame would take it past 2,930 bytes, or start 0.35 seconds or more after it.
    fn push(
        &mut self,
        frame: &Frame<'_>,
        pid: u16,
        counter: &mut u8,
        out: &mut Vec<u8>,
    ) -> Result<(), Error> {
        let size = self.frame_size(frame.data.len())?;
        let header = self
            .adts
            .map(|a| a.for_frame(frame.data.len()))
            .transpose()?;
        let span = frame.dts.wrapping_sub(self.dts);
        let full = self.held.len().saturating_add(size) > AUDIO_PES_BYTES;
        if full || !(0..AUDIO_PES_SPAN).contains(&span) {
            self.flush(pid, counter, out);
        }
        if self.held.is_empty() {
            (self.pts, self.dts) = (frame.pts, frame.dts);
        }
        if let Some(header) = header {
            self.held.extend_from_slice(&header);
        }
        self.held.extend_from_slice(frame.data);
        Ok(())
    }

    /// Writes the held frames as one PES packet, if there are any; when the stream carries the
    /// program clock, its first packet carries a clock reference, 0.7 seconds behind the
    /// packet's decode time, whatever that time is.
    fn flush(&mut self, pid: u16, counter: &mut u8, out: &mut Vec<u8>) {
        if self.held.is_empty() {
            return;
        }
        let mut pes = pes_header(self.stream_id, self.pts, self.dts, Some(self.held.len()));
        pes.append(&mut self.held);
        let start = Start {
            random_access: true,
            pcr: self
                .clock
                .then(|| wrap(self.dts.wrapping_add(MUX_DELAY - PCR_LEAD))),
        };
        packets::pes(out, pid, counter, &pes, start);
    }
}

/// The registration descriptor that names HEVC.
const HEVC_REGISTRATION: [u8; 6] = [0x05, 4, b'H', b'E', b'V', b'C'];

/// A stream's type and descriptors in the program map, and how its frames are written.
fn describe(setup: &StreamSetup) -> Result<(u8, Kind, Vec<u8>), Error> {
    let mut descriptors = Vec::new();
    let (stream_type, kind) = match &setup.codec {
        Codec::H264 { record } => {
            let video = Video::H264(h264::AnnexB::new(record)?);
            return Ok((0x1B, Kind::Video(video), descriptors));
        }
        // H.222.0's HEVC type, with a registration descriptor naming it, as ffmpeg writes it.
        Codec::Hevc { record } => {
            descriptors.extend_from_slice(&HEVC_REGISTRATION);
            let video = Video::Hevc(hevc::AnnexB::new(record)?);
            return Ok((0x24, Kind::Video(video), descriptors));
        }
        Codec::AnnexB { hevc } => {
            if *hevc {
                descriptors.extend_from_slice(&HEVC_REGISTRATION);
            }
            let stream_type = if *hevc { 0x24 } else { 0x1B };
            return Ok((stream_type, Kind::Video(Video::Whole(*hevc)), descriptors));
        }
        Codec::Aac { config } => (
            0x0F,
            Kind::audio(packets::AUDIO_ID, Some(adts::Header::new(config)?)),
        ),
        Codec::Adts => (0x0F, Kind::audio(packets::AUDIO_ID, None)),
        // In private stream 1's PES packets, as ffmpeg writes them.
        Codec::AacLatm => (0x11, Kind::audio(packets::PRIVATE_ID, None)),
        Codec::Ac3 => {
            descriptors.extend_from_slice(&[0x05, 4, b'A', b'C', b'-', b'3']);
            (0x81, Kind::audio(packets::PRIVATE_ID, None))
        }
        Codec::Eac3 => {
            descriptors.extend_from_slice(&[0x05, 4, b'E', b'A', b'C', b'3']);
            (0x87, Kind::audio(packets::PRIVATE_ID, None))
        }
        // As ffmpeg chooses, observed: MPEG-1 audio (H.222.0's 0x03) from 32 kHz up, MPEG-2
        // audio (0x04) below.
        Codec::Mp3 { sample_rate } => (
            if *sample_rate >= 32_000 { 0x03 } else { 0x04 },
            Kind::audio(packets::AUDIO_ID, None),
        ),
    };
    if let Some(code) = setup.language {
        if !code.iter().all(u8::is_ascii_lowercase) {
            return Err(invalid(
                "a language code that isn't three lowercase letters",
            ));
        }
        // An ISO 639 language descriptor, its audio type left undefined.
        descriptors.extend_from_slice(&[0x0A, 4]);
        descriptors.extend_from_slice(&code);
        descriptors.push(0);
    }
    Ok((stream_type, kind, descriptors))
}

/// A time on the 33-bit clock.
fn wrap(t: i64) -> u64 {
    u64::try_from(t.rem_euclid(WRAP)).unwrap_or(0)
}

fn invalid(what: &'static str) -> Error {
    Error::Invalid { at: 0, what }
}

#[cfg(test)]
mod tests;
