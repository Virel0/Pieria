Decision: `pieria pcm FILE [STREAM] --format s16le|f32le [--from SECONDS] [--duration SECONDS]
[--channels 1|2] [--rate HZ] [--loudness]` writes an audio stream (the one at STREAM in the probe's
report, or the first, as Melete's `-map 0:a:0` picks it), or a window of it, as raw interleaved
PCM on standard output: Melete's fingerprint windows (`-ss S -t L -i FILE ... -ac 1 -ar 8000 -f
s16le`) and its analysis pipe (`-f f32le` at the file's own layout). The window is cut as ffmpeg
cuts one with `-ss` and `-t` before `-i` (`docs/observations/pcm-windows.md`): `--from` counts
from the file's start (`Report::start_ns`), its first sample is the one nearest the start
(halves up), and it holds `⌊L · rate + ½⌋` samples or what is left. Resampled, it holds the
`⌈L · new rate⌉` outputs on the new rate's steps from its first input sample, or what the samples
left give; the resampler is `pieria-resample` (`resampling.md`), fed from a lead of at least
2,048 outputs' worth before the window and as much past it, so neither end is cut from silence.
`--channels 1|2` folds down as ffmpeg's `-ac` does (`downmix.md`), scaled so nothing passes full
scale for 16-bit output only, as ffmpeg scales; kept channels come in ffmpeg's order, WAVE's.
Integers go to floats as `x / 2^(bits − 1)` and to 16 bits by dropping low bits; floats to 16
bits as the nearest step, halves up. With `--loudness`, the window as decoded, before folding or
resampling, is also measured, and what `pieria loudness` prints for it follows on standard error
as one line of JSON after the audio; errors keep their one-line message there.

To start near a window rather than decode a long file from its start, `pieria-audio` gains
`each_block_from`: it starts reading a second before the window, at the last cluster Matroska's
cues put there or the last sample MP4's sample tables do, and tells where each block sits on the
stream's timeline. ALAC in MP4 and Matroska, whose frames are independent, is decoded on several
threads there as in every other job; other codecs on one, ahead of the thread that writes. A cue
is used only if it holds: a Cluster ID where it points, from the first
cluster on and before the file's end, and the cluster's first block of the track no later than
the time asked for; otherwise the stream is decoded from its start. MP4's times are samples, so
blocks sit exactly where they say, after the track's leading empty edits, which start it later on
the movie's timeline. Matroska's are milliseconds, which a muxer may round twice (the frame's time
and the codec delay's): each block's time bounds where it can sit to within a millisecond, and
the bounds of every block read since (moved on by the samples decoded) narrow that down; for
codecs whose frames all last the same (AAC, AC-3, E-AC-3, DTS, TrueHD, MP3, Opus), a block sits at
the one frame start those bounds hold, counted from the track's first block (where decoding from the
start puts it, though the track may start after the picture), so a window
cut after a seek holds the same samples in the same places as one cut from the start. A block whose
time can't follow on starts the narrowing again. Read from the start, a stream's blocks are
counted from its first, placed the same way. In AVI, PCM and streams of a frame a chunk are read
from the last chunk a second before too, by the index and the count of samples before it. Other
containers (MPEG-TS, Ogg), AVI's other streams and files that
are one stream are decoded from the start, a transport stream's first block placed by its first
presentation time.

Why: Melete's fingerprints compare windows across episodes, so their samples must be the same
from one run to the next and sit where their times say; matching ffmpeg's cut keeps every
window's length and first sample as Melete gets them today. Where ffmpeg errs, Pieria doesn't
copy it: in Matroska ffmpeg places windows by millisecond times, up to 4 samples off at 44.1
kHz where Pieria's were within 1 and exact once settled; at the start of a Matroska file whose
audio is timed from before 0, and in AAC M4A files with an edit list, ffmpeg dropped up to a
frame (`pcm-windows.md`). Anchoring the resampled output on the window's first input sample
rather than its exact start brought Pieria's output 7 dB closer to ffmpeg's where the start fell
between samples. Starting from the cues makes a credits window at the end of a 45-minute episode
cost what a window at its start does. Measured on 45-minute episodes (1080p H.264 with E-AC-3 5.1
or AAC stereo, in Matroska and MP4), Melete's two windows took 0.69 to 1.31 s against ffmpeg's
0.76 to 1.70 s (6.8 s under heavy load), with 4.3 to 10.3 MiB of memory against 28 to 38 MiB;
against ffmpeg resampling at Pieria's quality (`filter_size=128`), 2.7 to 7.9 s. Music analysis
with loudness took 0.45 to 0.54 s against ffmpeg's 7.0 to 10.2 s on 4-minute FLAC, MP3 and AAC
tracks, with 4.2 to 4.6 MiB against 69 MiB. All on arm64.

Date: 2026-12-13
