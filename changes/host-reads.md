### Added

- `probe-source` and `keyframes-source` let a host supply requested byte ranges over
  standard input and output, so remote files can be inspected without a full local copy.
- `subtitles-source STREAM --to webvtt` reads an embedded text track over the
  same pipes and returns up to 8 MiB of WebVTT.
