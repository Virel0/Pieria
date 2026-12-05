### Added

- `pieria-fmp4`: `setup` builds the configuration boxes MP4 needs from what Matroska and the
  frames carry: `dac3` and `dec3` from AC-3 and E-AC-3 frames (with Dolby Atmos's extension),
  `dOps` from an OpusHead, `dfLa` from FLAC metadata, `alac` from the magic cookie and `esds`
  from an AudioSpecificConfig.
- `pieria-headers`: `Eac3Frame::bsmod`, the service type from an E-AC-3 frame's informational
  metadata; `ac3::SAMPLE_RATES` and `ac3::BIT_RATES` are public.
