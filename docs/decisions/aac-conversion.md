Decision: `pieria convert [--threads N] FILE OUT --to aac [--bitrate KBPS | --quality Q]
[--channels 1|2] [--format m4a|adts] [--tag KEY=VALUE]...` writes a file's first audio stream, as
Melete's `-map 0:a:0` picks it, as AAC LC with `pieria-aac`'s encoder (`aac-encoder.md`): by
default in an M4A file, the file Melete's music conversion has ffmpeg make with `-c:a aac [-ac 2]
-b:a KBPS -movflags +faststart -f ipod`, or with `--format adts` as a raw `.aac` stream. The bit
rate is an average one, as ffmpeg's `-b:a` gives, held between 8 kbit/s a channel and what the
decoder's buffer takes; without one it is ffmpeg's default for the channels, and `--quality` codes
by quality instead. The rate is the nearest of AAC's 13 (the lower of two as near), as ffmpeg
picks for its encoder, resampled where the source's isn't one. Channels go into the order the
frames code them by the speakers the stream names: mono, stereo, 3.0, 5.0 and 5.1 (side or rear
surrounds) as they are; without names, one channel is mono, two stereo, five 5.0 and six 5.1 in
WAV's order, as ffmpeg takes them. Layouts with more channels (6.1, 7.1) fold into 5.1 with the
side pair, or 5.0 without a low-frequency channel, as the E-AC-3 conversion folds them;
`--channels` folds into mono or stereo, as `-ac` does. Layouts with fewer channels than those
(quad, 2.1) and unnamed counts other than 1, 2, 5 and 6 are refused with status 4, as ffmpeg
codes them with configurations or program configurations Pieria doesn't write.

The M4A file is laid out as the ALAC conversion's (`audio-conversion.md`), with the tags given.
Its sample description holds an `esds` with the AudioSpecificConfig, the bit rate asked for as
the peak (0 for a quality) and the frames' own as the average, as ffmpeg writes them; every frame
lasts 1,024 ticks at the sample rate but the last, which lasts as long as the audio left; an edit
list skips the encoder's 1,024 samples of delay and lasts as long as the source; and a roll group
of -1 holds every frame (`docs/observations/m4a-gapless.md`).

Why: the conversion is a job taken over from ffmpeg, so it makes the file Melete's command makes,
and its gapless playback has to hold in every player. The edit list is what ffmpeg writes and both
ffmpeg's and Pieria's decoding trim by; AudioToolbox trims by it only with the roll group, so both
go in. Over 120 files (12 rates, mono to 5.1, an average bit rate and a quality), ffmpeg and
AudioToolbox gave back exactly the source's samples from every file (AudioToolbox refuses 7350 Hz),
and their outputs agree within 6e-8; Pieria's own decoding did too, but at 88.2 kHz, where it gives
one sample more, from ffmpeg's files as from these. On 2 minutes of 16-bit stereo FLAC at
44.1 kHz to 256 kbit/s, Pieria took 0.19 s (0.59 s of processor time) on an ARM64 machine, where
ffmpeg took 2.81 s, and 1.06 s (3.10 s) on a low-power x86-64 one, where ffmpeg took 4.74 s; on
one thread there, 2.54 s. Peak memory was 15 and 17 MB against ffmpeg's 18 and 56 MB.

Date: 2026-12-10
