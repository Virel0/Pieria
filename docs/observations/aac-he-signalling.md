# How a stream says it's HE-AAC, as observed

`aac-setup-data.md` records where a stream's setup can signal SBR. This file records what
ffmpeg 9.0.2 (`-c:a aac`, and ffprobe) makes of each signal when it decodes: when it decodes SBR,
at which rate, and in how many channels. It also records how Pieria's whole decode of
AudioToolbox's HE-AAC files compares with ffmpeg's and AudioToolbox's. No standard text, and no
decoder's source, was read. The model that wrote the scripts had met descriptions of HE-AAC's
signalling in its training and used them only to choose which cases to try. What follows is
what ffmpeg's output showed.

The streams are AudioToolbox's HE-AAC from `crates/pieria-aac/tests/files/make.sh`, and a
20-second stereo tone encoded the same way (238 frames, 12000 Hz core), changed by scratch
scripts. The scripts did two things: they took a frame's SBR fill element out, and they put the
same frames into MP4 behind a chosen AudioSpecificConfig. None of these streams is committed;
the cases that matter are rebuilt in the tests.

## When ffmpeg decodes SBR

| The setup says | First frame | ffmpeg's output |
|---|---|---|
| Nothing: ADTS, or a config of the core alone (implicit) | SBR data | SBR: 2048 samples a frame at twice the core's rate |
| Nothing | No SBR data | The core: 1024 samples a frame at its own rate, for the whole stream |
| The sync extension (`0x2B7`) with its flag set, or object type 5 | Either | SBR for the whole stream |
| The sync extension with its flag clear | Either | The core alone, warning that SBR was found though signalled absent |

- **The first frame decides.** The first frame's SBR fill element was taken out of the tone
  stream, then that of the first 2, 5, 10 and 20 frames. Every time, ffmpeg decoded the whole
  stream as the core alone, frames with SBR data included. In MP4 behind a config of the core
  alone it said "Implicit SBR was found with a first occurrence after the first frame". With
  the SBR data left in, the same frames in ADTS and behind each config gave the same output,
  sample for sample.
- **Data without a header counts.** The tone stream cut to start at a frame whose SBR data has
  no header (frames 3 and 11, 30 frames each) still decodes with SBR. The frames before the
  next header give the core at twice its rate, as `aac-sbr-decode.md` found for crafted streams.
  Pieria's decode matched ffmpeg's within 4.5e-7.
- **A signalled stream whose first frame has no SBR data** decodes with SBR. That first frame
  gives the core at twice its rate. Pieria matched within 4.5e-7 behind the sync extension and
  behind object type 5.
- **SBR found where the setup or the first frame ruled it out** isn't simply stepped over. The
  core comes out 481 samples late, plus a residue of up to 6e-4 (its peak about 0.3). The core
  alone, as Pieria gives it, has no such delay. This is the one case below that Pieria doesn't
  match (see "What doesn't match").

## Channels

ffmpeg decodes a mono core with SBR to two channels, the same, as the mono test file showed in
ADTS and behind every config tried, with one exception. A config that carries parametric
stereo's extension (`0x548`) with its flag clear decodes to one channel. ffprobe reports
these as follows:

| Config, mono core at 22050 Hz | ffprobe | Channels decoded |
|---|---|---|
| The core alone, and ADTS | HE-AACv2, 44100 Hz | 2 |
| Sync extension, no PS extension | HE-AAC, 44100 Hz | 2 |
| Object type 5 | HE-AAC, 44100 Hz | 2 |
| Sync extension, PS extension with its flag clear | HE-AAC, 44100 Hz | 1 |

## Parametric stereo in the frames

In AudioToolbox's HE-AACv2 ADTS file (`at-hev2-stereo-44k-sine.aac`, a mono core, 11 frames),
every frame's SBR data sets the extended data flag (`aac-sbr-syntax.md`). After the count (4
bits, or 15 and 8 more) come 2 bits reading 2, in all 11. In the HE-AAC files, mono and stereo,
none of the 13,600 frames a scratch reader parsed sets the flag. So extended data starting with
ID 2 marks parametric stereo.

Only frames with an SBR header can be read, so that's where parametric stereo first shows. A
3-second HE-AACv2 stream from the same encoder carries headers in frames 0, 1, 23, 44 and 65.
Entered at frame 3, ffmpeg gives its two channels the same until frame 43, 20 frames past the
next header, and stereo from there. Pieria's two channels match ffmpeg's within 6.7e-6 of the
peak over the whole stream (`aac-ps-decode.md`); before parametric stereo was decoded, they
matched within 8.6e-7 until frame 23, and the stream was refused from there. AudioToolbox's mono HE-AAC test file,
entered at its second frame, has no header at all: ffprobe calls it HE-AACv2 at 44100 Hz, and
Pieria's decode matches ffmpeg's within 1.1e-6.

## Rates ffprobe reports

