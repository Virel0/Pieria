# SBR's filter banks, as observed

SBR works on the core's output split into complex subbands: an analysis bank of 32 subbands at
the core's rate, one slot per 32 core samples, and a synthesis bank of 64 at twice the rate that
joins the core's subbands below SBR's range with those SBR makes above it. SBR is defined only
by the paid ISO/IEC 14496-3, which wasn't read, nor any transcription of it or any decoder's
source. The form, complex modulated filter banks, is general signal processing; the window and
offsets below are what the measurements left standing. The decoders are the ones `aac-sbr.md`
used: ffmpeg 9.0.2's own (`-c:a aac`) and Apple's AudioToolbox through `afconvert`.

`crates/pieria-aac/src/tables/sbr_qmf_measure.py` makes the frames, decodes them, does every
step below and writes `sbr_qmf.rs`, and the test files `sbr-qmf-core.aac` and
`sbr-qmf-ffmpeg.f32`. It uses Python's standard library only.

## The low band alone

Below SBR's range the output is the core, through both banks. The high band is in the way, but
it scales with the envelopes and the core part doesn't: two decodes of the same frames whose
envelopes all differ by 5 steps of 3 dB give outputs y_a and y_b with high bands c apart,
c = 2^(5/2), so (c y_a - y_b) / (c - 1) is the low band alone. The same stream decodes the same
twice in each decoder, SBR's noise included, so nothing else changes between them.

Four 24000 Hz headers put SBR's range from subband 11, 16, 24 and 31
(`aac-sbr-bands.md`). In each, AudioToolbox's low band matched ffmpeg's to within 4.2e-9 of a
peak near 0.003, shifted 962 samples earlier. The rest of the work uses ffmpeg's.

## From core to low band

Each output sample y(64 l + j), j the phase within slot l, came out as a fixed combination of
the core's samples x, the same for every slot: y(64 l + j) is the sum over t of K_j(t)
x(32 l + 48 - t). Least squares over 52 frames found each K_j to within 1.5e-9. K_j is nonzero
for t from about 237 to 789.

## The form

A complex modulated pair of banks, analysis window a(n) and synthesis window s(m), passing the
subbands k below the start of SBR's range, k0, gives K_j(t) = D(u) P_j(t):

- D(u) is the sum over k < k0 of cos(pi (k + 1/2) u / 64), with u = 2 t + j + 94;
- P_j(t) is the sum over d of a(t - c - 32 d) s(64 d + j), the windows' products, the same for
  every k0.

The four ranges' kernels fit this with one P to within 2e-7: the form holds, and the only
offset the low band can show is the sum of the two banks'. D vanishes for every k0 at u = 64
mod 128, so P can't be read there.

For each phase j and each rho below 32, P_j(c + 32 q + rho) over q is the convolution of a's
taps rho, rho + 32, ... with s's taps j, j + 64, ...: one polynomial product per pair. Every
pair of rho's shares j's factor, which makes a linear system for a; its smallest eigenvector is
a, and each j's taps of s follow by least squares. With c from 206 to 214, the products came
back to within 1.6e-7 at c = 210 and 1.7e-7 at 209, and to 1.4e-4 or worse elsewhere.

## One window

The factors showed two things, to within 0.2% of the window's peak: s is symmetric,
s(m) = s(640 - m), and a(n) = -s(2 n + 2). Refitting with that as the form, 321 values in all,
gave the products to within 1.6e-7, as well as two free windows did, and each range's kernels to
within 2e-7. The window's squares sum to 1.99999992, its peak is s(320) = 0.1509, and s(0) is under 1e-7.

## The phases

The low band fixes only 2 alpha + beta, alpha being how far subband k's analysis taps turn
(pi (k + 1/2) (n + alpha) / 32) and beta the synthesis taps' (pi (k + 1/2) (m + beta) / 64).
SBR's copies of the core into its range split them: a copy from subband ks to kt turns by
-pi (kt - ks) alpha / 32 against the low band's form. So the script decodes a core that
repeats every frame, one envelope a frame, the least noise ffmpeg takes (floor 30) and no
inverse filtering, where each subband's gain stays the same frame to frame. The high band then
fits copies of single subbands, each with one complex gain, to within 1.6e-6 of a peak of 0.01:
subbands 16 to 29 from 2 to 15 and 30 to 40 from 4 to 14, every gain 4.000 in size, turned by
-0.3281 pi for a shift of 14 and -0.6094 pi for 26. Both give alpha = 0.75 exactly, so
beta = 0.5.

