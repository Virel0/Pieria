Decision: Pictures decoded on the processor for the processor's encoders are scaled and
changed from 10 bits to 8 there too, by a crate of their own, `pieria-scale`, so that a server
without a GPU can convert video. It changes their matrix and tone-maps them as well, and subtitles
are laid over them there.

- **The shader's filter at the shader's places** (`pieria_gpu::picture`): Catmull-Rom's cubic or a
  triangle, stretched by the ratio where a picture shrinks, the taps' weights brought to a sum of
  one, edges repeated, and each chroma sample placed by H.273's location type. A host that has a
  GPU one day and none the next gets the same pictures but for rounding.
- **In integers.** A weight has 14 bits, a sample 14 between the two steps, and only the last step
  rounds to 8 bits. `pieria-gpu`'s tests compare its pictures with the shader's maths in 64-bit
  floats, on noise at seven pairs of sizes, both depths, ranges and filters: no sample is further
  than one from it, and 349 of 158,952 (0.2 %) are one away. Integers let the vector code be held
  to its twin byte for byte.
- **10 bits for the H.265 encoder** (Decided 2026-12-28, `Scaler::deep`): the samples of 14 bits that a
  change of matrix starts from are rounded to 10 and put out as P010, from 8 bits too. Their vector
  code was there already. Only where colours are kept: a change of matrix and tone mapping put
  out 8 bits, and are refused (status 4) at 10 without a GPU. Subtitles are laid over them in
  the same integers as over 8 bits (`Burned::deep`). `gpu-decode` and GPU encoders still
  get only 8 bits from the processor.
- **Another matrix** (`--matrix`) takes chroma at the places of luma samples too, as the shader
  does: every luma sample put out is made of luma and chroma filtered to its own place, with 14 bits
  left each. A change of matrix keeps greys, so chroma is made of chroma alone. Against the shader's
  maths on noise, with three pairs of matrices, five pairs of sizes, both depths and both ranges, no
  sample is further than one from it, and 587 of 175,608 (0.3 %) are one away.
- **Tone mapping** (`--tonemap`) of PQ and HLG to SDR does the shader's steps for every sample put
  out, after scaling, with its powers in three tables:
  - *R', G' and B'* are whole places of a table of light, four to a step of 10 bits, by a sum of
    16-bit products as a change of matrix is. PQ's gives the display's light, HLG's the scene's.
  - *BT.2390's curve*, and HLG's system gamma before it, multiply all three by a factor that depends
    on their luminance alone. The factor is a table of straight lines, 32 to each halving of
    luminance, found by the bits of the 32-bit float. That takes 6 KiB, and without the lines
    four times the table left twice the mean difference.
  - *BT.709's primaries* are reached by how far red and blue lie from green, which leaves greys
    alone by itself, and colours outside are brought towards their grey with two divisions instead
    of one for each channel.
  - *BT.1886's inverse* is the third table, found by the float's bits too.
  - *The light* is what the shader takes: `Light::range`'s choice among MaxCLL, the mastering
    display's peak and black, and 1,000 cd/m2.
  - *Against the shader's maths* in 64-bit floats, over the whole cube of 10-bit codes and noise, with
    seven kinds of light, targets and ranges, the mean difference is 0.017 to 0.033 of a step and
    97 to 98 % of samples are the same. At most one in 2,800 is more than one apart, the furthest by
    10; over a finer grid of codes the furthest was 17. Those are saturated colours that BT.709
    doesn't have: a channel that ends near 0 moves by several steps for a thousandth of light.
  - *On up to four threads*, each an equal share of the rows: a picture made on one takes longer than
    the decoder and encoder leave for it on four cores. Every count gives the same bytes. A change of
    matrix is shared too, and scaling alone by the picture's size (below).
  - *Dolby Vision profile 5* in builds with it takes the same way, but for how samples become light
    (`dolby-vision-profile-5.md`).
  - *Where there is a Vulkan GPU* it stays the shader's, which takes less of the machine.
- **Odd sizes.** H.264 and H.265 show 4:2:0 pictures by whole pairs of rows and columns, so no
  encoder here puts out an odd size. `transcode` scales a source of one to the even size below, on a
  GPU too, and the pixels' shape makes up for the row or column; one asked for is still refused.
- **Down first, then across.** The rows around an output row are filtered into one, which is then
  filtered across, so only one row waits between the steps and no picture does. Cb and Cr are
  taken apart in between.
- **Vector code** for both steps under `simd.md`'s rules, for SSE4.1 and NEON. Across, four output
  samples whose taps lie within eight source samples of each other are read with one shuffle a
  pair of taps; that holds down to about half the size, and smaller pictures go a sample at a
  time. Where every four are the four before them some samples on, as at 3 to 2, x86-64 reads the
  shuffle and the weights once for a row (Decided 2027-01-02). A change of matrix, tone mapping's
  places and its step to SDR light have vector code; on x86-64 the last two take 23 % off its time,
  on aarch64 5 %. Luminance has none, as the compiler's was as fast.
  No AVX2: there was no such machine to time it on, and a kernel stays only with a gain
  measured. The fuzz target `scale` compares the instruction sets.
