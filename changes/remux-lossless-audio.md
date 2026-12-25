### Added

- `pieria remux --audio-codec flac|alac` converts the audio beside copied video without loss, in
  fMP4, with `--channels`, `--levels` and `--compress` as `pieria transcode` takes them. Copies
  started from a later segment write the from-start copy's audio frames. Sound after a gap in the
  source's audio stays at its own time.
- `pieria-remux`: `Fmp4::add_audio` adds an audio track made anew, and `Segmenter::end_audio` lets
  video go on once the audio has ended.

### Changed

- `pieria transcode --audio-codec flac|alac` decodes on one thread and encodes on two, and a run
  from a later segment starts reading the audio near it, where it used to decode everything
  before it.
- `pieria_audio::each_block_from` places Matroska's FLAC, ALAC, WavPack and PCM blocks on whole
  blocks, as it did other codecs' frames.
