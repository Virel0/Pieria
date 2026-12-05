# ffmpeg's EBU R 128 meter, as observed

Melete takes loudness from ffmpeg's `ebur128` and `loudnorm` filters, so `pieria-loudness` is
checked against the `ebur128` filter's numbers. ITU-R BS.1770-4 and EBU Tech 3341 and 3342 leave
some choices to the meter: how often the short-term loudness behind the loudness range is
sampled, how its percentiles are taken, and how channels other than left, right, centre and the
two surrounds are weighed. What ffmpeg chooses was learned by running it as a black box, as
below; its source wasn't read.

## How it was run

ffmpeg 9.0.2, with `-af ebur128=peak=true+sample:metadata=1,ametadata=print:file=-`, which
prints each value after every frame: the integrated loudness and loudness range to three
decimals, the peaks as fractions of full scale to three decimals. The last frame's values are
the whole stream's. Signals came from its `aevalsrc` and `anoisesrc` sources at 44.1, 48 and
96 kHz; the same samples, written out as 32-bit floats, went through a test program on the
`ebur128` crate, which takes the short-term loudness every 100 ms when asked.

## Channels

One 1 kHz sine at 0.1 of full scale in one channel at a time, every other channel silent, in the
layouts `5.1`, `5.1(side)`, `7.1`, `quad` and `6.1`:

| Channel | Integrated loudness |
|---|---|
| Front left, right or centre | −23.01 LUFS |
| Back left or right, side left or right, back centre | −21.52 LUFS, 1.49 LU louder: weight 1.41 |
| LFE | −70 LUFS: left out |

So every back and side channel weighs 1.41. The LFE channel's peaks still count: a 0.8 sine in
it alone gave a true and sample peak of 0.800. A mono stream is measured as one channel, at
weight 1, unless the filter's `dualmono` option is set; `loudnorm` does the same (−23.05 LUFS for
the same sine in mono). The filter converts samples to doubles but doesn't resample: at 44.1 kHz
its log shows the format change alone.

## Loudness range

The `ebur128` crate's own loudness range samples the short-term loudness once a second. On
signals whose loudness changes slowly it differs from ffmpeg's by far more than 0.1 LU:

| Signal, 1 channel unless said | ffmpeg | Crate, 1 s steps | Steps of 100 ms, as below |
|---|---|---|---|
| 440 Hz at 0.5, swelling 0.1 to 1 over 20 s, 60 s at 44.1 kHz | 16.98 | 15.05 | 16.98 |
| 440 Hz swelling over 10 s with 5 kHz under it, and 660 Hz, stereo, 30 s at 96 kHz | 1.70 | 1.59 | 1.70 |
| Pink noise at 0.3, 30 s at 44.1 kHz | 0.07 | 0.07 | 0.07 |
| 220 Hz under two slow swells, 90 s at 48 kHz | 9.91 | 9.80 | 9.91 |
| 300 Hz decaying over 7 s and starting again, 45 s at 48 kHz | 9.70 | 11.58 | 9.70 |

EBU Tech 3342 (2023) asks for the short-term loudness at least ten times a second. Taken every
100 ms instead, from the first full 3 s window on, the values matched ffmpeg's own short-term
values (its per-frame `S`, with frames of 100 ms), but the range still differed by up to 0.3 LU
until two more rules were added, each found by testing a guess against these signals:

- **Values are kept to 0.01 LU, rounded down.** Every low and high end ffmpeg reports lies
  0 to 0.01 LU below one of its short-term values, and every range it reports is a whole number
  of hundredths.
- **The percentile of n values is the one at rank ⌈p × (n − 1)⌉ − 1, from 0.** Tech 3342's
  reference code takes the nearest rank, one higher whenever p × (n − 1) is a whole number. A
  tone at −30 dBFS for 5 s then at −20 dBFS for 35 s to 39 s shows it exactly: the short-term
  loudness rises through known values for 3 s after the step, and ffmpeg's low end lands on the
  value one rank below the nearest each time.

The gates are Tech 3342's: values at or below −70 LUFS are dropped, then those more than 20 LU
below the power mean of the rest; no signal here had values near either gate, so whether a value
exactly on one is kept wasn't seen. With all three rules, the last column above equals ffmpeg's
in all five signals, and so does every Tech 3342 test signal (1 to 4).

## Integrated loudness

ffmpeg's integrated loudness came out 0.005 to 0.008 LU below the crate's on every signal (for
example −23.000 against −22.993 for Tech 3341's first test, −22.596 against −22.590 for Tech
3342's first): consistent with its 400 ms blocks being kept in bins of 0.01 LU too, rounded down.
Well inside 0.1 LU, so `pieria-loudness` keeps the crate's exact values.

## True peak

The crate and ffmpeg oversample with different filters, and read differently where a signal
starts with a jump, which a band-limited signal can't have: a 12 kHz sine at 0.5 of full scale
starting at 45° (its first sample 0.35) read −5.42 dBTP in ffmpeg and −5.92 in the crate, where
the sine's own peak is −6.02. With the 10 ms fade in and out that Tech 3341's true-peak tests
ask for, both read within 0.04 dB of the sine's own peak on its tests 15 to 19: −6.02 dBTP, and
+2.98 for test 19's amplitude of 1.41 (ffmpeg exactly, the crate 0.03 dB under).

On content with energy up to the top of the band the two part further. Five minutes of stereo
tones with white noise under them, at 44.1 kHz, read −5.83 dBTP in ffmpeg and −5.97 in the
crate; twenty minutes of the same in 5.1 AC-3 at 48 kHz, −5.35 and −5.53. Reconstructed by
FFT, oversampled 16 times, the 44.1 kHz file's true peak is −5.55 dBTP: both meters read under
it, the crate more, as its interpolation filter (BS.1770's 48-tap example) falls off near the
top of the band. At 96 kHz the two agree within 0.01 dB.
