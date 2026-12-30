Decision: `pieria remux FILE OUT --format mkv [--streams N,N,...]` copies streams of a Matroska
or MP4 file, frame for frame, into one Matroska file, as Melete's make-room compression has
ffmpeg copy the streams it doesn't encode (`-map 0:v -map 0:a? -map 0:s? -map 0:t? -c copy -f
matroska`). It's a form of `remux` rather than a command of its own, as `remux` is the command
that copies frames from one container into another and `--format` already names the output;
the form that writes HLS segments keeps its arguments, and refuses `mkv`. The streams are the
ones at the places `--streams` gives in the probe's report, by default every video, audio and
subtitle stream. OUT is written under a temporary name of the run's own, OUT with
`.{process ID}.{N}.part` added for the first N from 0 that no file has, made only if no file has
it, renamed once whole, and removed if the copy fails: a file the run didn't make, such as one
a killed run left, is never written over or removed. OUT naming FILE itself, by any path (the
same device and inode), is refused with status 2; any other OUT is replaced, as the other
commands replace their output. The command prints
one line of JSON: `streams`, `chapters`, `attachments` and `bytes`. Exit statuses are the other
commands': 4 for what Pieria can't carry, so the host runs ffmpeg instead.

From Matroska, `pieria_mkv::copy_tracks` copies the chosen tracks in the order given, as the
MP4 copy and the printed `streams` list them, with their numbers and UIDs, every chapter and
attached file, and the tags that still name something in the copy, through the writer
`docs/decisions/matroska-writer.md` describes.

From MP4 (`pieria_remux::to_matroska`), each chosen track becomes a Matroska track numbered from
1 in the order chosen, timed in milliseconds as ffmpeg's copies are, and written as
`docs/observations/mp4-to-matroska.md` records ffmpeg writing them:
- Codecs: H.264, HEVC (Dolby Vision's `dvh1` and `dvhe` too), AV1, AAC, MP3, MP2, AC-3,
  E-AC-3, DTS, TrueHD, Opus, FLAC and ALAC, each codec's own record as its CodecPrivate.
  Anything else (PCM, text subtitles, VobSub, VP9, DTS-UHD, a track with more than one sample
  description) is refused.
- Times: each sample at its presentation time on the movie's timeline after the edit list, as
  `remux.md` places them, rounded to the nearest millisecond. Edit lists other than empty edits
  then one edit of media at the normal rate are refused, as they'd cut or stretch the media.
  Audio whose edit list starts its media later than 0, AAC without an edit list whose gapless
  note gives priming, and Opus (its pre-skip) get that as their CodecDelay, which their blocks'
  times carry. Audio frames starting past the edit list's end are left out; for the lossy
  codecs, whose every frame decodes to a whole frame, the frame the end falls in and a last
  frame shorter than the others carry the rest as DiscardPadding (FLAC's, ALAC's and TrueHD's
  last frame is shorter in its own header, so it carries none); and a first or last frame whose
  duration differs says so. An edit starting past its media's end is left aside, as ffmpeg's
  copies leave it.
- Samples go into the file in decode-time order across the tracks, so a cluster holds the audio
  that plays with its video; a fragmented file's fragments follow in the order the file holds
  them.
- Each track keeps its language (its extended tag, or its ISO 639-2 code in the bibliographic
  form RFC 9559's older element holds: `ger`, not MP4's `deu`), and its enabled flag as its
  default flag. Video keeps its size, pixel aspect, interlacing, `colr` code points and range
  (or the stream's own where there's no `colr`), `mdcv` mastering display and `clli` light
  levels, its display matrix's quarter turns as a Projection's roll, with a yaw of 180 for a mirror
  image (decided 2026-12-29, `docs/observations/display-matrix.md`; a matrix that does more, such as
  scale the picture or turn it by another angle, is refused), its Dolby Vision configuration as a block addition mapping, and its
  average frame as DefaultDuration. Audio keeps its rates (AAC's core rate, and SBR's as
  OutputSamplingFrequency), channels and bit depth, and its usual frame as DefaultDuration.
- An MP4 file whose samples together hold more bytes than the file, or outnumber its bytes, is
  refused (status 5) as soon as they do: a well-formed file's samples don't overlap and each
  takes at least a byte, and an index pointing many samples at the same bytes, or listing
  millions of empty samples in a few, would otherwise copy a small file into a huge one (an
  11 KB file whose 119 samples each held all its media data made a 1.2 MB copy, ffmpeg's too;
  a 15 KB file listing 7.8 million empty samples made 358 MB). The bytes counted are the ones
  read from the file, not what a copy makes of them. The HLS copy of MP4 and AVI files counts
  its frames against the file's size the same way (`remux.md`).
- A QuickTime chapter list becomes one edition. MP4's metadata (`ilst` titles and the like),
  Nero chapters (`chpl`) and track names aren't read, so they aren't carried.

Why: Melete's compression job needs the streams it doesn't encode in a Matroska file with
nothing lost that a player uses, and a host must be able to tell from the status when to hand
the file to ffmpeg. Timing in milliseconds and the codec delay as ffmpeg gives them keep a
copy's packets equal to ffmpeg's, which is what the job used to make. Every
packet of the 141 streams copied from the repository's MP4, M4A and MOV test files has the
source's size and MD5 hash; ffprobe gives 136 of the 140 streams ffmpeg also copies the same
times as ffmpeg's copy; the other 4 are the cases `docs/observations/mp4-to-matroska.md`
explains. On 11 real MP4 files, every packet of Pieria's copy has ffmpeg's copy's time,
duration, size and hash. Every packet of 103 Matroska test files and 5 real ones equals the
source's. The language follows RFC 9559 rather than ffmpeg, which writes MP4's code as it is.

Date: 2026-12-11
