Decision: MPEG-2's inverse DCT in Pieria gives Annex A's saturated mathematical integer-number
IDCT itself, not one of the approximations Annex A allows: the real-number transform, rounded to
the nearest integer with halves away from zero, saturated to [-256, 255]. It computes the
separable transform in single precision, with a bound on its error: each of the at most 17
roundings between a coefficient and a sample is within 2^-24 of its value, and no product of two
basis values exceeds 0.2405, so a sample is within `17 × 2^-24 × 0.2405` (under 3 × 10^-7) times
the block's sum of coefficient magnitudes of the real value. A sample that near a half or nearer
is computed again in double precision, where a sum within 10^-10 of a half is taken as the half
it is: quantised coefficients make exact halves often, since the basis values of rows and
columns 0 and 4 multiply to ±1/8. Where a block's coefficients are all in its top row, all in its
left column, or only at (0, 0) and (7, 7), it takes fewer steps. On aarch64, whose processors all
have fused multiply-add, each product and sum is one rounding instead of two; that only narrows
the error, and as every sample near enough a half to round differently is recomputed, the samples
are the same on every processor.

The tests check it against a double-precision reference: IEEE 1180's procedure (10,000 blocks
in each of its three ranges and both signs, with a small generator of the test's own rather than
the standard's), Annex A's set of 4,096 DC blocks, 20,000 random blocks across the coefficient
range, the shorter paths, and exact halves, every sample equal to the reference.

ffmpeg's MPEG-2 decoder uses an integer approximation by default, so its output differs from
Pieria's by ±1 in some samples, and P- and B-frames carry those differences on. With
`-idct faani`, its floating-point transform, the two agree on most streams frame for frame;
`docs/benchmarks/2026-12-10-mpeg2-decode.md` gives the measured differences, and the tests
compare with that transform's output.

Why: Annex A defines the exact transform and allows approximations within IEEE 1180's bounds;
taking the exact one leaves no choice of approximation to document or drift from encoder to
encoder, and keeps the output the same on every processor. Single precision with a computed bound
costs a fraction of double precision, and the recomputed samples are few.

Date: 2026-12-10
