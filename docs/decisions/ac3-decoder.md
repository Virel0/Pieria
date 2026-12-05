Decision: Pieria decodes AC-3 with its own code, written from ETSI TS 102 366 v1.4.1, in
`pieria-ac3`. It takes every frame with a bit stream identification of 8 or less, annex D's
alternate header syntax included: every audio coding mode, dual mono and the LFE channel,
coupling with phase flags, rematrixing, all three exponent strategies and reuse, the parametric
bit allocation with delta bit allocation, every quantizer, grouped mantissas, and both transform
lengths. E-AC-3 frames (11 to 16) are refused as unsupported; other values are reserved.

A frame decodes to 1536 samples per channel as a planar `f32` `FloatBlock`, full scale at 1, in
the stream's channel order (table 4.3, then LFE), with the layout and `dialnorm` beside it.
Dialogue normalisation isn't applied: 6.6 leaves it to the host's volume. Dynamic range control
(`dynrng`) is applied by default, as 6.7.2.1 requires and ffmpeg's decoder does; the host can
scale it from 0 (off) up, the gains scaled in decibels, boosts by the whole factor and cuts by
at most their full size, as ffmpeg does (`docs/observations/ac3-decoding.md`). Heavy
compression (`compr`) replaces it in the frames that carry it when the host asks.

Zero-bit mantissas of channels whose `dithflag` is set get dither: uniform noise from −0.707 to
0.707 (6.3.4's optimum) scaled by their exponents, from a 32-bit linear congruential generator
started afresh in each frame from the frame's two CRC words. The specification names no
generator, so no decoder's noise matches another's; this one makes a frame decode to the same
samples every time, wherever decoding starts. The host can turn dither off. The LFE channel has
no `dithflag` and gets none.

Both CRCs are checked before anything else is read. A frame whose CRCs don't match, or that
breaks the rules of 6.10.2 (a block 0 that reuses what it can't have, coupling with fewer than
two channels, a bandwidth code past 60, a group or mantissa code past its quantizer, delta bit
allocation past the last band, unpacking past the frame's end), is an error the caller can skip
to the next frame. Everything a frame holds is bounded by the format: a frame is at most 3840
bytes and every array has a fixed size, so no allocation depends on the input.

Why: Melete's audio jobs (loudness, analysis, intro and credit detection) need films' AC-3
decoded, and the specification is free and AC-3's patents have expired. Floats in the planar
form of `docs/decisions/pcm-output.md` are what the transform produces and what analysis takes.
Applying `dynrng` by default follows the specification and matches ffmpeg, so jobs moved from
ffmpeg measure the same audio; a loudness job that wants the full range sets it to 0. A
deterministic dither keeps decoded audio repeatable, which tests and caches rely on; reseeding
per frame keeps it so after a seek. Checking CRCs costs little (frames are small) and keeps a
damaged frame from turning into loud garbage, where ffmpeg's decoder decodes it unless told
to check. Against ffmpeg, decoding the same stream with dither off on both sides gives the same
audio within 1.4e-5 at unity gain (an SNR of 99.9 dB or more): ffmpeg holds each coefficient on a
grid of 2^−23 before its transform, which this decoder doesn't.

Date: 2026-12-05
