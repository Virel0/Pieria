Decision: MPEG-2's inverse DCT in Pieria gives Annex A's saturated mathematical integer-number
IDCT itself, not one of the approximations Annex A allows: the real-number transform, rounded to
the nearest integer with halves away from zero, saturated to [-256, 255]. It computes the
transform in single precision, with a bound on its error: each of the at most 17 roundings between
a coefficient and a sample is within 2^-24 of its value, and no product of two basis values
exceeds 0.2405, so a sample is within `17 × 2^-24 × 0.2405` (under 3 × 10^-7) times the block's
sum of coefficient magnitudes of the real value. A sample that near a half or nearer is computed
again exactly. Each basis product is a rational combination of `1` and `cos(jπ/16)` for j = 1
to 7, which are linearly independent over the rationals, so a sample is
`(n_0 + Σ n_j cos(jπ/16)) / 32` with integers `n_j`: a rational sample (all `n_j` but `n_0`
zero) is rounded in integers, exact halves included, which quantised coefficients make often.
An irrational one lies at least 2^-154 from any half: 64 times its distance is a nonzero
algebraic integer whose 8 conjugates are each under 2^22, so its norm, at least 1, bounds it. The
sum is then taken with the cosines to 192 bits, within 2^-169, which settles the side.

A block takes one of three ways, each within the 17 roundings:

- **Its DC term and (7, 7) alone,** as mismatch control so often leaves one: `F[0][0] / 8` plus
  `F[7][7]` times that coefficient's basis (5 roundings).
- **At most 8 coefficients,** as about 9 in 10 blocks of a broadcast stream have: each sample
  the sum, in the order the coefficients were read, of each coefficient times its basis value
  `K[u][x] K[v][y]`, worked out once in single precision (at most 11 roundings).
- **Any other block,** rows first, then columns, each pass an 8-point transform split by the
  basis's symmetry, `K[u][7 - x] = (-1)^u K[u][x]`: the even and odd terms are summed once for x
  and 7 - x, added for one and subtracted for the other, and the second pass splits its even
  terms again the same way. Rows of zeros are passed over (at most 12 roundings).

A sum is rounded to the nearest integer with halves to even, by adding 1.5 × 2^23 and taking it
away, which for sums under 2^22 leaves the integer exactly, or by the processor's own rounding
instruction to the same integer; which way a half goes doesn't matter, as a sum within the margin
of a half is computed again exactly. On x86-64 with SSE4.1 and on aarch64 the three ways run with
vector instructions, four sums to a register, each sum taking its twin's operations in its twin's
order, so the same bits (`simd.md`); the samples are added to the prediction in the same step.
Where a sum lies that near a half, the block is transformed again by the scalar code, which also
has shorter ways for blocks with coefficients only in the top row or the left column, and the
samples near a half computed exactly. The transform the decoder used before these ways, which summed each row's and column's products
in order, is kept beside them for the tests and the `mpeg2_twins` fuzz target to check every
way against.

Fused multiply-add is left out: on aarch64, fusing each product with its sum made 1080i decode
10 % faster on one thread (and 576i 9 %) without changing a sample, as fusing narrows the error
the bound allows for, but `simd.md` allows fused multiply-add for Vorbis and Opus only. Decided
2026-12-10 (owner): it stays out (`release-profile.md`). (Measured with the transform as it was
first written.)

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

The tests also check the three ways, with and without vector instructions, against the transform
they replaced on 30,000 random blocks, every DC term with and without a (7, 7) coefficient,
exact halves, near halves and saturated sums, the samples added to random predictions.

Why: Annex A defines the exact transform and allows approximations within IEEE 1180's bounds;
taking the exact one leaves no choice of approximation to document or drift from encoder to
encoder, and keeps the output the same on every processor. Single precision with a computed bound
costs a fraction of double precision, and the samples computed exactly are few.

Date: 2026-12-10
