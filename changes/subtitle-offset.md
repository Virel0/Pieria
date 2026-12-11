### Added

- `pieria gpu-decode --subtitle-offset SECONDS`: draws on each picture the subtitles due that
  many seconds after its time, for text and picture subtitles, from a file or a Matroska
  track, so a stream cut from its file part-way in shows what it showed in the whole file. It
  takes the seconds Melete gives ffmpeg's `-ss` (digits, up to nine after a point); a sign,
  an exponent, `NaN`, infinity or a value past 292 years gives status 2.
