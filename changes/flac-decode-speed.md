### Changed

- `pieria-flac` decodes in less time: 20 to 33 % less on files from libFLAC's `-8`, 1 to 29 %
  less on files from ffmpeg's level 8, measured on an aarch64 desktop and a low-power x86-64
  machine. Stereo frames of up to 30 bits are worked out in 32 bits, two channels' predictions
  run side by side, and the frame CRC and part of each prediction use vector and carry-less
  multiply instructions where the processor has them, with the same results.
