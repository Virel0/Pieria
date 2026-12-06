Decision: `pieria-compress` compresses decoded audio as ffmpeg's `acompressor` does
(`docs/observations/compressor.md`), with a design from general signal-processing practice: a
feed-forward compressor that detects the mean of the channels' magnitudes, smooths its square
with a one-pole filter whose coefficient is `1 / (time in ms × rate / 4000)` (the attack's while
the level rises, the release's while it falls), and takes the gain from the root of that through
a static curve in decibels: none below the threshold, `1 / ratio` of each decibel above it, and a
quadratic soft knee between, then the make-up gain. One gain goes to every channel. Settings are
taken by `acompressor`'s names and ranges (`threshold`, `ratio`, `attack`, `release`, `makeup`,
`knee`), unnamed ones at its defaults. The arithmetic is in doubles but for the curve's logarithm
and exponential, in floats.

`pieria convert --compress OPTIONS` compresses before encoding, after any fold-down, as Melete's
`aresample=…,acompressor=…` chain does: the audio becomes floats first, integers as their
fraction of full scale, the fold-down happens in floats, and the result is encoded as 24-bit
ALAC, as ffmpeg's is.

Why: Melete's dialogue mode asks ffmpeg for this compressor, and a host moving to Pieria should
hear the same. Against ffmpeg's float output, the compressor came within two units in the last
place of an `f32` at Melete's settings and at the defaults; through `pieria convert`, 3 minutes
of 16-bit and 2 of 24-bit stereo, and 3 minutes of 5.1 with Melete's downmix, came out within one
step of 24 bits of ffmpeg's ALAC. Taking the logarithm and exponential in floats kept that and
took a further 4 % off the job's time on x86-64.

Date: 2026-12-06
