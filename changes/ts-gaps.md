### Added

- `pieria-probe`: `Report::start_ns`, the file's start time as ffprobe's `start_time`, for
  every container.
- `pieria-probe`: transport streams' Blu-ray LPCM gets its rate, channels and bit depth; DVB
  subtitles are named; DVB's AC-3, E-AC-3, DTS and AAC descriptors name their codecs; streams
  for the hard of hearing or visually impaired, and commentary, are flagged; DVB's AAC type
  gives HE-AACv2.
- `pieria-headers`: `lpcm_bluray`, Blu-ray LPCM's header, learned by observation.
