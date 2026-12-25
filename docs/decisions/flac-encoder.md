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
samples verbatim, the fixed predictor of order 0 to 4 whose residuals' sizes add up least, and a
linear predictor: the block through a Tukey window with a = 0.5, its autocorrelation, the
Levinson-Durbin recursion, the most promising orders by their prediction error, each order's
coefficients rounded to the level's precisions (each rounding error carried to the next
coefficient) with the largest shift up to 15 that holds them. Low bits zero in every sample are
taken off first (wasted bits). The residual is cut into up to 2^8 partitions, the order and each
partition's Rice parameter (4 or 5 bits) chosen from the partitions' sums of folded residuals,
or a partition is escaped where plain numbers take fewer bits. A stereo frame is coded as left
and right, left and side, side and right, or mid and side, whichever pair a quick fixed-predictor
estimate, or at level 8 a full encoding of all four, finds smallest; 32-bit stereo is always left
and right, as its side channel would take 33 bits. Residuals are worked out exactly, in 32-bit
sums where the coefficients' sizes times the peak sample fit, in two 32-bit sums of each
sample's low 12 bits and the rest where those fit, else in 64 bits; a predictor whose residual
falls outside −2^31 to 2^31 (both excluded) isn't used. Every level stays within RFC 9639's
streamable subset for sample rates up to 48 kHz: linear predictors up to order 12, partition
orders up to 8.

Levels 0 to 8, as ffmpeg and libFLAC number theirs, level 5 the default:

| Level | Predictors | Partition orders | Stereo | Orders tried | Precisions (bits) |
|---|---|---|---|---|---|
| 0 | fixed | up to 3 | estimate | 1 | none |
| 1 | fixed | up to 4 | estimate | 1 | none |
| 2 | fixed | up to 5 | estimate | 1 | none |
| 3 | fixed, linear up to order 6 | up to 4 | estimate | 1 | 15 |
| 4 | fixed, linear up to 8 | up to 5 | estimate | 1 | 15 |
| 5 | fixed, linear up to 12 | up to 5 | estimate | 1 | 15 |
| 6 | fixed, linear up to 12 | up to 6 | estimate | 2 | 15 |
| 7 | fixed, linear up to 12 | up to 6 | estimate | 3 | 15, 12 |
| 8 | fixed, linear up to 12 | up to 6 | all four encoded | 3 | 15, 12 |

With more than one thread (`Encoder::with_threads`, which `convert --to flac` gives its
`--threads`), frames are gathered into a batch and encoded on that many threads. Frames depend on
nothing but their samples and number, so the file is the same for every count.

Why: Melete converts music to FLAC and Mneme's stereo conversions end in FLAC, so the engine
needs an encoder of its own; FLAC is free to write from its RFC, and Pieria's decoder checks
every encode bit for bit. Handing out frames rather than a file serves the native file and both
containers with one encoder. The levels were tuned on three minutes of 16-bit stereo (a tone
mix with pink noise, pink noise, a chirp): Pieria's frames came out 0.94 to 0.99 of the size of
ffmpeg 9.0.2's at the same level over the three (0.997 to 1.000 on the tone mix and the pink
noise alone, from level 1 up), and the encode was faster at every level, with a fifth of its
peak memory. libFLAC 1.5.0 still makes the tone mix up to 0.2 % smaller from level 3 up.
Rounding the coefficients to 12 bits as well as 15 gained more for its time than more windows
did, and a full stereo search more again at level 8. Order 12 keeps every file playable by
hardware that holds to the streamable subset. Estimating each partition's cost from its sum,
with half of each residual's low bits taken as their average, came within a fraction of a
percent of the bits written; without that half, the full stereo search chose worse pairings
than the quick estimate did.

Date: 2026-12-05
