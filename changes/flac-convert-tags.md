### Added

- `pieria convert FILE OUT --to flac` writes a file's first audio stream as a FLAC file, as
  Melete's music conversion has ffmpeg make it, folded to one or two channels with `--channels`.
- `pieria convert ... --copy-tags` copies the source's tags, as Melete's `-map_metadata 0`
  does, into FLAC, ALAC, AAC, MP3 and Opus conversions; `--tag` values win for the same name.
- `pieria_probe::tags::read` reads a music file's tags as ffmpeg names them: Vorbis comments in
  FLAC and Ogg files, ID3v2.2 to 2.4 tags in MP3 files, and MP4 metadata items
  (`pieria_mp4::items`).
