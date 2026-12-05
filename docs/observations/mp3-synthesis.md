# MP3's synthesis, measured from two decoders

`src/tables/measure_synthesis.py` measures the filter banks from ffmpeg 9.0.2's MP3 decoder
(`-c:a mp3float`) and Apple's AudioToolbox (`-c:a mp3_at`), black boxes, and writes
`src/tables/synthesis.rs`; it gives the same file on every run. Crafted MPEG-1 granules hold a
single value of 1 on one line (table 1's codes, `mp3-huffman.md`), gain 200, alone in the
stream. The forms below are general signal processing (an inverse MDCT and a cosine-modulated
filter bank); their windows, coefficients and phases are measured.

## The form

A line m of subband s (line 18s + m of a long block) gives subband samples x(t) = w(t) cos(pi/72
(2t + 19)(2m + 1)), t from 0 to 35, the first 18 in its granule's 18 slots and the rest added
to the next granule's; odd subbands' odd slots are negated; and each slot's 32 subband samples
give 32 output samples through y(32t + j) = sum over i of h(j + 32i) sum over s of x_s(t - i)
cos(pi/32 (s + 1/2)(j + 32i + 16)), with a 512-tap window h.

The output is bilinear in w and h. Alternating least squares, from w = 1, over the 74 lines no
alias reduction touches (subband 0's lines 0 to 9, lines 8 and 9 of subbands 1 to 30, subband
31's lines 8 to 17) fits ffmpeg's output to within 2.7e-7 (peaks near 0.18). The same with the
cosine's phase 0, 8, 24 or 32 instead of 16, or without the negation, leaves 0.18 to 0.19.
Taps where (n + 16) is an odd multiple of 32 meet a zero cosine in every subband, so nothing
measures them; they are 0.

## Results

- The overall scale is shared between h and the gain's zero point, which no output can
  separate. With the zero point at 210 (value q at gain g comes out as q^(4/3) 2^((g - 210)/4),
  `mp3-scale.md`), every entry of h times 2^16 lands within 0.020 of an integer: `SYNTHESIS_WINDOW`
  holds those integers. The same fit to AudioToolbox's 16-bit output lands within 1.3e-4 of
  ffmpeg's h, and its w within 1.5e-5.
- w is within 1.5e-7 of sin(pi (t + 1/2) / 36).
- Start blocks (type 1) are within 2.2e-7 of the long window's first 18, then 1 six times, then
  sin(pi (t + 1/2) / 12) for t from 6 to 11, then 0 six times; stop blocks (type 3), within
  2.3e-7, the same reversed.
- Short blocks: each subband's three windows w of 6 lines give x(6 + 6w + t) = sin(pi (t + 1/2) /
  12) cos(pi/24 (2t + 7)(2m + 1)), t from 0 to 11, the window within 8.4e-8 of that sine. The
  576 lines go band by band, each band's three windows in turn, each window's lines in
  frequency order (frequency 6s + m); reading where each of the 576 lines lands gives the band
  widths at 44.1 kHz, and `mp3-scale.md` the rest. No alias reduction.
- Mixed blocks: subbands 0 and 1 are long blocks with the long window and alias reduction
  between them only; the rest are short, the same lines as a short block's from line 36 on.
- Alias reduction: before the transform, lines 18i - 1 - j and 18i + j (j below 8, at each
  subband edge i) become a cs - b ca and b cs + a ca, with cs = 1 / sqrt(1 + c^2) and ca = c cs.
  Fitting each of the 496 lines it touches as itself and its partner, every one of the 62
  measurements of each c from ffmpeg lands within 1.4e-7 of a four-decimal number: -0.6,
  -0.535, -0.33, -0.185, -0.095, -0.041, -0.0142 and -0.0037. AudioToolbox's land within 2.2e-5.
- With these, the model gives every one of the 576 lines of each block type within 3.9e-7 of
  ffmpeg's output and 0.73 steps of 2^-15 of AudioToolbox's at 44.1 kHz; lines 0, 9 and 100 at
  each of the other eight rates come out as close, so the synthesis doesn't change with the
  rate.

## Where the decoders differ

AudioToolbox windows the overlap into the next granule by that granule's block type: a start
block not followed by a short block decodes as a long block, a short block followed by a long
block loses its last two windows' overlap, a mixed block's long part followed by a stop block
takes another window, and consecutive mixed blocks with values in their short parts differ from
ffmpeg's by up to 2.4e-3 at a peak of 0.05. In the sequences encoders write (long, start, short,
stop) both agree. Pieria follows ffmpeg's rule, the block type alone deciding its window.