With SBR and a rate in the config, ffprobe reports that rate. Without one, it reports twice the
core's at every core rate. In the tone stream, with the ADTS header's rate changed to 16000,
24000, 32000 and 48000 Hz (the core no longer decodes cleanly, but the signalling stands), it
reported 32000, 48000, 64000 and 96000 Hz. For the test files in MP4 and Matroska behind a config of
the core alone, it reported HE-AAC at 48000 Hz for the stereo file and HE-AACv2 at 44100 Hz for
the mono one. ffprobe takes the profile from the first frame it decodes. A signalled stream whose
first frame lacks SBR data is reported as LC at the doubled rate.

## The whole decode against ffmpeg

Through `Decoder::from_adts`, frame after frame, against ffmpeg's decode of the same file, the
largest difference in any sample as a share of the file's peak:

| File | Frames | Largest difference |
|---|---|---|
| `at-he-mono-44k-chirp.aac` (two channels out) | 11 | 1.4e-6 |
| `at-he-stereo-48k-clicks.aac` | 11 | 1.0e-6 |
| `at-he-stereo-32k-noise.aac` | 9 | 6.2e-7 |
| `at-he-stereo-24k-sine.aac` | 7 | 3.2e-6 |
| The 20-second tone (local) | 238 | 3.5e-6 |

Behind a config of the core alone, the sync extension and object type 5, the same frames give
the same output. Two 5-minute files made locally with Apple's `afconvert` were also compared.
Both are pink noise and two tones; one is stereo at 48000 Hz and 64 kbit/s (7,034 frames), the
other mono at 44100 Hz and 32 kbit/s (6,463 frames).

| File | Channel-frames | Within 1e-5 | Near large gains, over 1e-5 | Others over 1e-5 |
|---|---|---|---|---|
| Stereo | 14,068 | 12,990 | 948 (worst 1.6e-3) | 130 (worst 3.4e-4) |
| Mono | 6,463 | 6,364 | 0 | 99 (worst 1.1e-4) |

"Near large gains" means a channel-frame where an envelope gain reached 1,000 or more, in that
frame or in one of the 3 before it. The synthesis bank carries a frame into the next. Their
cause is described below.

## Against AudioToolbox

`afconvert -f WAVE -d LEF32` decodes the four test files to as many samples as Pieria and
ffmpeg do, 962 samples earlier. Shifted by that much, every sample is within 3.5e-6 of the peak
of Pieria's, and the energy in each of 16 equal bands up to the output's Nyquist frequency
agrees within 0.01 dB. On the noise file, 40 % of the energy is above the core's band. On the
20-second tone, every sample is within 3.8e-6.

## What doesn't match

- **Silent sources scaled up.** In the stereo 5-minute file, the core encoder leaves frames
  with almost nothing above 1.5 kHz: 73 to 98 dB below the frame's energy up to 6 kHz, and
  137 dB or more below above it. The copies of those
  subbands hold only each decoder's rounding, and envelope gains of 1,000 to the cap
  (`aac-sbr-decode.md`) raise it into the output. Pieria, ffmpeg and AudioToolbox all disagree
  there, by about the same amount: medians 7.2e-4 between Pieria and ffmpeg, 5.7e-4 between
  ffmpeg and AudioToolbox, and 6.8e-4 between Pieria and AudioToolbox. *(2026-12-08)* That
  the output there rests on rounding was checked by moving the analysis bank's output by
  amounts far below what the core carries, in a scratch build: adding 1e-8 to each subband
  sample (a third of them up, a third down) moved Pieria's output in those channel-frames by
  a median 1.2e-4 (at most 5.1e-4), close to the differences between decoders, and in all the
  others by a median 5.4e-8; adding 1e-9 moved them a tenth as much. A rule can't be read
  from output decided at that level, so these frames are left as they are.
- **Ordinary frames.** Of the rest, 130 stereo and 99 mono channel-frames differ from ffmpeg by
  more than 1e-5, the worst by 3.4e-4. Here ffmpeg and AudioToolbox agree more closely than
  Pieria does with either: medians of 7.9e-6 and 6.5e-6 against Pieria's 2.0e-5 and 1.9e-5.
  Every one of them has a noise band whose inverse filtering mode is 3, the strongest
  whitening, as 39 % of the stereo file's channel-frames and 45 % of the mono file's do. One
  such stereo frame copies from a core band 65 dB below its neighbours. Neither the chirp
  factor's floor nor 32-bit sums in the prediction removed them. *(2026-12-08)* They are the
  frames whose prediction rests on rounding, as for the pure tones of `aac-sbr-invf.md`: with
  the prediction's sums rounded to 32 bits at each step, Pieria's output moves by more than
  1e-6 in 125 of the 150 stereo channel-frames over 1e-5 with no gain of 1,000 in the frame
  itself, and in 92 of the 99 mono frames, against 107 of the other 12,988 stereo
  channel-frames and 150 of the other 6,364 mono frames. Where the prediction is well
  conditioned, the decoders agree; where it isn't, each decoder's rounding decides.
- **SBR after the first frame ruled it out**, above: Pieria gives the core undelayed.