- **One comparison a block in the loop that filters down.** Its rows are cut to the samples put out
  before it begins, in blocks of eight, so the compiler sees that none can end early and drops the
  comparison at each load. It had kept two for each row and block, and two thirds of the loop's
  time was outside vector instructions. On x86-64 two rows' bytes are also put beside each other
  before they are widened, one shuffle less for each pair of rows. Six rows, as from 1080 to 720
  lines, take 34 instructions a block of eight samples where they took 84. Across, a row is
  compared once for each four samples, as their place comes from a table. There are no unchecked
  reads for it: a row too short goes to the twin. Times are in
  `docs/benchmarks/2026-12-26-transcode-on-the-processor.md`.
- **Limits as the shader's:** sides up to 16,384, and no more than eight times smaller. Larger
  pictures come out too, with the same code. The picture given may be as large as the decoder was
  allowed, whatever the job's limit for one allocation; the one put out is held to that limit or
  the given one's size.
- **A bit depth that changes midway** goes on: each picture is taken at its own depth, and all come
  out at the first one's target. Where nothing processes the pictures the run still stops, with
  status 4, as for H.264, whose decoder refuses it.
- **`--tonemap` with another `--matrix` than BT.709's** is refused (status 4), here and on a GPU, as
  tone mapping puts out BT.709. It was ignored before.
- **Read a row at a time from the decoder's own picture** (H.264 and H.265): the decoder used to copy
  each picture whole, and the scaler read it back from memory. It now asks for the rows around the
  one it makes (`Rows`), laid out as NV12 or P010, and holds only those, so they stay in the
  processor's caches. Dolby Vision's curves still take a whole copy, as do AV1's and MPEG-2's
  pictures.
- **Rows of 8 bits are lent, not copied** (`Rows::line`). Cb and Cr lie apart in the decoder, so each
  is filtered down alone. They were put in turns to be asked for and taken apart again.
- **Some rows are made as they are asked for** (`Making`, Decided 2027-01-02), which is how an interlaced
  picture is made whole on its way to being scaled (`deinterlacing.md`). `Scaler::parts` says which
  rows each thread will ask for.
- **Handed to the encoder in the buffer it was made in**, with Cb and Cr apart as the encoder wants
  them, and the encoder keeps it instead of a copy (`h264-cpu-encoder.md`). For each it takes, it
  gives back one it is done with. Pictures with subtitles over them, and those whose colours change,
  are made as NV12 and handed over the same way.
- **A picture of its own size goes to the encoder where the decoder has it:** both hold it, and its
  memory goes back to the decoder's pool once neither needs it. That is so for H.264 and H.265 of 8
  bits with nothing laid over them; a frame whose fields were decoded apart is still copied. The
  encoder holds some fifteen pictures while it looks ahead, which used to be copies beside the
  decoder's own, so the peak of memory stays where it was.
- **On a thread for every four processors, at most four** (Decided 2026-12-30), and no more than one for
  each 524,288 luma samples given and put out: below that a picture costs little more than starting a
  thread. The thread that hands pictures on takes a share itself. Every count gives the same bytes. It
  used to be that one thread alone, and with many cores everything else waited for it: on 16, a
  picture of 1920x818 made 1690x720 takes 0.4 ms on four threads and 1.2 ms on one, one of 3840x1608
  and 10 bits 2.3 ms and 8.9 ms, and the last six seconds of a stream made 720 lines 0.23 s, where it
  took 0.34 s and ffmpeg 0.34 s. Four cores keep one thread: the decoder and the encoder have them
  busy 97 to 98 % of the time (`docs/benchmarks/2026-12-26-transcode-on-the-processor.md`), and four
  threads there made 30 s of H.264 take 10.25 s and not 9.91 s, with 1.3 s more processor time.
  Pictures made whole first (Decided 2027-01-01, `deinterlacing.md`) are scaled on two threads at least from
  four processors on, and made whole on as many: on one, the two steps were what the rest waited for
  (`docs/benchmarks/2027-01-01-deinterlacing.md`).
- **Burned-in subtitles** (`--subtitles`) are blended as the composite shader does (`gpu-burn-in.md`),
  by `pieria_gpu::picture::burn::Burned`. Bitmaps stay the same for seconds and cover little, so what
  all of them add to each sample and let through is worked out in floats once, when they change, and
  each picture then takes one product and one sum a covered sample, in integers. That needs no vector
  code. Against the shader's maths in 64-bit floats, over noise at five sizes, odd ones too, with
  overlapping, faded, clear and cut-off bitmaps, in SDR, PQ and HLG, no sample is further than one
  from it and 94 of 412,560 are one away.
- **What still takes a GPU, or is refused:** Dolby Vision profile 5 without tone mapping, and other
  colours at 10 bits.
- **Interlaced frames** (Decided 2027-01-01) are made whole before they are scaled where
  `--deinterlace marked` asks for it (`deinterlacing.md`).

Why: scaling and 10 to 8 bits are what most of a host's conversions ask for, and HDR sources can't be
shown on SDR screens without tone mapping.

Date: 2026-12-26
