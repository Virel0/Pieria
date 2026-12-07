### Fixed

- `pieria remux` into fMP4 times audio from Matroska by counting samples, and starts each
  fragment where the last one ended, its last sample lasting as the file says, as ffmpeg's fMP4
  copies do. From MP4 it keeps the stored times, as ffmpeg does.
