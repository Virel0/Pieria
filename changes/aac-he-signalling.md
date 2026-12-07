### Added

- HE-AAC decodes end to end: `pieria_aac::Decoder` finds SBR in an AudioSpecificConfig, in
  ADTS and in the first frame, as ffmpeg does, and gives blocks at twice the core's rate. A mono
  core decodes to two channels, as in ffmpeg. HE-AACv2's parametric stereo is still refused.
  AudioToolbox's HE-AAC test files decode within 3.2e-6 of ffmpeg's output. The audio jobs
  still refuse HE-AAC, now also where the probe can't tell it and in raw ADTS files.

### Changed

- The probe tells HE-AAC from a stream's first frame, as ffmpeg does, with its rate at any core
  rate. A mono core with SBR is reported as two channels, and as HE-AAC or HE-AACv2 by what its
  first frame carries.
- SBR's filter banks run their sums in an order the compiler turns into vector instructions,
  with the same output to the bit: HE-AAC decodes 3.3 times as fast as before.
