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
