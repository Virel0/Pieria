Decision: MPEG-2's inverse DCT in Pieria gives Annex A's saturated mathematical integer-number
IDCT itself, not one of the approximations Annex A allows: the real-number transform, rounded to
the nearest integer with halves away from zero, saturated to [-256, 255]. It computes the
separable transform in single precision, with a bound on its error: each of the at most 17
roundings between a coefficient and a sample is within 2^-24 of its value, and no product of two
basis values exceeds 0.2405, so a sample is within `17 × 2^-24 × 0.2405` (under 3 × 10^-7) times
the block's sum of coefficient magnitudes of the real value. A sample that near a half or nearer
is computed again exactly. Each basis product is a rational combination of `1` and `cos(jπ/16)`
for j = 1 to 7, which are linearly independent over the rationals, so a sample is
`(n_0 + Σ n_j cos(jπ/16)) / 32` with integers `n_j`: a rational sample (all `n_j` but `n_0`
zero) is rounded in integers, exact halves included, which quantised coefficients make often.
An irrational one lies at least 2^-154 from any half: 64 times its distance is a nonzero
algebraic integer whose 8 conjugates are each under 2^22, so its norm, at least 1, bounds it. The
sum is then taken with the cosines to 192 bits, within 2^-169, which settles the side. Where a
block's coefficients are all in its top row, all in its left column, or only at (0, 0) and
(7, 7), it takes fewer steps.

Fused multiply-add is left out: on aarch64, fusing each product with its sum made 1080i decode
10 % faster on one thread (and 576i 9 %) without changing a sample, as fusing narrows the error
the bound allows for, but `simd.md` allows fused multiply-add for Vorbis and Opus only. It can
return with the owner's agreement.

The tests check it against a double-precision reference: IEEE 1180's procedure (10,000 blocks
in each of its three ranges and both signs, with a small generator of the test's own rather than
the standard's), Annex A's set of 4,096 DC blocks, 20,000 random blocks across the coefficient
range, the shorter paths, and exact halves, every sample equal to the reference; the exact
computation against double precision on 2,000 random blocks, its integer form of every basis
product against the cosines, and a sample 2.8 × 10^-13 below a half, which double precision
can't place.

ffmpeg's MPEG-2 decoder uses an integer approximation by default, so its output differs from
Pieria's by ±1 in some samples, and P- and B-frames carry those differences on. With
`-idct faani`, its floating-point transform, the two agree on most streams frame for frame;
`docs/benchmarks/2026-12-10-mpeg2-decode.md` gives the measured differences, and the tests
compare with that transform's output.

Why: Annex A defines the exact transform and allows approximations within IEEE 1180's bounds;
taking the exact one leaves no choice of approximation to document or drift from encoder to
encoder, and keeps the output the same on every processor. Single precision with a computed bound
costs a fraction of double precision, and the samples computed exactly are few.

Date: 2026-12-10
