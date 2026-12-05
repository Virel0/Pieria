### Added

- `pieria-mkv`: `each_frame` walks every frame of chosen tracks, from the first cluster or a
  cue point's cluster, with each BlockGroup's BlockDuration; `Frame` gains `duration`.
- `pieria-mp4`: `each_sample` reads every sample of chosen tracks with its data and duration,
  from the sample tables in file order and then the fragments, optionally from a byte of the
  file on.
