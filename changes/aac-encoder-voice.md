### Changed

- `pieria-aac`'s AAC encoder no longer leaves holes in the higher bands at low bit rates, which
  made voices sound rough at 64 and 96 kbit/s: noise-like bands from 4 kHz up that would be
  coded too coarsely are sent as noise bands (perceptual noise substitution), and quiet bands
  above 12 kHz are kept. Average bit rates spend what the decoder's buffer saved before the
  stream ends, so they come out at the rate asked for rather than 0.2 to 0.4% under.
