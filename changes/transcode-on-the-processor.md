### Added

- `pieria transcode --encoder cpu` encodes H.264 on the processor, and `--encoder auto` does where
  no GPU's encoder is usable, so a server without a GPU can convert video. With pictures decoded
  on the processor, `--scale`, `--height`, `--matrix`, `--tonemap`, `--subtitles` and 10-bit sources
  need no GPU either (`pieria-scale`).
- `pieria transcode` takes sources of an odd width or height, whose pictures it scales to the even
  size below.
- `pieria transcode --dolby-vision 5` turns Dolby Vision profile 5 into SDR with `--tonemap`, in
  builds with `dolby-vision-5`: without a GPU all of it on the processor.

### Changed

- `pieria transcode` and `gpu-decode` refuse `--tonemap` beside `--matrix bt601` (status 4) and no
  longer ignore the matrix: tone-mapped pictures are BT.709's.
