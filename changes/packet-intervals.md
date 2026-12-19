### Added

- `pieria packets FILE [STREAM] [--intervals SPEC]` lists one stream's packets, with
  presentation and decode times and keyframe flags, within stretches of time written as
  ffprobe's `-read_intervals`, read from a seek point: Matroska's cues, MP4's and AVI's
  indexes, and a bisection of transport streams. Matroska's decode times are worked out from
  the order frames are shown.
