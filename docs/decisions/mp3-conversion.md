Decision: `pieria convert [--threads N] FILE OUT --to mp3 [--bitrate KBPS] [--channels 1|2]
[--tag KEY=VALUE]...` writes a file's first audio stream as an MP3 file, the file Melete's music
conversion has ffmpeg make with `-map 0:a:0 -map_metadata 0 -vn -c:a libmp3lame [-ac 2] -b:a KBPS
-f mp3`, through Pieria's own encoder (`mp3-encoder.md`), with LAME's choices as ffmpeg makes them
(`docs/observations/mp3-writing.md`):

- **Rate**: the nearest MP3 has, resampled to (88.2 to 192 kHz all become 48 kHz).
- **Bit rate**: the nearest the rate's version has, the lower of two as near, at most 64 kbit/s
  at MPEG-2.5's rates; without `--bitrate`, LAME's default (128 kbit/s for stereo at 44.1 kHz).
- **Channels**: mono or stereo as the source has them; more fold into stereo as ffmpeg folds
  them (`downmix.md`), scaled so no output passes full scale where the source holds integers and
  not where it holds floats, as ffmpeg does for LAME. `--channels 1|2` folds to that many, as
  `-ac` does; fewer channels than asked give status 4.
- **The file**: an ID3v2.4 tag, an Info frame, then the frames. The tag holds the `--tag` names in
  the order given, as ffmpeg's `mp3` muxer writes them (its text frames, `TXXX` for the rest),
  `TSSE` `Pieria`, and an `iTunSMPB` comment with the encoder's delay, the padding and the
  samples; the Info frame, at the bit rate ffmpeg's muxer would choose, holds the frame and byte
  counts, a seek table, the name `Pieria`, and the delay (527) and padding in LAME's places. Both
  are written last into room left at the start, so the frames go out as they are made.

Decided 2026-12-06: the Info frame names Pieria, not LAME. ffmpeg's decoder reads the delay and
padding only after a name starting `LAME`, `Lavc` or `Lavf`, and AudioToolbox's only after `LAME`
or a checked `Lavc`. So ffmpeg plays these files with the encoder's 527 samples of delay and the
padding left in, where LAME's files through ffmpeg come out trimmed; AudioToolbox trims them by
the `iTunSMPB` comment, and Pieria's decoder by its own name.

A conversion that fails, whatever the reason, removes the output it created, so no file is
left that looks like a conversion: only a regular file that wasn't there before the run. Whatever
was at the path before (a file, a device such as `/dev/null`, a FIFO) stays where it is.

Why: Melete keeps the tags it reads and passes them, as for ALAC (`audio-conversion.md`), and
files laid out as ffmpeg's read in the same players. A name in the Info frame says which encoder
made the file; writing another encoder's would make the file trim in more decoders but misstate
where it came from, so that choice is the owner's to make. On 2 minutes of 16-bit stereo FLAC at
320 kbit/s, Pieria took 0.27 s against ffmpeg's 0.97 s on an ARM64 machine and 1.15 s against
2.45 s on a low-power x86-64 one, on its default four threads (0.81 and 2.80 s on one), with 11 to
13 MB of memory against 17 and 55 MB.

Date: 2026-12-06
