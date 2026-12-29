# Stream durations as ffprobe gives them, as observed

ffprobe 9.0.2's stream `duration` (and, for Matroska, each track's `DURATION` tag) was compared
with Pieria's `Stream::duration_ns` on every committed test file Pieria describes: 813 streams in
the Matroska, WebM, MP4, QuickTime, M4A, transport stream, Ogg, AVI and raw audio files of all
crates. 679 agreed to the microsecond ffprobe prints. The rules below are what ffprobe was seen
to do; the differences that remain are listed after them.

## What ffprobe gives

- **Matroska and WebM:** no stream duration of its own where the file has cues (`N/A`); muxers
  write each track's length as a `DURATION` tag on a tag targeting that track, as
  `00:00:01.021000000`, which ffprobe lists among the stream's tags.
- **MP4, QuickTime and M4A:** the media header's duration, or what the edit list shows of the
  media if that's shorter, the non-empty edits' durations in the movie's time scale. An edit
  that skips AAC's priming (1,024 ticks of 0.628 s of media) gave the edit's 0.5 s; an edit of
  1.25 s over 1.167 s of media gave 1.167 s; a leading empty edit wasn't counted (0.917333 s of
  a 0.996 s track header). A track whose edit says 4,294,921,296 ticks (3,579 s) gave its
  media's 41.7 ms. In fragmented files, where the headers count only the samples in the movie
  atom, or none, where the samples end in decode time: 2.0 s and 2.083333 s, where the media
  headers said 1.0 s.
- **Transport streams:** from the stream's first presentation time to its last, plus its last
  packet's length, as the file's duration counts it: a frame of video, a frame of AAC, AC-3 or
  MPEG audio, nothing for E-AC-3, DTS and Opus. A subtitle stream ends at its last packet's
  time (11.0 s for DVB subtitles whose packets came 1.5 s apart).
- **Ogg:** the last granule position over the rate; for Opus that counts the pre-skip in.
- **AVI:** the stream header's length in its ticks.
- **FLAC, WAV, AIFF, WavPack, Monkey's Audio and TrueHD files:** the file's duration.
- **Musepack files:** the file's duration in whole packets, rounded down, a frame of 1152 samples
  each in stream version 7 and mostly 64 frames in version 8, so a file of 3.0 s has 1.67 s.

## Where Pieria differs

- **Raw ADTS, AC-3, E-AC-3, DTS and MP3 files** (88 streams): ffprobe estimates their length from
  the bit rate, within a few tenths of a millisecond for steady streams and up to 0.19 s off
  for crafted ones; Pieria gives the file's duration, counted from its frames.
- **Opus in Ogg** (9 streams): ffprobe's counts the pre-skip in, 6.5 ms for 312 samples; Pieria's
  leaves it out, as the file's duration does (`ogg-probe.md`).
- **Chained Ogg files** (2 streams): ffprobe gives the first link's stream the last link's
  granule position; Pieria gives that stream its own link's length.
- **Transport streams remuxed from millisecond timestamps** (22 streams): ffprobe's video
  durations were 0.33 ms shorter or longer than the first-to-last span plus the commonest gap,
  where the gaps between frames vary by a millisecond's rounding.
- **MP4 initialisation segments** (5 streams), which hold no samples: ffprobe gives 0, Pieria
  none.
- **Matroska files without `DURATION` tags or cues** (3 streams): ffprobe estimates one; Pieria
  gives none.
- **AVI** (4 streams): a file cut short, where ffprobe estimates from the bit rate and Pieria
  counts the chunks it still holds, and PCM in a Motion JPEG file, where ffprobe gives none.
- **A VC-1 transport stream** (1 stream) with eight frames: ffprobe gives none, Pieria 80 ms.
