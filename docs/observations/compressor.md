# ffmpeg's `acompressor`, observed

Melete's dialogue mode has ffmpeg compress a conversion's sound with
`acompressor=threshold=0.063:ratio=3:attack=10:release=250:makeup=2` (`transcode/audio.rs`).
What follows was learned from ffmpeg 9.0.2's output alone, floats in and out, as a black box.

## The curve

Steady levels from −60 to 0 dBFS, a second each, came out with gains that, once settled, followed
a curve with a quadratic soft knee in decibels: no change below the knee; above it, each
decibel over the threshold reduced to one of `ratio`; in between, over a knee of 9.03 dB (the
default `knee` of 2.82843 as a factor of level) centred on the threshold, `(1/ratio − 1) · (L −
T + W/2)² / 2W`, with `L` the level, `T` the threshold and `W` the knee in dB. With Melete's
settings, −24, −20 and 0 dBFS came out 0.757, 2.685 and 16.009 dB down, then twice as loud from
the make-up gain; every measured level matched the formula to 0.0001 dB.

## The level it follows

- A step from 0.001 to 0.5 at 48 kHz: the level the gain implies, squared, rose by 1/120 of the
  way to 0.25 on the step's first sample and each after it, and fell by 1/3000 of the way a
  sample when the step ended: a one-pole smoother of the square of the level, rising with
  `1 / (attack in ms × rate / 4000)` and falling with the same for the release, the sample's own
  value included before its gain is worked out. The gain follows the square root (RMS).
- Two channels, at 0.5 and 0, at 0.5 and 0.25, and at 0.5 and −0.25: the level was the mean of
  their magnitudes (0.25, 0.375, 0.375), not of their squares or the larger, and both channels
  took the same gain.
- The smoother starts at 0.

A model of all this, in double precision, matched ffmpeg's float output to within 6 · 10⁻⁸
of each sample over three seconds of stereo tones and noise whose loudness stepped between
quiet, medium and loud, at 44.1 kHz.

## Formats

The filter works in floats. A 16-bit source compressed and then encoded to ALAC by ffmpeg came
out 24-bit: the samples became floats, their fraction of full scale, and went to the encoder as
floats do. With Melete's downmix before it (`aresample=…,acompressor=…`), the fold-down happened
in floats too.
