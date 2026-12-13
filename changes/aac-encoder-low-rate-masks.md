### Changed

- `pieria-aac`'s AAC encoder spreads its bits more evenly at average and constant bit rates below
  64 kbit/s a channel: its masks keep the low bands less far under them, so loud highs such as a
  voice's sibilants keep more of their shape in time. 128 kbit/s stereo and above, and the
  qualities, are unchanged.
