//! Reading MPEG transport streams, `.ts` and `.m2ts`, written from ITU-T H.222.0, and program
//! streams, `.mpg` and `.vob` ([`ps`]).
//!
//! [`read`] finds the packet size, then reads packets from the start of the file until it has
//! the program association table, every program's map and each stream's first presentation
//! time, and from the end for each stream's latest. [`random_access_points`] walks the whole file
//! for one stream's random access points, [`first_payloads`] puts each stream's first PES
//! packets together from the start, and [`each_payload`] every PES packet of one stream
//! ([`each_payload_between`] those of a stretch of the file, [`each_payload_of`] several streams'
//! at once).
//! Scrambled (encrypted) streams are refused.
//!
//! [`Writer`] writes them: the chunks of an HLS stream of copied H.264 video and its audio, or
//! of audio alone, as ffmpeg's HLS muxer writes MPEG-TS segments.

#![forbid(unsafe_code)]

mod clip;
pub use clip::{AvcMap, WindowMap, avc_clip, avc_window, hevc_window};
mod packet;
mod payloads;
mod pes;
pub mod ps;
mod psi;
mod scan;
mod stamps;
mod write;

pub use payloads::{
    Arrival, Payload, each_payload, each_payload_between, each_payload_of, first_payloads,
};
pub use scan::{access_points_where, first_pts_between, random_access_points, read};
pub use stamps::Stamps;
pub use write::{Codec, Frame, MUX_DELAY, StreamSetup, Writer};

#[cfg(test)]
mod testing;

/// A transport stream's programs and streams.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TransportStream {
    /// How long each packet is: 188, or 192 when each carries a 4-byte prefix (`.m2ts`).
    pub packet_size: u64,
    /// How many bytes come before each packet's sync byte: 0, or 4 in `.m2ts`.
    pub prefix: u64,
    /// The programs, in the order the association table lists them.
    pub programs: Vec<Program>,
}

/// A program: a set of streams played together.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Program {
    /// Its number.
    pub number: u16,
    /// The stream carrying its map.
    pub map_pid: u16,
    /// The stream carrying its clock.
    pub clock_pid: u16,
    /// Its streams, in the order its map lists them.
    pub streams: Vec<Stream>,
}

/// One stream of a program.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stream {
    /// Its packet ID.
    pub pid: u16,
    /// What it carries, by H.222.0's table 2-34: 0x1B H.264, 0x24 HEVC, 0x0F AAC, 0x06 data
    /// whose kind its descriptors give…
    pub stream_type: u8,
    /// Its language, if a descriptor gives one (ISO 639-2).
    pub language: Option<String>,
    /// The format its registration descriptor names, such as `AC-3` or `HEVC`.
    pub registration: Option<[u8; 4]>,
    /// All its descriptors.
    pub descriptors: Vec<Descriptor>,
    /// Its first presentation time, in 90 kHz ticks.
    pub first_pts: Option<u64>,
    /// The latest presentation time a PES packet near the end of the file starts with, in
    /// 90 kHz ticks. Frames packed into a PES packet after its first (as audio often is) carry
    /// no time of their own, so they aren't counted.
    pub last_pts: Option<u64>,
}

impl Stream {
    /// How long the stream runs from its first presentation time to its last, in 90 kHz ticks,
    /// allowing for the 33-bit clock wrapping round once.
    pub fn duration(&self) -> Option<u64> {
        let (first, last) = (self.first_pts?, self.last_pts?);
        Some(last.wrapping_sub(first) & ((1 << 33) - 1))
    }
}

/// A descriptor from a program map: its tag and its data.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Descriptor {
    /// Its tag (H.222.0 table 2-45, or a private one).
    pub tag: u8,
    /// Its data.
    pub data: Vec<u8>,
}

/// A point playback can start a stream from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AccessPoint {
    /// Where its packet starts in the file, prefix included.
    pub offset: u64,
    /// Its presentation time, in 90 kHz ticks.
    pub pts: Option<u64>,
    /// Its decode time, in 90 kHz ticks, if it differs.
    pub dts: Option<u64>,
}
