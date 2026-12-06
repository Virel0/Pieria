### Fixed

- E-AC-3 and AC-3 in MP4 from `pieria convert --format mp4` carry an edit list that skips the
  encoder's 256 samples of priming, and their last frame lasts only as long as the audio, as
  ffmpeg writes them, so players start and stop where the source did.
