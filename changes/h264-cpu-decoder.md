### Added

- `pieria-h264`: an H.264 decoder that runs on the processor, for servers without a GPU that
  decodes H.264. It decodes the Constrained Baseline, Baseline, Main and High profiles in
  progressive frames at 4:2:0 and 8 bits, and hands on frames as the GPU decoders do (NV12,
  cropped, in output order, with tags). Field pictures, MBAFF, High 10, 4:2:2 and 4:4:4 are
  refused. Bit-exact frame by frame against ffmpeg's C decode (`-cpuflags 0`), weighted streams
  included.
- `pieria decode` takes H.264 Annex B streams and writes raw planes; exit status 4 for what the
  decoder refuses. It decodes on one thread and refuses `--threads` for H.264; its summary lists
  the frames' sizes where a stream changes size.

### Fixed

- H.264's decoded picture buffer (`pieria-headers`, which the GPU decoders use too) puts out the
  frames waiting at an IDR picture that changes the picture's size or the buffer's, instead of
  dropping them, so a stream joined from parts of different sizes loses no frames.
