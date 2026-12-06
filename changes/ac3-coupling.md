### Added

- `pieria-ac3`'s AC-3 and E-AC-3 encoder couples channels: frame by frame, from the lowest
  frequency where the channels share their high bands closely enough, with phase flags in
  stereo. On the encoder's comparison with ffmpeg, the SNR gap fell from 1.20 to 0.89 dB on
  average, its noise-to-mask lead kept.
