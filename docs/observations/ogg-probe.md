# What ffprobe reports for Ogg files, as observed

ffprobe 9.0.2 was run on the Ogg files `crates/pieria-ogg/tests/files/make.sh` makes with
ffmpeg 9.0.2 (Vorbis from its own encoder, Opus from libopus, FLAC from its own encoder), and
its stream, format and packet listings compared with Pieria's.

## Where they agree

- Every audio packet: for each of the six files, the number of packets in each stream and the
  size of every packet in order are the same as `pieria-ogg`'s, once the header packets ffprobe
  doesn't list (three for Vorbis, two for Opus, and for FLAC the first, which carries STREAMINFO,
  and the one metadata block packet after it) are set aside: 23, 26, 16, 15, 26 and 21, and 37 packets across the chained file's two
  links.
- A stream's `duration_ts` is the last granule position on its pages: 22080 for the Vorbis file,
  14400 for FLAC, 24312 for mono Opus.
- Sample rate, channels and FLAC's bit depth, from each codec's first header packet; the stream's
  `id` is its serial number; no stream is marked default.

## Where they differ

- **Opus's pre-skip.** ffprobe's duration counts it in: 0.506500 s for half a second of audio
  with 312 samples of pre-skip, the last granule position over 48000. RFC 7845 (4) says the
  pre-skip is decoded but not played, so Pieria's duration leaves it out: 0.5 s. ffprobe gives
  the pre-skip as `initial_padding`, which Pieria's report gives as `encoder_delay`.
- **Chained files.** For two Vorbis files of 0.500680 s and 0.300408 s, both at 44100 Hz, one
  after the other, ffprobe lists the first link's stream and gives a duration of 0.300408 s, the
  second link's last granule position over the first's rate; with links at different rates the
  duration is the second's granule over the first's rate, and ffmpeg stops decoding at the
  second link ("Sample rate change is not supported"). Pieria gives the links' lengths added up,
  0.801088 s.
- **Start time.** ffprobe gives 0 for each file; Pieria leaves it unknown.

## Start times

ffprobe 9.0.2's `start_time` for Ogg files ffmpeg 9.0.2 copied with `-output_ts_offset 2`
(`crates/pieria-probe/tests/files/make.sh`, `start-offset.*`), and for the Ogg test files of
every crate:

- **Opus:** 2.000000 s for the moved file, 0 for the others. The moved file's first audio page
  has granule position 144000 and holds 50 packets of 960 samples, 48000 in all: its start is
  the granule position less the samples ending on the page, (144000 − 48000) / 48000 s, the
  pre-skip of 312 not taken off. A file whose audio all ends on its first audio page, the
  stream's last, gave 0, where that sum gives −13.5 ms (granule position 24312 for 26 packets of
  960), the last page's granule position stopping short as RFC 7845 (4) allows.
- **FLAC:** 0, also for the moved file.
- **Vorbis:** 1.978667 s for the moved file, 0 for the others. In samples at 48 kHz the moved
  file's start, 94976, is its first audio page's granule position less the durations ffprobe lists
  for the 47 packets that end there (143104 − 48128). Two more files whose first audio page isn't
  their last gave −1024 and −256 by the same sum, the first packet's time in ffprobe's list, and
  a start of 0. In another two (`stereo-clicks.ogg` and `surround-q3.ogg` of `pieria-vorbis`) the
  sum left 768 and 320 where ffprobe's first packet was at −128 and the start 0, which wasn't
  explained. So the rule isn't settled, and Pieria gives no start for Vorbis.
