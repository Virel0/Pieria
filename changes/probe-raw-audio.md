### Added

- `pieria probe` describes files that are one audio stream: FLAC, WAV, AIFF, WavPack and MPEG
  audio files, and raw ADTS, AC-3, E-AC-3, DTS and TrueHD streams, each with its codec, rate,
  channels, speakers and depth from its own headers, and its length where the file tells it or
  its frames add up to it. `pieria_wavpack::layout` reads a block's channel and rate
  sub-blocks without decoding it.
