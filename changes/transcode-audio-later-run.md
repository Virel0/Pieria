### Fixed

- `pieria transcode --from N` with `--audio`: a run from a later segment now makes the audio
  frames a run from the first segment makes, the same bytes at the same times, where it used to
  start the AAC encoder at its own segment (frames up to 1,024 samples off, with a priming frame
  of their own). It encodes the audio from the first segment's start and leaves the earlier
  segments' frames out. A run from a segment past the audio's end writes segments without audio
  instead of stopping with status 4.
