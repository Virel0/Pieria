### Added

- Parametric stereo's hybrid bands in `pieria_aac::ps::hybrid`: how the lowest QMF subbands split
  for the 10-, 20- and 34-band setups and join back, and the band every subband follows,
  measured from ffmpeg's decoder. Streams that carry parametric stereo are still refused.
