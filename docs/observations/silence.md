# ffmpeg's `silencedetect`, observed

Melete finds where sound starts and stops in its own code, on samples ffmpeg decodes
(`sound/bounds.rs`, `segments/ending.rs`); ffmpeg's `silencedetect` is the tool a host would run
for the same answer without decoding itself. What follows was learned from ffmpeg 9.0.2's
reports alone, as a black box, on signals made for it.

- **A silent sample** is one whose magnitude is below the noise level on every channel: a
  sample at exactly the level isn't silent, nor is a frame where one channel of two plays.
  Negative samples count by their magnitude.
- **A silence** is a run of silent samples at least the duration long, in samples `duration ×
  rate` rounded down (4,000 at 0.5 s and 8 kHz, and 2 at 0.0003 s, where 2.4 would round to 2):
  3,999 silent samples at 0.5 s weren't one, 4,000 were. It starts at its first silent sample and
  ends at the first sample that isn't, or at the stream's end, where its end is reported too.
  A duration of 0 gave a silence of no length at the sample after a run; Pieria refuses
  durations under one sample.
- **Levels:** `-60dB` and `0.001` are the same level. Floats are compared with it as they are.
  Integers are compared in the width ffmpeg's decoders give them, 16 or 32 bits, against the
  level times that width's largest value, rounded down: 16-bit 31 was silent at 0.001 (32.767)
  and 32 wasn't; 102 was at −50 dB (103.6) and 103 wasn't; at 0.0009765625 (32.0 against 32,768,
  but 31.99 against 32,767) 31 wasn't; 32-bit 2,147,482 was at 0.001 and 2,147,483 wasn't.
- **Times** are printed in seconds to six significant digits, from the samples counted, but for
  streams whose timestamps ffmpeg estimates: on a raw AC-3 file at 44.1 kHz, and on a Matroska
  copy of it, its times drifted ahead of the samples by up to 44 ms over three minutes while it
  decoded the same number of samples.
