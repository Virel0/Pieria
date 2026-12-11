Decision: Pieria scores decoded audio against its source, for tuning and checking its audio
encoders, with a noise-to-mask ratio (NMR) and a signal-to-noise ratio (SNR), in the
`pieria-quality` crate and the `pieria nmr` command, with no new dependency. These are the
measures the AAC encoder's constants were tuned with (`aac-encoder.md`); before this they ran
outside the repository, in 64-bit NumPy, and this is that measure ported, giving the same
numbers.

Input is raw interleaved 32-bit float samples, little-endian, at 40 kHz or more, any number of
channels. The copy may lag the reference by a delay in samples per channel, such as the 1024
priming samples a raw AAC stream's decoder leaves in; the samples compared are the reference's
from the start and the copy's from the delay on, as many as both hold. Refused before scoring: an
input of unknown length or ending in part of a sample, nothing left to compare after the delay,
no channel, a rate below 40 kHz (the last band starts at 20 kHz). A sample that isn't a finite
number is refused where it is found, naming its input.

- **SNR:** the reference's energy over the energy of the copy less the reference, over every
  sample compared, in dB (the difference's energy taken as at least 1e-30).
- **Frames:** 512 samples under a symmetric Hann window (0.5 − 0.5·cos(2πn/511)), every 256
  samples while a whole frame and at least one more sample remain, each channel on its own; a
  512-point FFT, keeping bins 0 to 256, bin k at k·rate/512 Hz. A frame whose reference energy
  (the sum of its bins) is below 1e-7 per sample is silent and not counted.
- **Bands:** 26, starting at 0, 100, 200, 300, 400, 510, 630, 770, 920, 1080, 1270, 1480, 1720,
  2000, 2320, 2700, 3150, 3700, 4400, 5300, 6400, 7700, 9500, 12000, 15500 and 20000 Hz, the last
  up to half the rate plus 1 Hz. A bin on an edge belongs to the band starting there.
- **Mask:** each band's reference energy spread to every band, 25 dB less per band upward and 15
  dB less per band downward, summed and lowered 12 dB; but at least the threshold in quiet,
  Terhardt's formula 3.64·f^−0.8 − 6.5·e^(−0.6·(f − 3.3)²) + 0.001·f^4 dB SPL (f in kHz, from
  0.02 to 20) at the band's quietest bin, with the energy of a full-scale 1 kHz sine taken as
  96 dB SPL. A band with no bin (200 to 300 Hz at 96 kHz) has a floor of 200 dB and no noise.
- **NMR:** a frame's is 10·log10 of the mean over the 26 bands of the copy's error energy over
  the mask; the score is the mean of the frames' values in dB. Also reported: the percentage of
  frames above 0 dB, how many frames were counted, and each band's mean ratio in dB. An exact
  frame scores −∞, which makes the mean −∞; with no frame counted, the NMR, the percentage and
  the bands aren't numbers (JSON `null`).

The FFT is the one `pieria-vorbis` already has (as AAC's SBR uses it), in 32-bit floats; the
window, the band sums, the masks and all the means are in 64-bit floats. Against the 64-bit NumPy
measure on 225 decoded signals, the NMR differed by 0.000002 dB at most, the SNR by 2e-12 dB,
each band's mean ratio by 0.0005 dB and the percentage by 1e-13, and the frame counts not at
all. The 225
were twelve 8-second stereo signals at 44.1 kHz and two more (an organ and a choir), each at 64,
96, 128, 192 and 256 kbit/s from Pieria's AAC encoder, ffmpeg's and AudioToolbox, all decoded by
ffmpeg; twelve 1.5-second signals at 48 and 96 kHz in 1, 2 and 6 channels from Pieria's encoder;
and three of ffmpeg's encodings with its temporal noise shaping off, which give the table in
`aac-encoding.md` again to the hundredth. A test compares two small files with the NumPy
measure's numbers to within 0.001 dB.

Work is split in blocks of 16,384 samples per channel; with more than one thread each worker
takes whole blocks, reading them itself, and their sums are added in order, so every thread count
gives the same numbers, bit for bit. On 2 minutes of stereo at 44.1 kHz, one thread took 0.18 s
and four 0.05 s, with 3 and 7 MB at peak; the NumPy measure took 0.83 s and 355 MB.

Why: Decided 2026-12-10 (owner): "AAC measurement scripts stay off-repo (no numpy); NMR/SNR to be
ported into pieria-quality later." The encoders' quality work needs a measure anyone can run from
the repository, in CI as well, without Python or a new dependency, and it must give the numbers
the AAC decisions quote, so the port keeps the measure exactly rather than improving it: the
spreading, offsets and threshold are the ones the AAC encoder was tuned against. A 32-bit FFT
moves no reported value by as much as the 0.01 dB the comparison allows, and reusing the
workspace's FFT keeps one FFT. Rates below 40 kHz are refused rather than given bands of their
own, since the measure has no numbers there to agree with.

Date: 2026-12-11
