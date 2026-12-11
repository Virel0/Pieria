### Added

- `pieria-mkv` writes Matroska: `Writer` takes the tracks, chapters, tags and attached files,
  then the frames in storage order, and lays out a seek head, clusters at video keyframes and
  cues; `copy` copies a Matroska or WebM file whole into a new Matroska file.
- `pieria-mkv` reads the segment's title and date (`Matroska::title`, `Matroska::date_utc_ns`).
