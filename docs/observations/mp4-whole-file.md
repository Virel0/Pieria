# A whole MP4 video file as ffmpeg writes it with `+faststart`, as observed

`ffmpeg -movflags +faststart -f mp4` was run as a black box on `testsrc2` clips: H.264 (libx264,
no B-frames) with AAC at 48 kHz, and HEVC (libx265, tagged `hvc1`) with AAC at 44.1 kHz. The
boxes were listed by size, type and the fields below; no ffmpeg source was read.

- **File type:** `ftyp` with brand `isom`, minor version 0x200, compatible brands `isom`,
  `iso2`, `avc1` (H.264 only) and `mp41`.
- **Order:** `ftyp`, `moov`, a `free` box of 8 bytes, then `mdat` holding every sample: the movie
  box comes first, so a player can start before the file has all arrived.
- **Movie time scale:** the smallest one every track's time scale divides: 48,000 for video at
  12,288 ticks a second and audio at 48,000; 4,410,000 for video at 30,000 and audio at 44,100.
  The movie's duration is in those ticks, and so is each track header's and each edit's.
- **Edit lists:** one edit per track. The video's starts at media time 0; the audio's at 1,024,
  the AAC encoder's priming, and lasts as long as the audio after it.
- **Sample tables:** `stts` in runs of one duration, `stss` listing the video's keyframes (the
  audio has none, every sample being one), `stsc`, `stsz` with each sample's size, `stco`, and for
  AAC a `sgpd`/`sbgp` roll group of -1 over every sample, as the M4A files have
  (`docs/observations/m4a-writing.md`).
- **Chunks:** ffmpeg interleaves the tracks finely (a chunk of one video sample, then one or two
  audio samples). Any interleaving reads the same, as each chunk's offset is listed.
