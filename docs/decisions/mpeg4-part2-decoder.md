Decision: Pieria decodes MPEG-4 Part 2 video, that of DivX and Xvid files, on the processor in its own
crate, `pieria-mpeg4`. ISO sells the format's only definition, so it is written from observation, as
`mp3-and-aac-sources.md` decided for MP3 and AAC, and from the free ITU-T H.263 where the two formats
are the same. `docs/observations/mpeg4-part2.md` says what was seen and how it was checked. Never used:
ISO's text or anyone's transcription of it, and the source of FFmpeg, Xvid or any other decoder.

It decodes Simple and Advanced Simple Profile at every size: I-, P-, B- and S-pictures, one, two or four
vectors a macroblock, half and quarter samples, both ways of scaling, sent matrices, interlaced pictures,
packets, partitions, and global motion of up to three points. It refuses the rest of the format as
unsupported (the observations list it).

One rule of `mp3-and-aac-sources.md` can't be kept here. Two independent decoders have to agree there;
for B-pictures, quarter samples, matrices, interlaced pictures and global motion, only ffmpeg's was at
hand. In its place, two independent encoders do: what Xvid and ffmpeg write decodes the way each
encoder rebuilt it, or the pictures would drift apart one after another.

Frames come out in display order: a B-frame as soon as it is decoded, a reference frame when the next one
is. A picture predicted from one the stream doesn't hold is passed over and counted, as is one without
data, which leaves the frame before it on show. Damage ends its packet; the macroblocks no packet holds
are the reference frame's at their place, and the counts come out with the frames.

**What it shares.** The bit reader, the code tables, the exact inverse DCT and the half-sample
predictions are `pieria-mpeg2`'s, which offers them in a `parts` module; the quarter-sample filter sits
beside them there, as `simd.md` wants one vector module for them. The planes that one thread writes while
others read them are `pieria-h264`'s idea (`h264-shared-planes.md`) in a crate of its own,
`pieria-planes`, for the other decoders to move to.

**Threads.** Each worker decodes a picture, waiting for the rows its vectors reach in the pictures it is
predicted from (`threads.md`, as H.264 does). Every number of threads gives the same frames and counts.

**Encoders' mistakes.** Early DivX, Xvid and ffmpeg builds wrote streams that break the format in small
ways, and ffmpeg tells them by the name in the user data. Pieria doesn't yet: no such file was at hand to
check against.

Why: DivX and Xvid in AVI are among the oldest files a video library holds, and few of today's devices
play them, so they need decoding to be converted. Decoding is on the processor because current GPUs have
dropped the format, and its pictures are small enough for a processor. Speed and memory are in
`docs/benchmarks/2026-12-28-mpeg4-part2.md` and, since the changes below, in
`docs/benchmarks/2026-12-29-mpeg4-part2-low-power.md`.

**Whole macroblocks.** Decided 2026-12-29: on x86-64 a macroblock whose vectors stay inside the picture is
predicted, luma and chroma, and its residual added, in one call of `pieria-mpeg2`'s `parts`, with a twin
that makes it block by block. Frames of 2^20 luma samples or more are made eight macroblocks at a time in
a buffer and stored past the caches (`simd.md`). Why: on a low-power processor the calls between the steps
cost more than the steps, and an HD frame is larger than its caches. Every sample stays as it was.

Date: 2026-12-28
