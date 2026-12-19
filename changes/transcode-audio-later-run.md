### Fixed

- `pieria transcode --from N` with `--audio`: a run from a later segment now puts its AAC frames
  where a run from the first segment puts them, at the same times and with no priming frame of
  its own, where it used to start the encoder at its own segment (frames up to 1,024 samples
  off, and a priming frame). It encodes a run-in of 512 to 528 frames before its segment and
  leaves those frames out, so a seek's audio work no longer grows with how far in it starts. Its
  audio bytes can differ from the full run's (`docs/decisions/transcode.md`). A run from a
  segment past the audio's end writes segments without audio instead of stopping with status 4.

### Added

- `pieria-aac`: `Encoder::numbered_from` numbers an encoder's frames from a later frame of a
  stream, and `encoder::BATCH` is public. `pieria-resample`: `Resampler::blocks` gives the FFT
  block sizes.
