# What ffmpeg feeds its audio filters, as observed

`pieria-audio` hands a job the samples ffmpeg's filters would see, so that `pieria loudness`
measures what Melete's ffmpeg runs measured. How many samples that is depends on how ffmpeg cuts
an encoder's delay and padding, which the container specifications leave to the reader; how a
channel counts toward loudness depends on the layout ffmpeg gives a stream. Both were learned by
running ffmpeg 9.0.2 as a black box; its source wasn't read.

## How it was run

Files came from ffmpeg's `aevalsrc` and `anoisesrc` sources through its encoders and muxers. The
samples ffmpeg decodes were counted from `ffmpeg -i FILE -map 0:a:0 -f s32le -`, the same
decoded audio its filters take; loudness came from `-af ebur128=peak=true+sample` and from the
`loudnorm=print_format=json` run Melete makes. Edit lists were changed by rewriting the `elst`
entry's two fields in place, and removed by renaming the `edts` box.

## Matroska

ffmpeg's AC-3 encoder delays its output by 256 samples, and its E-AC-3 and DTS encoders by
their own amounts. Its Matroska muxer stores that as the track's CodecDelay, in nanoseconds, and
the encoder's padding at the end as the last block's DiscardPadding (RFC 9559, 5.1.3.5.6), in a
BlockGroup:

