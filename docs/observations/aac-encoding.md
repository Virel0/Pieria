# AAC encoding: the forward transform, and ffmpeg's and Apple's choices, as observed

What Pieria's AAC encoder (`docs/decisions/aac-encoder.md`) takes from observation: how its
forward transform undoes the decoder's measured synthesis, and the defaults, bandwidths and rates
ffmpeg 9.0.2's AAC encoder (`-c:a aac`) and Apple's AudioToolbox encoder (`-c:a aac_at`, through
the same ffmpeg) use, learned by running them as black boxes on synthetic signals and reading
their streams back with ffprobe and ffmpeg's decoder. No encoder's or decoder's source was read.

## The forward transform

The decoder's synthesis is measured (`aac-tables.md`, "Reading lines back out of decoded
audio"): line k of a frame of N samples (2048 long, 256 short) becomes w(n) cos(2 pi / N (n + N/4
+ 1/2) (k + 1/2)), unscaled, overlapped with the frame before, and a short window's lines come out
eight times larger than a long one's for the same quantized value. The encoder runs it backwards:

- **Transform.** The same kernel summed over n, X(k) = sum of w(n) x(n) cos(2 pi / N (n + N/4 +
  1/2) (k + 1/2)), with the frame's window as the decoder has it (long, start, stop, or the eight
  short windows at 448 + 128 j). Through the decoder's synthesis, frames of X / 512 come back as
  the input, one frame late: long frames and the sequence long, start, short, short, stop, start,
  short, stop, long within 2e-5 of a signal peaking near 0.8. The factor of 512 is the same for
  short windows, as the decoder's factor of eight undoes their smaller transform.
- **Computing it.** The cosine, as a function of m = n + N/4, is odd about m = N/2 - 1/2 and
  changes sign every N, so the N windowed samples fold into N/2 values whose DCT-IV is X. The
  decoder's inverse transform (`pieria-vorbis`'s) computes a DCT-IV too: its output sample n, for
  n from N/4 to 3N/4, is the DCT-IV's value 3N/4 - 1 - n, negated. Its lines matched the direct
  sum within 1e-4.
- **Delay.** A click comes out of the decoder (untrimmed) 1024 samples late: the first frame's
  transform starts a frame before the input.

## ffmpeg's defaults

ffmpeg's encoder given no bit rate, on 6 s of independent white noise in each channel (one
`anoisesrc` per channel merged with `amerge`), at 8000 to 96000 Hz; the stream's bit rate from
ffprobe:

| Layout | Elements | Bit rate (kbit/s), 22.05 to 96 kHz | At 8 kHz |
|---|---|---|---|
| mono | S | 68.9 to 69.7 | 37.2 |
| stereo | C | 126.9 to 128.5 | 72.8 |
| 2.1 | C L | 143.9 to 144.6 | 79.8 |
| 4.0 | S C S | 262.4 to 266.4 | 149.5 |
| 5.0 | S C C | 320.0 to 325.1 | 186.6 |
| 5.1 | S C C L | 339.7 to 341.4 | 194.0 |
| 7.1 | S C C C L | 466.0 to 468.5 | 271.6 |

Each fits 69 kbit/s for a single channel, 128 for a pair and 16 for a low-frequency channel. 20 s
of mono noise at 44.1 kHz came out at 69,236 bit/s without a bit rate and with `-b:a 69000`, and at
68,168 and 69,683 with 68000 and 69500; 2.1 came out at 143,999 without one and with 144000; stereo
at 128,062 without one and with 128000. At 8 kHz less comes out than asked for.

## Bandwidth

White noise (stereo, 0.1 RMS, 44.1 kHz, 4 s) through each encoder at each bit rate, the decoded
spectrum in 4096-point frames against its level from 2 to 8 kHz; the frequency where it falls
6 dB (smoothed over 200 Hz):

| Stereo kbit/s | 32 | 48 | 64 | 96 | 128 | 160 | 192 | 256 | 320 |
|---|---|---|---|---|---|---|---|---|---|
| ffmpeg | 3.8 | 7.5 | 12.4 | 15.8 | 17.2 | 17.9 | 19.3 | none | none kHz |
| AudioToolbox | 11.6 | 11.6 | 11.6 | 15.6 | 17.1 | 18.1 | 19.3 | none | none kHz |

"None" is no fall below 22.05 kHz.

## Sample rates

ffmpeg's encoder takes the 13 rates the setup data has (`aac-setup-data.md`). A one-second tone
at another rate came out at the nearest of them: 192000 and 176400 Hz at 96000, 50000 at 48000,
37800 at 32000 and 6000 at 7350.

## Padding

AudioToolbox at a constant bit rate (`-aac_at_mode cbr -b:a 128k`, stereo silence at 44.1 kHz,
ADTS) pads each frame with fill elements between its channel pair and its end element, read as
`aac-syntax.md` lays fill elements out: one of 246 bytes in the first frame, and in each of the
next three one of 269 bytes (the most one holds) then one of 93, 93 and 92. Every bit of every
fill element's bytes was zero, so each starts with the extension type 0, which isn't SBR data.
ffmpeg's encoder at the same rate wrote 13-byte frames of silence without padding.

