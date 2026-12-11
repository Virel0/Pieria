### Added

- `pieria-aac`'s AAC encoder shapes the noise in time with temporal noise shaping, in long and
  short windows whose lines predict each other well, such as a burst inside a window: 0.3 to 0.7
  dB lower noise-to-mask ratio on noise bursts and up to 1.7 dB on a drum-and-chords signal.
