### Added

- `pieria transcode --encoder cpu` encodes H.264 on the processor, and `--encoder auto` does where
  no GPU's encoder is usable, so a server without a GPU can convert video. With pictures decoded
  on the processor, `--scale`, `--height` and 10-bit sources need no GPU either (`pieria-scale`);
  tone mapping, `--matrix` and burned-in subtitles still do.
