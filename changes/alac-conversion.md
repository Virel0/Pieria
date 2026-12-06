### Added

- `pieria convert FILE OUT --to alac` writes a file's first audio stream as ALAC in an M4A file,
  its movie box first, with the tags given by `--tag`, as Melete's music conversion has ffmpeg
  make it.
- `pieria-fmp4` writes whole audio files: `audio_file_type` and `audio_movie`, with sample
  tables, an edit list and tags.
