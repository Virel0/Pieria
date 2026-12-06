# MP3 encoding: the analysis filter bank, and LAME's choices, as observed

What Pieria's MP3 encoder (`docs/decisions/mp3-encoder.md`) takes from observation: how its
analysis filter bank and transform undo the decoder's measured synthesis, and the defaults and
bandwidths LAME uses, learned by running ffmpeg 9.0.2's `libmp3lame` as a black box on
synthetic signals and reading its streams back with `pieria-mp3`'s decoder and ffmpeg's.

## The analysis filter bank and transform

The decoder's synthesis is measured (`mp3-synthesis.md`): line m of subband s becomes subband
samples through an inverse MDCT with a sine window, odd subbands' odd slots are negated, and
each slot's 32 subband samples make 32 output samples through
y(32t + n) += x_s(t) h(n) cos(pi/32 (s + 1/2)(n + 16)), n from 0 to 511, with the measured
window h. The encoder runs each step backwards:

- **Filter bank.** The adjoint of the synthesis: x_s(t) = sum over n of h(n) cos(pi/32 (s +
  1/2)(n + 16)) u(32t + n), the samples u taken oldest first. The window's mirror image can't
  stand in for it: the 8 taps where the cosine is zero in every subband were never measured and
  are 0, so h isn't symmetric there, and an analysis with the mirrored window and phase n - 16
  gave back the input only 15 dB above its error. Through the decoder's synthesis, the adjoint
  passes a signal of two tones and a click back 32.001 times over, at a delay of 480 samples,
  with an error 95 dB below it; the analysis window is scaled by 1/32.
- **Transform.** The forward MDCT of each subband over two granules' 36 slots, X(m) = 1/9 sum
  over t of w(t) z(t) cos(pi/72 (2t + 19)(2m + 1)), with the block type's window as the decoder
  has it (start, stop and long), or for short blocks the three windows of 12 at slots 6, 12 and
  18 with 1/3 in place of 1/9; odd subbands' odd slots negated before it, as the decoder negates
  them after; and the alias butterflies' rotation undone. Through the decoder's alias reduction,
  inverse transform and synthesis, long blocks and the sequence long, start, short, short, stop,
  long, start, short, stop come back within 2e-4 of a signal peaking near 1.
- **Delay.** A click comes out of the decoder (untrimmed) 1056 samples late: the filter bank's
  480 and a granule of 576 for the transform's overlap. ffmpeg's and Apple's decoders trim 529
  of these themselves (`mp3-gapless.md`), so an Info frame says 527.

## LAME's defaults through ffmpeg

- **Bit rate** when none is given: 128 kbit/s for stereo and 64 for mono at 44.1 kHz, 64 and 32
  at 22.05 kHz, 24 and 8 at 8 kHz (one-second tones, read from ffprobe).
- **Mode**: joint stereo; a stereo tone at 320 kbit/s sent mid/side in every frame after the
  first.

## LAME's bandwidth

White noise (stereo, 0.1 RMS, 44.1 kHz, 4 s) through LAME at each setting, the decoded spectrum
in 4096-point frames against its level from 2 to 8 kHz; the frequency where it falls 6 dB:

| Setting | 64 | 96 | 128 | 160 | 192 | 256 | 320 kbit/s |
|---|---|---|---|---|---|---|---|
| 44.1 kHz stereo | 8.5 | 13.4 | 16.5 | 17.3 | 18.6 | 19.3 | 20.0 kHz |

| Setting | `-V 0` | `-V 2` | `-V 4` | `-V 6` | `-V 9` |
|---|---|---|---|---|---|
| 44.1 kHz stereo | none below 22.05 | 18.6 | 17.2 | 16.5 | 7.6 kHz |

At 22.05 kHz stereo, 32 kbit/s fell at 5.4 kHz and 64 at 10.0; at 11.025 kHz, 32 and 64 kbit/s
both at 5.0 kHz. Per channel, the same bit rate gives about the same bandwidth whatever the
sample rate, up to the Nyquist frequency.
