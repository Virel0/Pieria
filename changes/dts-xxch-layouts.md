### Changed

- `pieria-dts` marks a frame incomplete where XXCH gives a layout ffmpeg's decoder doesn't decode:
  more than one channel set, an XXCH header naming speakers other than the core's, or a set's
  side surround beside the core's surround on that side. `pieria_dts::FixedFrame::complete` says
  the same for the fixed-point core, and `pieria-audio` refuses such frames, lossless audio over
  them included, so a host falls back to ffmpeg.
