### Added

- `pieria subtitles FILE [STREAM] --to webvtt|ass|original`: a subtitle file, or a Matroska or
  MP4 file's text subtitle stream, as WebVTT, as ASS, or as an ASS or SSA track's own script.
- `pieria fonts FILE [DIR]`: a Matroska file's attached fonts as JSON, saved into DIR when given,
  and `pieria_subs::fonts`, which picks them by Melete's rules.

### Changed

- `pieria-probe`: WebM's `D_WEBVTT/SUBTITLES` and `D_WEBVTT/CAPTIONS` tracks, which ffmpeg
  writes for WebVTT, are named WebVTT text subtitles.
