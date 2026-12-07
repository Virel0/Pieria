### Added

- Parametric stereo's decorrelated signal in `pieria_aac::ps::decorrelate`: the all-pass chains,
  delays and transient gain of the 10-, 20- and 34-band setups, measured from ffmpeg's decoder.
  Streams that carry parametric stereo are still refused.
