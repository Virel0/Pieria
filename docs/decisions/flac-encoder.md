Decision: Pieria encodes FLAC with its own encoder in `pieria-flac`, written from RFC 9639. It
takes planar `i32` blocks of any length at 4 to 32 bits, 1 to 8 channels and 1 Hz to 1,048,575 Hz
(STREAMINFO's limits), refusing a block whose shape differs from the settings' or whose samples
lie outside its bit depth, and gathers them into frames of a fixed block size, 4096 by default as
Melete asks, or any size from 16 to 65535. Each frame goes to the caller as it's made, so a FLAC
file, a Matroska block and an MP4 sample all take the same frames; `codec_private` gives the
marker and STREAMINFO a container's track carries, and `file_header` a native file's start:
STREAMINFO, then a Vorbis comment block with the caller's tags (vendor `Pieria`) and a padding
block when asked. No seek table is written. `finish` gives the final STREAMINFO, for the caller
to write over the first at `STREAMINFO_AT`: both block sizes the block size, the smallest and
largest frame, the sample count (0, unknown, from 2^36 on) and the MD5 of the audio. Frame
headers carry the block size, sample rate and bit depth codes where RFC 9639 has one, and leave
the rest to STREAMINFO.

Each subframe is the smallest, by the bits its residual is worked out to take, of a constant, the
samples verbatim, and the fixed predictor of order 0 to 4 whose residuals' sizes add up least.
Low bits zero in every sample are taken off first (wasted bits). The residual is cut into up to
2^8 partitions, the order and each partition's Rice parameter (4 or 5 bits) chosen from the
partitions' sums of folded residuals, or a partition is escaped where plain numbers take fewer
bits. A stereo frame is coded as left and right, left and side, side and right, or mid and side,
whichever pair a quick fixed-predictor estimate finds smallest; 32-bit stereo is always left and
right, as its side channel would take 33 bits. Residuals are worked out exactly; a predictor
whose residual falls outside −2^31 to 2^31 (both excluded) isn't used. Every level stays within
RFC 9639's streamable subset: partition orders up to 8.

Levels 0 to 2, numbered as ffmpeg and libFLAC number their fixed-predictor levels, level 2 the
default, differ only in the highest partition order: 3, 4 and 5.

Why: Melete converts music to FLAC and Mneme's stereo conversions end in FLAC, so the engine
needs an encoder of its own; FLAC is free to write from its RFC, and Pieria's decoder checks
every encode bit for bit. Handing out frames rather than a file serves the native file and both
containers with one encoder. On three minutes of 16-bit stereo (a tone mix with pink noise, pink
noise, a chirp), Pieria's frames came out 0.94 to 0.99 of the size of ffmpeg 9.0.2's at the same
level, and the encode took 135 to 144 ms where ffmpeg took 181 to 220 ms, with 3.8 MiB of peak
memory to its 21.7 MiB. Estimating each partition's cost from its sum, with half of each
residual's low bits taken as their average, came within a fraction of a percent of the bits
written.

Date: 2026-12-05
