### Added

- `pieria-headers` reads H.264's and HEVC's configuration records from MP4 (`avcC`, `hvcC`)
  and Matroska: the parameter sets they carry, the NAL size prefix length, and the profile,
  chroma format, bit depths and sub-layer count. Their layout was learned by observing files
  from ffmpeg's and Apple's muxers, as the standard defining it is paid; what was observed and
  how each field was checked is in `docs/observations/avc-hevc-configuration-records.md`.

### Fixed

- `pieria-mp4` reads the QuickTime files Apple's muxer writes, which end a sample entry's
  atoms with four zero bytes.
