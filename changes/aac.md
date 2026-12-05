### Added

- `pieria-headers` reads AAC's setup data: the AudioSpecificConfig (object type, sample rate,
  channel configuration and channels, and HE-AAC's SBR and HE-AACv2's PS signals), the ADTS
  frame header, and MP4's `esds` box, which also wraps MP3 and DTS. The standards defining them
  are paid, so their layouts were learned by observing files from ffmpeg's and Apple's
  encoders; what was observed and how each field was confirmed is in
  `docs/observations/aac-setup-data.md`.