## AudioToolbox's tools

AudioToolbox's streams (`-c:a aac_at -b:a K`, 8 s stereo at 44.1 kHz, through MP4 and copied out
to ADTS) read back with Pieria's decoder, which counted each channel's window sequence and shape,
its bands' books and its TNS filters, and each pair's M/S flags. Twelve signals: the five of
`aac-encoder.md` and seven more like music (a piano, a pad of detuned sawtooth voices, a sung
line, plucked guitar chords, a drum kit, a mix of them, speech-like syllables). Shares are of
channels' frames (window shape, short windows, TNS), or of coded bands (M/S); intensity bands are
counted in the second channel of each pair, out of about 13,500 a stream at 64 kbit/s.

| kbit/s | Sine window | Short windows | TNS | M/S bands | Intensity bands | Noise bands |
|---|---|---|---|---|---|---|
| 64 | none | 0 to 26% | 0.6 to 35% | 15 to 100% | 0 to 11,345 | none |
| 128 | all but tones (1%), music (67%) and the band (43%) | 0 to 31% | 0.4 to 48% | 23 to 99% | 0 to 12,808 | none |
| 256 | as at 128 | as at 128 | as at 128 | 56 to 98% | 0 to 2,287 | none |

- **Window shape** follows the bit rate and the signal: the Kaiser-Bessel-derived window in every
  frame at 64 kbit/s; from 128, the sine window, but for the tones and some of the frames of the
  two signals of decaying harmonic notes.
- **Short windows**: most on the noise bursts (26 to 31% of frames) and the drums (15 to 24%),
  none on the pad. On the piano, 11% from 128 kbit/s against Pieria's 3.5%.
- **TNS**: on the band signal (35 to 48% of frames), the sung line and the speech (21 to 28%) and
  the noise bursts (22 to 23%), the drums (6 to 9%); on the rest 4% or less. Every filter ran down the lines. In long
  windows they covered 37 bands of 49 (from 1.2 kHz) or 30, at orders 2 to 11; in short windows
  10 bands of 14 (from 2.8 kHz), at orders 2 to 7.
- **Intensity stereo** on most signals at 64 and 128 kbit/s (11,345 bands on the piano at 64,
  12,808 on the pink noise at 128), less at 256, never on the pad or the noise bursts.
- **Noise bands** (perceptual noise substitution) in none of the 36 streams.
- **Coded bands**: the long frames' max_sfb was 39 of 49 at 64 kbit/s (bands up to 13.8 kHz,
  though the level falls 6 dB by 11.6 kHz, as "Bandwidth" shows), 48 at 128 (up to 20.0 kHz) and
  49 at 256.
- **Bits**: on the piano at 96 kbit/s a frame's sections took 95 bits, its scale factors 284 and
  its values 1,751, where Pieria's took 239, 273 and 1,613.

## Low bit rates

Seven 15-second stereo music clips at 44.1 and 48 kHz (singing, piano, drums), through ffmpeg
9.0.2's encoder (`-c:a aac -b:a K`) and AudioToolbox (`afconvert -d aac -b K -s 1`, an average bit
rate), read back with Pieria's decoder as "AudioToolbox's tools" counts:

- **Sample rate.** AudioToolbox wrote 32 kHz streams at 64 kbit/s from both rates, and kept the
  source's rate at 96 and 128. ffmpeg kept the source's rate.
- **Noise bands.** On a clip of singing at 48 kHz, ffmpeg sent 45 to 61% of its channels' bands
  from 4.1 kHz to its bandwidth as noise bands at 64 kbit/s, 17 to 31% at 96 and 5 to 20% at 128,
  none below 4.1 kHz; on a clip of cymbals at 128, 2 to 28%. AudioToolbox sent none; at 96 kbit/s,
  10 to 44% of its bands from 2.2 kHz up were intensity bands, counted over both channels.
- **Bit rate.** As MP4 reports it, ffmpeg's streams came out from 0.1% under to 1.6% over the rate
  asked for, and AudioToolbox's from 3.7% under to 2.4% over.

## Temporal noise shaping

ffmpeg's encoder can turn its TNS off (`-aac_tns 0`). On 8 s of noise bursts over quiet pink
noise (stereo, 44.1 kHz), decoded by ffmpeg and measured as the encoder's decision records:

| kbit/s | SNR, TNS off | SNR, TNS on | NMR, TNS off | NMR, TNS on |
|---|---|---|---|---|
| 64 | 1.48 | 1.44 | 10.44 | 10.55 |
| 128 | 4.08 | 4.02 | 6.35 | 6.34 |
| 256 | 10.95 | 10.62 | -0.84 | -0.86 |

TNS moved the noise-to-mask ratio by 0.11 dB at most.

## In MP4

ffmpeg's `ipod` muxer, given its AAC encoder's stream of 8 s of music at 128 kbit/s, wrote the
`esds` decoder configuration's peak bit rate as 128,000, the bit rate asked for, and its average
as 127,849, the frames' bytes over the track's duration, which ffprobe reported as the stream's
bit rate. Its AudioSpecificConfig carried the SBR extension with its flag clear
(`aac-setup-data.md`). The edit list and the roll group are in `m4a-gapless.md`.
