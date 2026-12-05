### Changed

- `pieria-loudness` measures the true peak itself, by ITU-R BS.1770-5's Annex 2 with a
  128-tap filter for the value halfway between samples, then shorter ones to 192 kHz or more.
  It reads within 0.25 dB of the band-limited peak on every test signal tried, where the
  `ebur128` crate's read up to 2 dB low on full-band noise and clipped mixes, so
  `pieria loudness` gives a ReplayGain peak that keeps bright masters from clipping.
