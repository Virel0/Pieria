### Changed

- `pieria transcode --from N` with `--audio-codec aac`: a run from a later segment decodes AAC, AC-3,
  E-AC-3, MPEG audio, Opus and lossless sound from near its segment in Matroska, WebM and MP4, no
  longer from the file's start, and encodes its first pictures while the sound before them is made.
