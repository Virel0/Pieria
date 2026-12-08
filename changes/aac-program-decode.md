### Added

- `pieria-aac` decodes AAC whose channel configuration is 0 by its program configuration, in
  the config (MP4, Matroska) or in a frame (ADTS, as ffmpeg's encoder writes 2.1, quad,
  hexagonal, 6.1, 7.1 wide and octagonal), with the channel order and speakers ffmpeg gives
  them, and programs that change from frame to frame, once their frame decodes, so a damaged
  frame can't change the channels of the rest. Programs ffmpeg lays out by its default layout
  or by dropping channels, and SBR with a program, are refused. `pieria-audio` gives their speakers, and
  `pieria-probe` their channel count in ADTS and transport streams.
