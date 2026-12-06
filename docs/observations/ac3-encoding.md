# AC-3 and E-AC-3 encoding in ffmpeg 9.0.2, as observed

What ffmpeg's `ac3` and `eac3` encoders write, and how its and Apple's decoders read streams,
where it bears on Pieria's encoder (`docs/decisions/ac3-encoder.md`). Learned by encoding
synthetic signals (a music-like mix of decaying harmonic notes, noise bursts, tones, pink noise;
stereo and 5.1, 1 to 300 seconds) with ffmpeg as a black box and reading the streams back with
`pieria-ac3`'s decoder, field by field. `docs/observations/eac3-decoding.md` lists the E-AC-3
syntax ffmpeg's encoder uses.

## Length and delay

- Both encoders write `ceil(L / 1536)` frames for `L` input samples per channel. A decoder gives
  `1536` per frame starting with 256 samples of silence, so the last `1536 · frames − 256 − L`
  samples, when that is negative, are lost: a 192,000-sample input loses its last 256.
- In MP4, ffmpeg writes an edit list that skips the 256 samples: a 44,100-sample input decodes
  back to 44,100 samples.

## Choices in the frames

- **No block switching**: no block of any of the four test signals, noise bursts included,
  used the short transforms, in AC-3 or E-AC-3.
- **Coupling**, read with `pieria-ac3`'s decoder:
  - AC-3 stereo at 192 kbit/s: `cplbegf` 8 and `cplendf` 12, bins 133 to 216 (12.4 to 20.3 kHz
    at 48 kHz), the channels ending at bin 133, in three bands: sub-band 8, 9 to 11 and 12 to 14,
    table E.1.12's structure from sub-band 8. At 256 kbit/s: `cplbegf` 12 and `cplendf` 12, bins
    181 to 216, one band.
  - E-AC-3 5.1 at 384 kbit/s: `cplbegf` 11 and `cplendf` 10, bins 169 to 192 (15.8 to 18.1 kHz),
    two bands; at 448 kbit/s: bins 181 to 216 as stereo at 256, one band; at 640 kbit/s: no
    coupling.
  - Every channel is coupled, in every block, with leak codes 0 and 0 and the coupling channel's
    fine SNR offset the channels'. On the music-like signal no phase flags are set, and the
    coordinates change from one block to the next in most blocks.
- **What coupling is worth to ffmpeg's encoder**: with `-channel_coupling 0` against its
  default, on the 20 streams of the encoder's comparison (stereo AC-3 at 192 and 256 kbit/s, 5.1
  E-AC-3 at 384, 448 and 640 kbit/s; music-like, noise bursts, tones, pink noise; the measures of
  `docs/decisions/ac3-encoder.md`), coupling raised the SNR by 0.08 dB on average, from 0.96 dB
  lower to 2.06 dB higher, and raised (worsened) the noise-to-mask ratio by 0.18 dB. On a signal
  whose channels share panned sources it raised the SNR by 0 to 1.05 dB.
- **Bit allocation**: AC-3 frames send `dbpbcod` 3 (a knee of 2816) and `floorcod` 7, with one
  coarse offset and the same fine offset for every channel.
- **Exponents**: stationary signals send new exponents in block 0 and reuse them in the other
  five; noise sends new exponents in more blocks.
- **Rematrixing**: on two unrelated tones, only the last band.

## Decoding

- Apple's decoders, through ffmpeg's `ac3_at` and `eac3_at`, give 288 samples fewer than
  ffmpeg's own for the same stream, ffmpeg's or Pieria's, with the 256 samples of silence at the
  start removed, so their output lines up with the input.
- ffmpeg's prober takes a raw AC-3 stream of 192-byte frames (32 kbit/s at 32 kHz) whose header
  puts 0x47 at the same place in every frame for MPEG-2 transport packets of 192 bytes, and
  can't open it; this happens to ffmpeg's own encodes too. Naming the format (`-f ac3`) reads it.
