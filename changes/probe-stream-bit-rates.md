### Added

- `pieria probe` gives each stream's bit rate (`bit_rate`) where a header or table gives it, as
  ffprobe gives a stream's `bit_rate`: from AC-3, E-AC-3 and DTS frame headers, PCM's format,
  MP4 sample tables, AVI audio formats, MPEG audio's first frame in Matroska and AVI, and
  Vorbis's nominal rate.
