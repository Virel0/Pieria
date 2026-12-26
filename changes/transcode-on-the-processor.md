### Added

- `pieria transcode --encoder cpu` encodes H.264 on the processor, and `--encoder auto` does where
  no GPU's encoder is usable, so a server without a GPU can convert video. With pictures decoded
  on the processor, `--scale`, `--height`, `--matrix` and 10-bit sources need no GPU either
  (`pieria-scale`); tone mapping and burned-in subtitles still do.
- `pieria transcode` takes sources of an odd width or height, whose pictures it scales to the even
  size below.
