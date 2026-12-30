//! Copying a file's video and audio, frame for frame, into HLS segments that start at its
//! keyframes, as Melete's remux job has ffmpeg do: the frames of a video and an audio track of a
//! Matroska, MP4, AVI or transport stream file, on the file's timeline, with decode times worked out
//! where Matroska stores none, put into the segments that start at chosen keyframes. An audio track can also
//! be copied alone into MPEG-TS segments ([`AudioTs`]), a video track read as the elementary
//! stream a decoder takes ([`Elementary`]), and chosen streams copied into a Matroska file
//! ([`to_matroska`]).

#![forbid(unsafe_code)]

mod audio_copy;
mod audio_ts;
mod budget;
mod chunks;
mod decode_times;
mod dolby_vision;
mod elementary;
mod fmp4;
mod input;
mod matroska;
mod sample_times;
mod segments;
mod time;
mod ts;

pub use audio_copy::{AudioCopy, Carried};
pub use audio_ts::{AudioTs, Ended, HAND_ON, HELD_AT_MOST, Step};
pub use chunks::{Chunk, Chunker, Frame};
pub use decode_times::DecodeTimes;
pub use dolby_vision::To81;
pub use elementary::{Elementary, VideoFrame, each_video_frame};
pub use fmp4::{AvcFragment, Fmp4, HevcFragment, Streams};
pub use input::{
    Clock, File, Packet, Role, Shown, ShownOrder, Start, Tracks, asf_start, audio_clock, clocks,
    cut_short, each_audio_packet, each_packet, edit_shift, ends_early,
    program::{program_rises, program_start, program_time},
    start_at,
    transport::copy::{Form, each_transport_packet, transport_copy_start},
    transport::{transport_rises, transport_start, transport_time},
    whole,
};
pub use matroska::to_matroska;
pub use sample_times::audio_samples;
pub use segments::Segmenter;
pub use time::rescale;
pub use ts::Ts;

/// The AAC LC bed carried by new 48 kHz frames in a video copy.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HostAac {
    /// A left and right pair.
    Stereo,
    /// Centre, front pair, surround pair and low-frequency channel.
    Surround51,
    /// Centre, front, side and rear pairs and LFE in fragmented MP4.
    Surround71,
}

impl HostAac {
    /// Number of decoded channels.
    pub fn channels(self) -> u8 {
        match self {
            Self::Stereo => 2,
            Self::Surround51 => 6,
            Self::Surround71 => 8,
        }
    }

    // AudioSpecificConfig for AAC LC (2), 48 kHz (3), then channel configuration.
    fn config(self) -> [u8; 2] {
        let configuration = match self {
            Self::Surround71 => 12,
            _ => self.channels(),
        };
        [0x11, 0x80 | (configuration << 3)]
    }
}

#[cfg(test)]
mod host_tests {
    use super::*;
    #[test]
    fn use_configuration_twelve_for_distinct_side_and_rear_pairs() {
        assert_eq!(HostAac::Stereo.config(), [0x11, 0x90]);
        assert_eq!(HostAac::Surround51.config(), [0x11, 0xb0]);
        assert_eq!(HostAac::Surround71.config(), [0x11, 0xe0]);
    }
}
