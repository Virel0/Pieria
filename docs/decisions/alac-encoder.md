Decision: Pieria encodes ALAC with its own encoder in `pieria-alac`, which writes only forms
`docs/observations/alac-*.md` saw both ffmpeg's and Apple's decoders read alike. It takes planar
`i32` blocks of any length at 16, 20, 24 or 32 bits, 1 to 8 channels in the order Apple's cookie
description gives for their count, any sample rate, refusing a block whose shape differs from the
settings' or whose samples lie outside its bit depth, and gathers them into frames of 4,096
samples, as both encoders observed write them (any length from 1 to 4,096 can be asked for;
Apple's decoder takes no more). Each frame goes to the caller as it's made, for one MP4 sample or
Matroska block each; `Config::cookie` gives the setup Matroska and CAF carry and `Config::atom`
the body of MP4's `alac` box: the coder's settings 40, 10 and 14, a maximum run of 255 and no
channel layout, as Apple's encoder writes them, and from `finish` the largest frame and the
average bit rate.

A frame holds the elements the description gives for its channel count: one channel or a pair,
tagged 0 or 1 and numbered up from 0 among their tag, the last frame of a stream giving its own
length. 24-bit audio keeps its low byte apart from prediction and 32-bit its low two, as both
encoders do. A pair is mixed with shift 2 and the weight from 0 (unmixed) to 4 whose two channels'
second differences add up least. Each channel's predictor starts from linear prediction of its
first differences: the differences through a Hann window, their autocorrelation, the
Levinson-Durbin recursion; the predictor of order `n` that guesses a difference from the `n`
before it with coefficients `a` is ALAC's of order `n` with `c[0] = 1 + a[0]` and `c[j] = a[j] -
a[j - 1]`. The coefficients are rounded at the largest shift up to 15 that keeps every one within
16 bits, each rounding error carried into the next. Orders 2, 4 and 8 are run through the
decoder's own adaptation, and the one whose folded residuals' bit lengths, plus 16 bits a
coefficient, add up least is kept; mode 0 and history factor 4 always. Where the element coded
that way takes more bits than its samples whole, it is escaped instead, with no low bytes but for
a 32-bit pair, which takes two (ffmpeg's decoder refuses the pair without them, and Apple's
misreads single channels with them).

With more than one thread (`pieria_core::Threads`), whole frames wait in a batch of 8 a thread,
and each thread encodes an equal run of them, started and joined within the call that filled the
batch (`threads.md`); the frames are the same, byte for byte, whatever the threads.

Why: Melete converts music to ALAC for Apple's players, and its transcodes take ALAC where a
device asks for lossless audio, so the engine needs an encoder of its own, and only what both
decoders read alike is safe to write. Every encode is checked against Pieria's decoder in tests
and fuzzing, and the forms above against ffmpeg 9.0.2's decoder and Apple's (`afconvert`): 256
encodes of 16, 20, 24 and 32 bits, 1 to 8 channels, tones, full-scale noise, silence, alternating
extremes, chirps and mixed stretches, at 8, 44.1 and 96 kHz, came back identical in both. On three
minutes of 16-bit stereo (a tone mix with pink noise, stereo pink noise, a chirp) the frames came
to 0.725 of the size of ffmpeg's encoder's and 0.848 of Apple's; on two minutes of 24-bit and one
of 16-bit 5.1, 0.975 and 0.946 of ffmpeg's, 0.989 and 0.952 of Apple's. Larger shifts than Apple's
9 gained the most, on the chirp nearly half: the coefficients are set, and step, more finely.
Of the order sets tried, 2, 4 and 8 made the smallest frames for their time; adding 6 saved 0.1 %
for a quarter more time, and order 16 made frames no smaller. Judging each order by its residuals'
bit lengths, rather than counting the coded bits exactly, chose as well within 0.02 % and cut a
fifth of the time. Batches of frames rather than single frames make starting threads cost little
beside the work.

Date: 2026-12-06
