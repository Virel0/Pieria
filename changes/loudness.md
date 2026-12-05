### Added

- `pieria-loudness` measures loudness by ITU-R BS.1770-4 and EBU R 128: a `Meter` takes a
  stream's planar integer or float blocks and gives its integrated loudness, loudness range
  (EBU Tech 3342), true peak and sample peak, within 0.1 LU or dB of ffmpeg's `ebur128` filter;
  `Meter::album` measures tracks as one, and `ReplayGain` gives ReplayGain 2.0's gain and peak.
  Its `measure` example measures a FLAC, WAV, AIFF or AC-3 file.
