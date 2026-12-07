### Fixed

- MP4 and QuickTime files whose movie header, track header, media header or edit list is
  version 1 (64-bit times) were refused as unsupported. ffmpeg writes them, for example when it
  copies a long ADTS stream into MP4. They're now read; versions above 1 are still refused.
