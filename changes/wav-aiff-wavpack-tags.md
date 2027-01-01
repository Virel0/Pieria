### Added

- `pieria convert --copy-tags` keeps the tags of WAV, AIFF and WavPack files, and `pieria probe`
  shows them: RIFF `INFO` lists, broadcast extensions, AIFF's text chunks, ID3v2 chunks, APE and ID3v1
  tags.

### Changed

- ID3 genres numbered 80 to 191 are given by name, and an empty text is no longer written into an
  M4A file.