| File | Raw stream | In Matroska | CodecDelay | DiscardPadding |
|---|---|---|---|---|
| AC-3, 48 kHz, 4 s | 192,000 | 191,744 | 5.333 ms (256 samples) | none |
| AC-3, 32 kHz, 0.5 s | 16,896 | 16,000 | 8 ms (256) | 20 ms (640) |
| E-AC-3, 32 kHz, 0.5 s | 16,896 | 16,000 | 8 ms (256) | 20 ms (640) |
| DTS, 8 kHz, 0.5 s | 4,096 | 4,000 | none | 12 ms (96) |
| AAC (ffmpeg's encoder), 44.1 kHz, 0.5 s | 23,552 | 22,528 | 23.22 ms (1,024) | none |
| AAC (Apple's encoder), 44.1 kHz, 0.5 s | 25,600 | 23,488 | 47.89 ms (2,112) | none |

The counts are the raw stream's less the codec delay at the start and the padding at the end,
each in samples at the track's rate, rounded to the nearest. A block's BlockDuration doesn't cut
it. No writer was seen to make a negative DiscardPadding, which RFC 9559 gives to padding at a
block's start. FLAC and PCM tracks carried neither element.

## MP4 and QuickTime

ffmpeg's MP4 muxer writes AC-3's and E-AC-3's delay as the edit's media time (256) and the
stream's true length as its duration, with the last sample's duration in the sample tables
shortened to end where the edit does. FLAC, DTS and PCM get an edit from 0 for the whole length,
DTS with its last sample shortened too. AAC's edit starts at its encoder's delay, 1,024 samples
from ffmpeg's encoder and 2,112 from Apple's, with the last sample shortened to the edit's end.

Counts with the files' own edits, and with each changed by hand:

| File (samples in the tables) | Edit: media time, duration | ffmpeg | As Pieria cuts |
|---|---|---|---|
| AC-3 192,000 | 256, 191,744 (as written) | 191,744 | same |
| AC-3 192,000 | 256, 150,000 | 150,000 | same |
| AC-3 192,000 | 1,000, 191,744 | 191,000 | same |
| AC-3 192,000 | 0, 191,744 | 191,744 | same |
| AC-3 192,000 | 256, 300,000 | 191,744 | same |
| AC-3 13,696, last sample 1,408 | 256, 13,440 (as written) | 13,440 | same |
| AC-3 13,696, last sample 1,408 | no edit list | 13,696 | same |
| DTS 192,000 | 3,000, 150,000 | 150,000 | same |
| DTS 192,000 | 0, 191,000 | 191,000 | same |
| DTS 8,000, last sample 320 of 512 | 0, 8,000 (as written) | 8,192 | same |
| DTS 8,000, last sample 320 of 512 | 0, 7,900 | 8,092 | same |
| DTS 8,000, last sample 320 of 512 | 100, 7,000 | 7,000 | same |
| DTS 8,000, last sample 320 of 512 | 50, 7,950 | 8,142 | same |
| DTS 8,000, last sample 320 of 512 | no edit list | 8,192 | same |
| FLAC 192,000 | 0, 100,001 | 100,001 | same |
| FLAC 192,000 | 100, 150,000 | 150,000 | same |
| FLAC 192,000 | 3,000, 150,000 | 148,976 | 150,000 |
| FLAC 192,000 | 4,608, 150,000 | 146,928 | 150,000 |
| PCM (`sowt`) 192,000 | 0, 150,000 | 150,528 | 150,000 |
| PCM (`sowt`) 192,000 | 100, 150,000 | 150,428 | 150,000 |
| AAC, ffmpeg's encoder, 23,074 | 1,024, 22,050 (as written) | 22,050 | same |
| AAC, ffmpeg's encoder, 23,074 | 1,024, 15,000 | 15,000 | same |
| AAC, ffmpeg's encoder, 23,074 | 3,000, 15,000 | 15,000 | same |
| AAC, ffmpeg's encoder, 23,074 | 0, 22,050 | 22,050 | same |
| AAC, ffmpeg's encoder, 23,074 | 1,024, 30,000 | 22,050 | same |
| AAC, ffmpeg's encoder, 23,074 | no edit list | 23,074 | same |
| AAC, Apple's encoder, 24,640 | 2,112, 22,528 (as written) | 22,528 | same |
| AAC, Apple's encoder, 24,640 | 2,112, 20,000 | 20,000 | same |
| AAC, Apple's encoder, 24,640 | no edit list | 24,640 | same |

So ffmpeg drops the edit's media time from the start, leaves out samples that start after its
end, and drops the part of the last sample that lies past its end, by the tables' times, from
what that sample decodes to. A DTS sample that decodes to more than the tables give it keeps the
rest; an AC-3, E-AC-3 or AAC sample is cut to its time in the tables even with no edit list, as
if ffmpeg knew their frames last 1,536 and 1,024 samples. Pieria follows all of that. It doesn't follow two
cuts that look like how ffmpeg splits packets rather than anything in the file: FLAC from an edit
a few thousand samples in, where ffmpeg dropped 1,024 or 3,072 samples more, and PCM, whose end
ffmpeg rounded up to a multiple of 1,024 samples from the media's start. ffmpeg's own files have
neither edit.

## Vorbis in Matroska

A Vorbis stream's first packet decodes to nothing: a decoder gives sound from the second on, a
quarter of both blocks. ffmpeg's own Vorbis encoder writes a CodecDelay of 1,024 samples, which
is what that first packet stands for, and ffmpeg 9.0.2 drops nothing more: 4 s at 48 kHz decode
to 192,000 samples, the first of which plays at time 0. So the first packet's length, half its
block, is taken off the delay before samples are dropped. A copy of libvorbis's stream has no
CodecDelay, and its sound starts as much later than the first block's time as that packet lasts
(132 samples into the track for a first block of 256, by the times `ashowinfo` prints).

## Movies written after their first fragment

ffmpeg's `delay_moov` writes a fragmented movie's header once the first fragment is known, with
an edit list of one edit: it starts at the encoder's delay (1,024 for AAC) and lasts 0, as the
length isn't known yet. ffmpeg reads it as an edit without an end: 0.5 s of AAC at 22.05 kHz
gives 11,264 samples. Pieria gives 11,025, as it cuts the last frame to its time in the
fragment, 785 of 1,024.

## Transport streams and raw streams

ffmpeg cuts nothing in a transport stream or a raw AC-3, E-AC-3, DTS or AAC (ADTS) stream: every frame
decodes whole, the encoder's delay included. Blu-ray LPCM decodes to every sample its packets
hold, past the source's end where the last packet is padded (20,160 samples from 0.42 s at
48 kHz). ffmpeg's transport stream of 8 kHz DTS was read back by ffmpeg as MP3 and not decoded;
at 16 kHz and above it was read as DTS.

## Channel weights

`docs/observations/loudness-range.md` found that ffmpeg's `ebur128` filter weighs back, side and
back-centre channels at 1.41 and leaves the LFE out. With one sine at 0.1 of full scale in one
channel at a time, as there:

| Layout | Weight 1 | Weight 1.41 | Left out |
|---|---|---|---|
| `7.1(wide)` | FL FR FC FLC FRC | BL BR | LFE |
| `5.1.2`, `5.1.4` | FL FR FC TFL TFR | SL SR TBL TBR | LFE |
| `7.1.4` | FL FR FC TFL TFR | BL BR SL SR TBL TBR | LFE |
| `hexadecagonal` | FL FR FC TFL TFC TFR WL WR | BL BR BC SL SR TBL TBC TBR | |

Front, wide and top front channels count at 1; back, side and top back ones at 1.41.

A stream whose file names no layout (PCM in Matroska, and WAV without a channel mask, which
ffmpeg reads with an unknown layout) is weighed as ffmpeg's default layout for its channel
count: three channels as 2.1 (the third left out), four as 4.0 (the fourth at 1.41), five as
5.0, six as 5.1, seven as 6.1 and eight as 7.1. Opus of mapping family 255 is the exception
(`opus-in-containers.md`). The same counts from FLAC, and from WAV with a channel mask, follow
the file's own layout: three channels as 3.0, four as quad.

Blu-ray LPCM in 3.0, 4.0, quad, 5.1 and 7.0, from ffmpeg's encoder, measured within 0.01 LU of
ffmpeg with the stored orders `docs/observations/pcm-in-containers.md` records.

## `loudnorm` against `ebur128`

Melete reads ReplayGain's loudness and peak from `loudnorm`'s `input_i` and `input_tp`. That
filter measures after resampling to 192 kHz: `ebur128` behind `aresample=192000` gave its
integrated loudness within 0.06 LU on every file tried. Its numbers sit beside `ebur128`'s as
follows:

| Signal | `ebur128` integrated | `loudnorm` integrated | `ebur128` true peak | `loudnorm` true peak |
|---|---|---|---|---|
| Tones and pink noise, stereo, 44.1 kHz, 3 min | −14.562 | −14.56 | −9.319 | −9.33 |
| Tones and pink noise, 5.1 AC-3, 48 kHz, 3 min | −6.155 | −6.15 | −8.156 | −8.15 |
| Tones, stereo, 8 kHz, 0.5 s | −9.054 | −9.25 | −6.02 | −6.02 |
| White noise at 0.5, 48 kHz, 20 s | −7.658 | −7.84 | −0.57 | −0.57 |
| Tones, 7.1 WAV, 48 kHz, 10 s | −5.140 | −6.25 | −10.46 | −10.46 |

On the three-minute files of tones over pink noise the two agree within 0.01 LU. On bare tones
at 44.1 and 48 kHz `loudnorm` reads up to 0.09 LU lower (−9.19 against −9.108 for a 440 Hz and
660 Hz pair at 48 kHz), and lower still on audio with energy near the top of the band and at low
rates, where the K-weighting filter's shape at the file's rate differs from its shape at
192 kHz. `loudnorm` leaves out the seventh and eighth
channels of 7.1, whatever they are: the 7.1 file measured as its 5.1 part alone. Its loudness
range differs from `ebur128`'s too (6.20 LU against 6.69 on the stereo file above, 19.9
against 9.3 on a tone that steps between two levels); Melete reads that only to level trailers.
