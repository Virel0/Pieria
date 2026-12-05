### Added

- `pieria-headers` reads DTS-UHD, the format of DTS:X in streaming and downloads, from ETSI
  TS 103 491: MP4's `udts` box and the transport stream descriptor (decoder profile, frame
  duration, maximum payload, presentations, channel mask, sample rate and representation type,
  such as objects or ambisonics), and a frame's table of contents with a sync frame's stream
  parameters (version, frame duration, clock and sample rate). DTS:X carried inside DTS-HD, as
  on Blu-ray, isn't in any free specification and isn't detected.
