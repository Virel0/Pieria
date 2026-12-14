### Changed

- `black-frames` on H.264 decoded on the processor leaves out the frames after the last one it
  measures before each IDR picture, reference frames too, with the same values printed.
