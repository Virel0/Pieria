Decision: Pieria decodes FLAC with its own code, written from RFC 9639, in `pieria-flac`. It
takes every subframe type, predictor order, residual coding (escaped partitions included),
stereo coding, block size and bit depth the RFC defines, and both blocking strategies. A frame
is checked as it's decoded: both CRCs must match, every decoded sample must lie within its
subframe's bit depth before it predicts the next, and stereo decoding must give samples within
the frame's. What the RFC forbids is refused as invalid (the sample rate code 15, a block size
of 65536, a coefficient precision of 16 bits, a negative prediction shift, residuals of 2^32 or
more when folded, wasted bits that leave none), what it reserves as unsupported. One case the RFC
forbids is taken: a first residual partition with no samples, as long as the predictor order,
since ffmpeg's encoder writes it and ffmpeg's and libFLAC's decoders take it
(`docs/observations/flac-partitions.md`).

Arithmetic can't overflow on any input: subframes are held as `i32`, or `i64` for the 33-bit
side channel of 32-bit audio; residuals are below 2^31; predictions are summed in `i64`, or in
`i32` when the coefficients' sizes added up times the largest sample of the subframe's depth
fit 32 bits. A frame's buffers are sized through `Limits::max_allocation`. All of a frame's
subframes are read before any is predicted, so two channels' predictions run side by side.
The frame CRC and the terms of each prediction five or more samples back use vector or
carry-less multiply instructions where the processor has them, giving the same numbers as the
scalar code (`simd.md`).

A FLAC file is read as the RFC lays it out: the `fLaC` marker, STREAMINFO first, then any other
metadata blocks, which are listed by type and place (padding aside) for the host to read, then
frames one after another. Bytes where a frame should start but doesn't are skipped up to the
next sync code whose frame decodes with both CRCs, and counted. A frame where one was due that
starts with a sync code but doesn't decode is an error, as is a frame whose channels, bit depth
or sample rate differ from STREAMINFO's: the RFC lets a decoder stop there, and a host writing
PCM couldn't follow the change. Decoding stops at STREAMINFO's sample count, when it gives one.
ID3v2 tags before the marker, which the RFC doesn't allow but some taggers write, are stepped
over, one after another, by the size in their headers (from the free ID3v2.3 and ID3v2.4
documents); a header out of shape is an error.
Checking the audio against STREAMINFO's MD5 (RFC 1321, implemented in the crate) is the
caller's choice, as it costs about as much as decoding. A file's frames may also be decoded on
several threads (`threads.md`): a reading thread finds where each frame ends without decoding it,
at the next frame header whose CRC-16 closes the bytes before it, and workers decode a few frames
each; the calling thread runs the same loop as on one thread, taking a worker's block where a
frame starts at the place the loop has reached and decoding anything else itself, so the output,
the bytes skipped and the errors are those of one thread.

FLAC in Ogg is read as RFC 9639, 10.1 maps it: the first FLAC stream's first packet gives
STREAMINFO, the metadata block packets after it are passed over up to the first packet that
starts with a frame's 0xFF, and each packet after is one frame, held to the same checks as a
native file's. On more than one thread (`threads.md`), worker threads decode the frames a
reading thread hands them, and the calling thread hands the blocks out in order, so errors and
the MD5 come out as on one thread.

Why: FLAC is free to implement from its RFC, and its MD5 lets every decoded file prove itself
bit for bit, so it's the first decoder of stage 2: Melete's music analysis, loudness and
conversion all start from decoded audio. Refusing what can't be right, rather than guessing,
keeps a damaged file from turning into wrong audio silently; the one exception matches what
both reference decoders do with files a common encoder writes. An ID3v2 tag says how long it
is, so stepping over one guesses nothing, and reads files that ffmpeg plays and taggers leave.

Date: 2026-12-05