The banks in `pieria_aac::sbr::qmf`:

- **Analysis:** X_k(l) = sum over n < 320 of a(n) x(32 l - 162 - n) e^(i pi (k + 1/2)
  (n + 0.75) / 32), for k < 32.
- **Synthesis:** y(64 l + j) = the real part of the sum over d < 10 and k < 64 of
  X_k(l - d) s(64 d + j) e^(i pi (k + 1/2) (64 d + j + 0.5) / 64).

Through both, with all 32 of the core's subbands passed, the core decoded by `pieria-aac`
comes out as ffmpeg's output for frames without SBR data after one with: within 9.3e-10 of a
peak of 0.0025 over two frames (`sbr/qmf/tests.rs`).

## What sbr_qmf_measure.py printed

It took a few minutes.

    range from subband 11 : AudioToolbox's low band 962 samples earlier, largest difference from ffmpeg's 3.4e-09 of a peak 0.0017
    range from subband 16 : AudioToolbox's low band 962 samples earlier, largest difference from ffmpeg's 3.9e-09 of a peak 0.0021
    range from subband 24 : AudioToolbox's low band 962 samples earlier, largest difference from ffmpeg's 4.2e-09 of a peak 0.0027
    range from subband 31 : AudioToolbox's low band 962 samples earlier, largest difference from ffmpeg's 2.7e-09 of a peak 0.003
    kernels: largest misfit 1.5e-09
    factoring with delay 206 : largest misfit 0.00016
    factoring with delay 207 : largest misfit 0.00022
    factoring with delay 208 : largest misfit 0.00037
    factoring with delay 209 : largest misfit 1.7e-07
    factoring with delay 210 : largest misfit 1.6e-07
    factoring with delay 211 : largest misfit 0.0002
    factoring with delay 212 : largest misfit 0.00019
    factoring with delay 213 : largest misfit 0.00017
    factoring with delay 214 : largest misfit 0.00014
    analysis window = -1.00000 s(2n + 2), within 0.0019; s mirrored about 320 within 0.0018
    one mirrored window, the analysis window from it: largest misfit 1.6e-07
    range from subband 11 : kernels predicted within 9.1e-08
    range from subband 16 : kernels predicted within 1.2e-07
    range from subband 24 : kernels predicted within 1.6e-07
    range from subband 31 : kernels predicted within 2e-07
    window sum of squares 1.999999916
      subband 16 copied from 2, gain 4.0002, turned -0.3281 pi
      subband 17 copied from 3, gain 4.0000, turned -0.3281 pi
      subband 18 copied from 4, gain 4.0000, turned -0.3281 pi
      subband 19 copied from 5, gain 3.9999, turned -0.3281 pi
      subband 20 copied from 6, gain 4.0001, turned -0.3281 pi
      subband 21 copied from 7, gain 4.0003, turned -0.3281 pi
      subband 22 copied from 8, gain 4.0001, turned -0.3281 pi
      subband 23 copied from 9, gain 3.9998, turned -0.3281 pi
      subband 24 copied from 10, gain 4.0002, turned -0.3281 pi
      subband 25 copied from 11, gain 4.0001, turned -0.3281 pi
      subband 26 copied from 12, gain 4.0000, turned -0.3281 pi
      subband 27 copied from 13, gain 3.9999, turned -0.3281 pi
      subband 28 copied from 14, gain 4.0002, turned -0.3281 pi
      subband 29 copied from 15, gain 4.0000, turned -0.3281 pi
      subband 30 copied from 4, gain 4.0002, turned -0.6094 pi
      subband 31 copied from 5, gain 4.0000, turned -0.6094 pi
      subband 32 copied from 6, gain 4.0001, turned -0.6094 pi
      subband 33 copied from 7, gain 4.0000, turned -0.6094 pi
      subband 34 copied from 8, gain 4.0000, turned -0.6094 pi
      subband 35 copied from 9, gain 3.9999, turned -0.6094 pi
      subband 36 copied from 10, gain 4.0000, turned -0.6094 pi
      subband 37 copied from 11, gain 3.9999, turned -0.6094 pi
      subband 38 copied from 12, gain 4.0000, turned -0.6094 pi
      subband 39 copied from 13, gain 4.0001, turned -0.6094 pi
      subband 40 copied from 14, gain 4.0000, turned -0.6094 pi
    high band from copies: largest misfit 1.6e-06 of a peak 0.01
    analysis offset from each copy: 0.7500 to 0.7500
    analysis offset 0.75, synthesis offset 0.50
