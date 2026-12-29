### Added

- `pieria-h264`: `Frame::write_packed` writes a frame as NV12 or P010 from the decoded picture,
  with no copy of all of it made first.

### Changed

- `pieria-h264` reads up to 32 macroblocks of a slice before it reconstructs them, which keeps
  the code of each in a small processor's instruction cache for longer. Frames are the same.
- `pieria gpu-decode`: raw frames of H.264 and H.265 decoded on the processor are written from
  where the decoder holds them. The bytes written are the same.
