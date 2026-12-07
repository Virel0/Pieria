### Added

- HE-AACv2 decoding: `pieria_aac::Decoder` makes a mono core's two channels with parametric
  stereo where its SBR data carries it, frame by frame as ffmpeg does, frames without the data,
  refused frames and frames without SBR included. Streams that carry parametric stereo, or
  whose config signals it, are no longer refused.
