Decision: Pieria encodes H.265 on the processor too, as servers without a usable GPU are asked
for H.265, with an encoder of its own, the crate `pieria-hevcenc`, written from ITU-T H.265 and
published papers. Its first milestone codes I, P and B pictures of 8 and 10 bits at a constant
quantiser, and bit-rate control and `pieria transcode` came next; speed and the job that shrinks
files follow. The host apps keep ffmpeg until it passes the speed rule. Finer choices follow.

- **The jobs to match** are ffmpeg's libx265 at `-preset veryfast` to a target bit rate with a
  cap and a buffer, key pictures forced at given segment starts, at 720 and 1080 lines and 8
  bits; and `-preset medium -crf 20` for shrinking files, 10-bit HDR kept as it is. The goal is
  no more wall time and no more memory than that at the same bits and quality
  (`speed-and-memory.md`), at default threads, on aarch64 and on low-power x86-64 with SSE4.1 and
  no AVX. So the Main and Main 10 profiles are there from the start.
- **Sources:** ITU-T H.265 (01/2026), which `pieria-hevc` decodes by, and papers that describe
  methods rather than a code base, each named where it is used: Sullivan and Wiegand 1998 and
  Wiegand et al. 2003 (choosing modes by distortion plus λ times bits, and λ by the quantiser),
  Sullivan and Sun 2005 (dead-zone rounding), Zhu, Lin and Chau 2002 (hexagon search),
  Meenderinck et al. 2009 (the wave of rows), Marpe, Schwarz and Wiegand 2003 (what the states
  of the arithmetic coder stand for, from which a bin's cost comes), Shannon 1948 (that cost)
  and Bjøntegaard 2001 (comparing encoders). No source of x265, HM, libde265, FFmpeg, Kvazaar,
  SVT-HEVC, x264 or any other encoder or decoder is read, nor descriptions of their code. ffmpeg
  and libx265 are run as black boxes, to check streams and to compare with.
- **Tools used:** coding tree blocks of 64; coding units of 8 to 64, each one prediction block;
  transform blocks of 4 to 32, split no further than a unit of 64 forces; all 35 intra modes with
  strong smoothing, chroma in luma's mode; merge with three candidates and skip, among them and
  among a vector's predictors one from another picture's motion; vectors of its own at quarter
  samples from one picture a list, or the mean of both lists; CABAC; the deblocking filter at its
  default strength; sample adaptive offset along edges; wavefronts, so each row of coding tree
  blocks is a substream of its own.
- **To a bit rate and at a constant quality:** quantisers by blocks of 16, sign data hiding,
  levels chosen by rate and distortion and weighted prediction of P pictures.
- **At a constant quality only:** five merge candidates.
- **Not used yet,** each to be measured before it is taken or left: rectangular and asymmetric
  prediction blocks, intra blocks of 4, transform trees, transform skip, weighted prediction of B
  pictures and more than one reference picture a list. Scaling lists, PCM, tiles, slices and
  long-term pictures aren't planned: no job asks for them. Odd sizes are refused, as 4:2:0
  cropping goes by two samples.
- **Coding tree blocks of 64:** against libx265 at the same SSIM, four film excerpts took 2.5 %
  fewer bits with them, 2.2 % more with blocks of 32 and 19.7 % more with blocks of 16. They took
  a tenth more time than those of 32. A picture has fewer rows with them, so fewer can be coded
  at once: 9 at 544 lines.
- **B pictures: up to three in a row, the middle one a reference for the others,** as in
  `pieria-h264enc`. Against libx265 the four excerpts took 22.6 % more bits with none, 7.1 % with
  one, 6.5 % with two and 2.2 % with three, measured with coding tree blocks of 32. Until a look
  ahead chooses the runs, every run is as long as the setting allows and ends before a key
  picture. Key pictures are coded 3 steps finer than P pictures, the middle B picture 2 coarser
  and the others 3: not measured yet.
- **Intra units stay in predicted pictures:** without them the excerpts took 54 % more bits than
  libx265, and with them 2.5 % fewer. Film grain makes a flat intra prediction cheaper than
  another picture's grain. Where a picture
  has other ways to predict a unit, eleven modes and the likeliest three are compared by their
  Hadamard sums, the best is refined by two modes and then one, and one is coded in full; a key
  picture codes two in full. One instead of two there saved 7 % of the instructions for 0.6 % more
  bits; fewer modes compared saved 6 % more for 2.9 %, which wasn't taken.
- **A unit is coded the way that costs the least** in squared error plus λ times its bits, where
  the bits are counted by writing the unit's own syntax to a counter that moves the context
  variables as the coder would, so a row's counts and its stream never part: a debug build
  checks that they end each coding tree block alike. A block is tried whole, then as its four
  quarters while they cost less. A unit predicted from another picture that leaves no levels is
  taken as settled: no intra mode and no quarters are tried, and where a merged prediction
  leaves none no vector is searched for. That saved about a quarter of the time for 0.5 % more
  bits.
  Stopping at every skipped unit saved another fifth for 4.3 %, and leaving units of 8 out of
  predicted pictures a fifth for 6.2 %: neither was taken.
- **Vectors are searched** from the neighbours' and the merge candidates' at whole samples, by a
  hexagon that moves while it finds better, then on planes at whole and half samples made once
  by the stream's own filters around the best place, quarter samples being the means of their
  neighbours there. That took 30 % less time than reading each of sixteen places through the
  filters, for 0.3 % more bits. A hexagon doesn't try again the places it shares with the one
  before, and a sum of differences stops once it costs more than the best place's. A grid of 63
  far starting places saved 1.5 % of one excerpt's bytes and none of another's, so the search
  isn't what the excerpts lack.
- **A block of 16 is searched once** for its units of 16 and of 8, when one first asks: a unit of
  8 with a search of its own took an eighth more instructions for 1.4 % fewer bits. Units of 32
  and 64 are searched for themselves; giving them their corners' vectors saved 4 % more for
  2.1 %, which wasn't taken. A P picture's vector isn't predicted a second time for its exact
  cost, as there is nothing to weigh it against.
- **Choosing by Hadamard sums before coding in full was tried and left out.** In predicted
  pictures a first pass chose each block's way and whether to split it by what luma predictions
  leave after a Hadamard transform, with the picture's own samples for the ones not
  reconstructed yet, and a second pass coded the units chosen once. It ran in a third of the
  instructions and took 75 % more bits: a merged block of 64 that leaves little on average was
  taken whole though it leaves much in places. Held to a quarter and an eighth of that average
  it took 16 % more bits and more instructions than coding in full, as nothing then stops the
  searches early. A measure that looks at a block's worst part is what it lacks.
- **The transforms** pass over what is zero: lines and columns of zeros, and on the way forward
  the blocks and lines whose differences are too small to leave a level. The squares of a
  block's differences bound every coefficient (Cauchy and Schwarz), as a line's magnitudes times
  the matrix's largest number bound what the line gives; most blocks of a predicted picture end
  there. The functions read the same from both ends but for a sign, so sums and differences of
  the outer and inner numbers do with half the products, and again for the even ones. In plain
  Rust they add whole lines times one 16-bit number down the columns and sum 16-bit products
  along the lines. With SSE4.1 both ways go eight columns at a time as sums of products of
  16-bit numbers added in pairs, and the forward one ends in levels: 3 to 4 times as fast as
  before on whole blocks. NEON has the forward one of blocks of 8 to 32 the same way, 1.5 to 5
  times as fast as the twin, and the inverse one of every size, 1.5 to 9 times
  (`docs/benchmarks/2026-12-30-hevc-cpu-encoder-neon.md`).
- **Inner loops are plain Rust shaped for the compiler's vector code, and timed one by one**
  by the `kernels` example. Interpolation down a block sums its eight lines place by place;
  predictions are rounded, averaged and added within 16 bits and levels worked out in 32, as
  x86-64's baseline instructions have no minimum, maximum or product for wider lanes. NEON
  written by hand for interpolation, a line at a time, lost to these; a whole block at a time it
  doesn't.
- **Vector code by hand** (`simd.md`), each with a twin, a test and a place in the
  `hevcenc_simd` fuzz target, only where the benchmark showed a gain. With NEON and SSE4.1: what
  a prediction leaves of a block, from the samples to the sums of its 8x8 Hadamard transforms
  without writing the residual out; the sample adaptive offset of samples of 8 bits, sixteen at
  a time in bytes; blocks' lines for their columns; a sub-block's levels in the scan's order;
  scaling; the transforms, the forward ones with quantising; interpolation; and sums of absolute
  and of squared differences a block at a time, the squares with SSE4.1 in blocks of 16 and up
  (at 8 they gained nothing). With NEON alone: those two sums at 10 bits. A Hadamard transform's
  last step is left out, as the magnitudes of a sum and a difference together are twice the larger
  of the two. The NEON sums over a block read its rows through a type that checks once that they
  are all there, as `simd.md` allows, since checking each row took a fifth to
  three tenths of a Hadamard sum's time on a block of 8x8.
- **Interpolation takes a whole block.** On x86-64 it goes in strips of eight columns, or of four
  for the second of two filters, each down every line before the next: bytes times bytes added in
  pairs across, and down with each line laid beside the next once. That is 4 to 10 times the twin's
  speed on blocks of 8 to 64, and 17 to 21 % less time to encode. An earlier trial a line at a time
  was recorded as losing by three times, but the benchmark had let the compiler know the filter's
  taps, which an encoder's don't; timed again without that, the twin takes 273 ns for a line of 64
  and not 33. Samples of 10 bits go the same way as sums of 32 bits, at 3 to 9 times the twin's
  speed. On aarch64 NEON goes down strips of sixteen columns or eight, with the lines read before
  kept in registers. Bytes are multiplied by the taps' magnitudes and added within 16 bits; for the
  filter between two samples, the pairs of samples that count the same are added first, and the taps
  of 1 and -1 aren't multiplied. Samples of 10 bits, less 512, are summed in two parts that 16 bits
  hold. It has 1.4 to 4.6 times the twin's speed on blocks of 8 to 64
  (`docs/benchmarks/2026-12-30-hevc-cpu-encoder-neon.md`).
- **Bits are counted a context at a time:** trying a way to code a block counts the bits of its
  bins, each by its context's state, which it moves on. The count is the same whatever the order
  of bins with different contexts, so a sub-block's `sig_coeff_flag`s are taken context by
  context, up to four bins at once from a table of 8 KiB, where each bin used to wait for the one
  before. The coder itself takes them in the standard's order. A test compares the two orders.
- **A block's quarters aren't tried where its worst part is predicted well:** where the 8x8
  samples that a prediction from another picture leaves most of leave under a fifth of a
  quantiser's step a sample after a Hadamard transform. That saved 7 % of the instructions for
  1.2 % more bits; half as high again a threshold 13 % for 2.7 %, twice 19 % for 4.7 %. The same
  measure used to leave out the intra mode cost 7 % of bits for 9 % of instructions, and to
  leave out the vector search 2.7 % for 9 %; coding the intra mode in full only where its
  Hadamard cost is under the inter one's saved 3.6 % for 0.6 %. None of the three was taken.
- **The plane half a sample both ways is made only when needed:** the fractional search tries
  half samples across and down first, and makes the costliest of its four planes only if one
  does better than the whole sample. 4 % fewer instructions for 0.8 % more bits.
- **What a search tries is made for its block alone,** and each list's best prediction stays in
  scratch of its own, to be averaged with the other's and coded. Rounding the whole scratch for
  every block had cost a tenth of the instructions. A quarter sample off both ways is the mean of
  the planes half a sample across and down, which are always made. It used to take the plane half a
  sample both ways at two places of eight, which held an earlier block's samples unless one of the
  others had done better.
- **Threads: a wave of rows down each picture and across pictures,** as in `pieria-h264enc`. A
  row codes a coding tree block once the row above is two ahead, as wavefronts need, and starts
  once the pictures it is predicted from are filtered one row past its own, which bounds how far
  down a vector may point: at least 56 samples. A row that can't go on is left for whichever
  thread finds it ready. Up to six pictures are in work at once. Nothing a thread decides
  depends on how far another has come, so the bytes are the same on any number of threads, and
  on aarch64 and x86-64.
- **The deblocking filter runs as rows finish:** a row's own edges on its thread, and the edge to
  the row above in order, by whichever thread brings the row. A reconstructed row is kept as a
  strip of its own with its sides repeated, so no `unsafe` is needed to read one picture while
  another is written.
- **Vectors from another picture's motion** are among the merge candidates and the predictors,
  from list 1's picture in B pictures: 1.2 % fewer bits on the four excerpts for 0.7 % fewer
  instructions. List 0's picture did as well. The motion of each 16x16 samples goes with a row's
  samples, and the block that is asked for is never below the row's own, so nothing more is waited
  for. With them a fourth merge candidate saved 0.3 % for 2 % more instructions and wasn't taken;
  two instead of three cost 0.7 % for 2 % fewer.
- **Sample adaptive offset, along edges, in pictures others are predicted from.** A coding tree
  block takes the offsets that save the most squared error against their bits, its own or its
  left or upper neighbour's, from sums over its deblocked samples. On the four excerpts that
  took 5.3 % fewer bits at the same SSIM for 1.3 % more instructions. Three choices are in
  that. Pictures nothing is predicted from have none: with them the bits were the same. A bit
  counts at a quarter of its price elsewhere, as an error mended in a reference picture stays
  mended in the next ones: 1 % fewer bits than at the full price, and an eighth gave 0.3 %
  more. And offsets to bands of values, the other kind the specification has, were written,
  measured to save nothing on the excerpts, and taken out.
- **Offsets are chosen when a row's samples are final but for them,** and a block's come first in
  its part of the stream, so a row's bins are kept, two bytes for each or for up to 11 of even
  chances, and go through the arithmetic coder then. That happens as the row below comes to be
  filtered, in order down the picture, by whichever thread brings it: the offsets of a row's
  last line need the first line below, which is final once the edge between the two is
  filtered. The deblocking filter alone has a row wait for the one below as well, so pictures
  follow each other as closely as without offsets, and times on 12 threads and on one were the
  same. The bits a picture took are known as late as its last row is finished.
- **Shared with `pieria-h264enc`,** in the crate `pieria-videnc`: the bit writer with its
  Exp-Golomb codes and emulation prevention bytes, the chain that does rows' work in order, and
  the rate control, which depends only on a picture's role, its size in bits and the coarsest
  quantiser. The H.264 encoder's stored checksums hold with them, nine film streams at a
  constant quantiser and at two rates are the same bytes as before the rate control moved, and
  its instructions are within 0.1 %. Its look ahead, row flow and sources are not shared: the
  look ahead reads its source a macroblock of 16 at a time through that crate's own vector
  code, its sources are 8-bit NV12, and the flow is written around its pictures and rows.
  Tables from the specification that `pieria-hevc` also holds (the transform matrix, the
  context variables' first values, the scans) are copied: the decoder's are private, and a
  crate for both is the cleaner end.
- **To a bit rate** (`Rate::Bits`, a target with a decoder's most and buffer) each picture takes
  the quantiser the shared rate control gives it from its cost and the costs of those that
  wait, and the control hears each picture's size once it is coded, at most seven pictures
  late, so the bytes don't depend on the threads. Until it has learnt better the control takes a
  picture to cost half the bits H.264's would, at least two for each 16x16 of a key picture, four
  of a P picture and one of a B picture on the scale of the look ahead's costs.
- **A look ahead of its own, for now:** each picture as it comes, at half its size and 8 bits (the
  high 8 of 10), costs what `pieria-h264enc`'s look ahead would have it cost, 64 times
  `log2(1 + left / D)` for each 16x16, predicted from itself (its mean, or the samples above or
  to the left repeated) and from the picture before by a search of 12 samples. Sharing that
  encoder's look ahead means taking it apart from its macroblocks and its vector code, which
  is more than this round held; the costs are defined the same so that one can replace the
  other.
- **A new scene starts with a key picture where the stream is held to a rate:** a picture that
  predicting from the one before saves under a tenth of, where that cost half as much for the
  picture before or saved a fifth more of it. A minute of film got 22 such pictures beside its
  ten forced ones, where libx265 made 24; without the second condition it got 76, as fast motion
  looks like a cut to a search of 12 samples. At a constant quantiser only the pictures asked
  for are key pictures, as the recorded streams have it: there the four excerpts took 1.9 %
  fewer bits with scene cuts, the one from 700 seconds 8.8 % fewer.
- **A picture is held to its bits while it is coded.** Held to a rate, a stream's coding tree
  blocks say their own quantisers (`cu_qp_delta`, one for each block of 64). A block takes the
  picture's quantiser, or a coarser one if the blocks coded so far would bring the picture past
  nine tenths of the bits it may take: as many steps as bring what a block took within what each
  of the rest may, an eighth of the bits a step, and with nothing left the rest goes without
  levels, which is the way past the coarsest quantiser. What a block goes by is its own row's
  bits and those of each row above as far as the wave of rows has them for certain, two blocks
  further in the row above and one more for each row up, so the bytes don't depend on the
  threads. Those bits are the ones counted when a block's way was chosen, as its row goes
  through the arithmetic coder only once its offsets are known. On film and in made clips a
  row's bytes come to 0.05 to 0.3 % more than its count, and the offsets add 0.4 to 4.5 %, the
  most at the lowest rates. So they get half of the tenth that is left aside, each row its share
  of that, and the blocks after have none. The rate control hears a picture's real size. A
  picture may take what the rate control allows it, and no more than three quarters of what a
  decoder's buffer holds if the pictures in work go wrong as above. The bits left are shared by
  what the look ahead has each block cost, and an eighth of a picture's worth of the control's
  own estimate counts with the blocks coded, so the first ones have something to go by. The
  buffer doesn't run empty on noise after a still scene, nor on a hard cut, a fade, black or
  noise, at 8 and 10 bits, which a test models from the pictures' sizes. Before
  the bits were shared so, the hold cost a minute of film 0.13 dB of SSIM at 1 Mbit/s and 0.17
  at 2.5.
- **Every picture held to a rate waits for the eight after it,** key pictures and the runs before
  them too. A key picture used to be given its quantiser with nothing known after it, so the
  control took what followed for more like it, and coded it and up to sixteen pictures after it
  at the coarsest quantisers. That alone was 0.76 dB of a minute of film at 1 Mbit/s and 0.21 at
  2.5, most of what was lost against a constant quantiser.
- **The control has this encoder's own settings** (`pieria_videnc::rate::Tuning`), whose defaults
  are what `pieria-h264enc` was measured with, so that encoder's bytes stay as they were. The
  rate comes right in 3 seconds and not 6; what pictures took is forgotten more slowly; bits
  saved earlier are spent only as far as the buffer still holds them; a key picture seen ahead
  counts once in what a scene needs, not as often as its neighbours; and of the pictures in work
  one is taken to go as wrong as it may and the others half as wrong, where all were. With the
  others a third as wrong and twice as many bits allowed beside the model, noise after a still
  scene ran the buffer 1 % of its size empty, so that was tightened. Whether the settings do as
  well for H.264 isn't measured.
- **A rate has quantisers under 10, and under 0 at 10 bits.** The control never gave P pictures one
  finer than 10, and none went under 0, though at 10 bits H.265 has them down to -12. Dark or
  still scenes then take fewer bits than they are given, the buffer fills up, and the rest is
  lost. HDR10 comes to that soonest, as PQ gives a scene less contrast: 23 % of 1.5 Mbit/s went
  unspent at 544 lines, and 52 % of 3. Blocks' quantisers are kept with `QpBdOffset` added, from
  0, and the finest depends on the buffer: 10 where it holds a second of the rate, as before, and
  all there are from two seconds; `pieria transcode` gives two, or four where it lets the rate double.
  Finer ones than 10 come half a step a picture, once they have been asked for on end for three
  quarters of the buffer's seconds with four tenths of it held, and a key picture may only be as fine as the pictures before it. Taken at once they
  spent what the hard scene after a fade needed, at a loss of 0.8 dB of SSIM on one excerpt, and
  with a buffer of one second they still lost 3 dB on two, so that has none. Constant quantisers
  and qualities, and `pieria-h264enc`, give the bytes they gave
  (`docs/benchmarks/2026-12-28-hevc-cpu-encoder-easy.md`).
- **Pictures and blocks are coded by what later pictures owe them,** held to a rate, as in
  `pieria-h264enc`: how much of what a 16x16 block loses is lost again in the eight pictures
  that wait, along the look ahead's vectors and through the B pictures between, by the
  distortion the quantiser gives (Yang, Zhu, Fan and Peng 2013; Shannon 1948). A key or P picture
  is coded three steps finer for each doubling of its worth, up to six either way, and a block of
  16 two for its share and 0.9 coarser for each doubling of its variance (Yeo, Tan and Tan 2013),
  up to eight. With two steps for the picture and one for coding tree blocks of 64 it had gained
  0.05 to 0.2 dB of SSIM over a step for each doubling; this took another 2.7 % off the bits of
  twelve excerpts.
- **At a constant quality P pictures get two steps for each doubling,** and key pictures three. The
  theory asks for three, and within a scene that is about right. Over a film it gave still scenes
  bits that gained little SSIM and kept them from moving ones: 30 seconds of animation in HDR10
  took 6.5 % more bits than libx265 `medium` and with two steps takes 0.7 % fewer. Excerpts of
  one scene hadn't shown it, and one that fades lost by it. Three steps in the fade alone didn't
  win that back: it took 0.9 % more bits, and 5 % more with four. To a bit rate, where the control holds
  every stretch to the rate, three steps are better.
- **To a constant quality** (`Rate::Quality`), for the job that shrinks files, whose bar is
  libx265's `medium` preset. That has more time to spend than `veryfast`, so this mode has
  tools of its own (`Shape::thorough`), and shares others with streams held to a rate
  (`Shape::careful`). A constant quantiser has neither, and its streams stay the bytes they were.
  P pictures' quantiser follows from the quality's number alone, set so that SSIM comes out as
  with the same CRF; each picture and block is coded finer or coarser than that by what later ones
  are predicted from it, as at a bit rate, but up to 10 steps for a picture and over 16 pictures.
- **A cap is a ceiling only:** the shared rate control takes the quality's quantiser as the finest
  there is and a coarser one where the buffer or the pictures to come ask for it, and the hold
  within a picture stays. A cap that leaves room changes next to nothing.
- **Errors are weighed, not prices,** where quantisers change by blocks of 16: a block's ways are
  compared with its quarters', which may have other quantisers, so all go by the picture's price
  of a bit, and an error counts the more the finer its block is to be.
- **Levels are chosen in one pass** from a block's last coefficient to its first: the nearest
  level, the one below or none, with the contexts as the unit found them, and where to end
  (Ramchandran and Vetterli 1994). A sign is hidden in the parity of a sub-block's levels, mended
  where that costs least (Clare, Henry and Jung 2011). All in whole numbers, so that the bytes
  don't depend on the machine.
- **Fades are found by the mean and the deviation** of two pictures' samples, and taken for ones
  if the look ahead's blocks agree with them better so. Vectors are searched for in a picture with
  the fade taken out. An excerpt that fades took 6 % fewer bits.
- **Searches start from the look ahead's vectors too,** added up from picture to picture between a
  picture and what it is predicted from. A P picture is up to four pictures away, and in a fast
  pan that was past the search's reach: such an excerpt took 15 % more bits than libx265 and
  with them 7 % fewer. To a bit rate they save 1 % on the mean for no more time.
- **To a bit rate levels are chosen too, as SSIM alone had hidden a loss.** Against libx265
  `veryfast` a rate took 3 % fewer bits on nine excerpts by SSIM and 11 % more by VMAF. The rate
  control wasn't at fault: constant quantisers had the same gap, and choosing levels by their cost
  closed it, at 14 to 16 % fewer bits by VMAF and 1 to 3 by SSIM. No dead zone does the same: ones
  of 0 to 0.41 of a step gained nothing, and dropping lone small levels by two thresholds had 9 of
  the 20 % for no time. Both metrics are looked at since, and pictures where they part.
- **What pays for that in time, held to a rate:** a unit's quarters aren't tried where its worst
  part leaves twice what it may elsewhere; four intra modes say whether the other seven are tried,
  where another picture's prediction is at hand; and one intra mode is coded in full, not two.
  In every picture they cost 1 % of the bits by VMAF and 3 by SSIM on the mean, and up to 0.5 dB
  of SSIM at the lowest rates, where there is time to spare. So in a stream of under an eighth of
  a bit a luma sample the first two hold only in pictures whose quantiser is finer than 26, and
  the third holds only finer than 20 in any. By the quantiser alone, a dense excerpt at 1920x816
  and 8 Mbit/s took 4 % longer and passed libx265's time. Without any of them the low-power
  machine took 1.16 times libx265's time at 2.5 Mbit/s.
- **A block's variance counts 0.75 of a step to a rate,** and 0.9 at a constant quality: 1.5 %
  fewer bits by VMAF for 0.1 to 0.2 % more by SSIM. With 0.6 it was 3.3 and 0.45, and with none
  5.8 and 2.2, which takes too much from the one for the other.
- **A block without levels is chosen with as much care as others.** Past a picture's bits the rest
  goes without levels, and that a block had none was taken to say it was predicted well: the best
  neighbour's vector was used for all 64 samples, however wrong, which left a dark square in a
  bright sky for one picture. Its vectors are searched for and its quarters tried now, by a price
  of a bit at most 18 steps past the picture's. That changes a tenth of a percent of the bits on
  the mean, so neither metric had shown it: the worst block of each picture did.
- **What a thorough stream leaves out,** as a full trial costs more there: vectors and intra modes
  whose Hadamard sums say they can't win, and units of 64 where every neighbour is of 16 or
  less. An eighth of the instructions together for 0.1 % more bits.
- **Tried for a rate and left out,** in bits by VMAF and SSIM. A look ahead of 16, 24 or 48
  pictures with the buffer played through: 2 to 4 % more and 1.5 % fewer, for 40 to 90 MiB.
  Playing the buffer through over the eight: fades 0.3 % nearer their rate, for 0.4 and 0.2 %
  more. Spending a full buffer ahead of easy pictures, in five ways: fades end 6.2 % under their
  rate at best, not 8, and hard clips pay for it. P pictures given a smaller least cost: 0.13 to
  0.24 dB of SSIM lost on the hard clips. Five merge candidates: 0.1 % more and 0.4 % fewer, for
  5 % more instructions. A vector for each unit of 8: 1.7 % fewer of both for 6 %. Quarters tried
  as often as at a constant quality: 3.6 and 3.0 % fewer for 13 %. Levels chosen only once a
  block's way is: half the gain by VMAF for 40 % of the time. Stricter limits on the intra modes
  coded in full: 1 % of the instructions for 0.3 to 0.8 % more bits by SSIM.
- **A stream can be made as fast as it is played, where that is asked for** (Decided 2026-12-30).
  Decision: `Speed::Live`, `--speed live` in `pieria transcode`, for a stream held to a bit rate.
  Why: on four slow cores the usual speed takes about three times the playing time at 1920x1080,
  and all four were already 99 % busy, so only less work would do. Its streams have to beat libx265
  `ultrafast` at the same bits by VMAF and by SSIM, which is what a host would run there. What it
  does otherwise:
  - The first two merge candidates and at most one vector a list, or both lists' mean, are weighed
    by what they leave after a Hadamard transform. The best of these alone is coded in full.
  - A vector is looked for from a few starts, the look ahead's among them, by steps of one sample.
    The sums of differences around the best place say which quarter sample to take, and with time
    to spare a few around that are tried.
  - A block may be intra only where the look ahead has the picture before leave at least 60 % of
    what the samples around it do. One mode is coded in full.
  - Predicted pictures have units of 16 and up, and of 32 and up where the picture before predicts
    much of the picture badly: such pictures take the longest and gain the least by small units.
  - B pictures have no sample adaptive offsets. That gains 3 % by VMAF at 1920x1080 and costs 3 %
    by SSIM.
  - Past a picture's bits blocks are coded as usual. A prediction is all they get, and one block of
    64 in a picture after a scene cut was wrong by a mean square of 2,204 without that.
- **How much a live stream leaves out goes by what there is to do a second:** its luma samples,
  and ten for each bit. From 13 million up to 110 million it goes from most care to least. One set
  of limits for all sizes was right at 1920x1080 and 6 Mbit/s, but left an excerpt of fast motion at
  1280x544 behind `ultrafast` by 4 % with time to spare. Five for each bit, from 30 million up, had
  a job to 1280x720 take 0.96 of the playing time, more than one at 1920x1080. From 10 million up
  it left time unused at 1920x1080 and 3 to 4 Mbit/s, where two excerpts were behind by SSIM, by up
  to 2.5 %. The rule knows nothing of the machine, so the stream stays the same everywhere.
- **Tried for live streams and left out,** in bits by VMAF and SSIM over three excerpts at
  1920x1080, 3 to 9 Mbit/s, beside a mode that is 28.0 and 26.8 % ahead of `ultrafast`. Dead zones
  in place of chosen levels: 11 % fewer instructions, but only 5.4 and 20.6 % ahead, and 12 %
  behind on one. Units of 16 in every picture: 31.3 and 32.4 % ahead for a third more
  instructions, more than there is time for. Three merge candidates: 0.1 and 0.8 points for 4 %.
  Intra tried everywhere: 0.6 and 1.8 points for 4 %. Two intra modes in full in key pictures:
  nothing by VMAF and 0.2 points by SSIM for 3 %.
- **Not there yet, of what a rate needs:** runs of B pictures chosen by content. A fade to black
  ends 7 to 9 % under its rate, as black takes no bits at any quantiser. With a buffer of one
  second the hardest clips run it empty, as they did, and as libx265's do. Clips that
  open on black still come 5 % short of their rate where the target is also the most a decoder
  takes in: what comes in while the buffer is full can't be spent later.
- **Hostile input:** sizes, bit depths, rates and counts a caller gives are checked, a picture
  must fit `pieria_core::Limits`' largest allocation and a level of annex A, and a frame of
  another size is refused. The `hevc_encode` fuzz target codes small pictures from any bytes
  with any settings and descriptions, decodes them with `pieria-hevc` and compares every picture and the bytes
  of two thread counts.
- **Exactness is checked** by reconstructing every picture in the encoder and comparing it, byte
  for byte, with what `pieria-hevc` decodes, and with ffmpeg's decoder through checksums that
  `tests/files/make.sh` records: 25 streams over sizes from 16x16 to 208x136, both bit depths,
  quantisers 0 to 51, six kinds of content, forced key pictures and every count of B pictures,
  and streams long enough for the order count to start over.
- **Samples are bytes at 8 bits and two bytes at 10,** in the pictures to encode and the
  reconstructed ones, by one generic code; predictions, residuals and levels are 16 bits wide
  for both. A picture comes in as NV12 or P010 and is copied once, to planes of the coded size.
- **Memory** is the pictures in work, at most six with the pictures they are predicted from: for
  each its planes, its rows' strips and, while a row is coded, that row's buffers. It came to 43
  to 57 MiB at 1280x544 and 100 MiB at 1920x816, on 12 threads, and to a rate, with the eight
  pictures that wait, to 97 and 181 MiB.
- **Quality falls a little over a long run without key pictures,** as a constant quantiser has
  it: a made clip of 600 pictures of 64x48 at quantiser 32 went from 36.4 dB to 33.2 over its last
  hundred pictures, and libx265 at the same constant quantiser from 38.9 to 36.0. The key picture
  is coded finer than what follows, and each picture keeps what the one before lost wherever
  mending it costs more than it gains. No fault was found; the jobs have a key picture every six
  seconds.
- **The level** is the lowest of the main tier (tables A.8 and A.9) that has the picture's size and
  rate and, held to a bit rate or a cap, takes in its most bits a second and holds its buffer. Past level 6.2
  the settings are refused.
- **What the samples stand for** is said where the caller gives it (`Encoder::describe`): colour
  codes, range and chroma's place in the VUI (E.2.1), and HDR10's mastering display and content light
  level as prefix SEI messages (D.2.28 and D.2.35) after the parameter sets of every key picture.
  It changes no picture, and a stream given nothing is byte for byte what it was.
- **Not guarded:** a level's limit on a picture's bits, which a constant quantiser can't promise.
- **Where it stands:** at a constant quality
  (`docs/benchmarks/2026-12-28-hevc-cpu-encoder-dense.md`) it takes 11.6 % fewer bits than
  libx265 `medium` at the SSIM of CRF 20, on the mean of 19 excerpts and on all but one of them,
  with less than a third of its memory. On the low-power x86-64 machine it takes 0.57 to 0.94
  times its wall time on five jobs, the most on an excerpt of fast motion and much detail, so the
  speed rule is met on them. At a constant quantiser
  (`docs/benchmarks/2026-12-28-hevc-cpu-encoder-tools.md`), on four film excerpts at 1280x544 it
  takes 4.6 % fewer bits than libx265 `veryfast` at the same SSIM, with about a seventh of its
  memory. To a rate (`docs/benchmarks/2026-12-30-hevc-cpu-encoder-low-rates.md`) it takes 16.6 %
  fewer bits than libx265 `veryfast` by VMAF and 11.1 by SSIM on eleven excerpts, 14.1 and 11.7
  on eight others, and is ahead by both on a minute of film and on two harder clips at 0.25 to
  0.8 Mbit/s. On a low-power x86-64 machine with 4 threads it takes 0.71 to 0.96 times libx265's
  wall time to a rate, and as long as it at 1920x816 and 8 Mbit/s, so the speed rule is met with
  no room there. At a constant quantiser and 1280x544 it takes 0.68 to 0.81 times
  (`docs/benchmarks/2026-12-28-hevc-cpu-encoder-speed-two.md`). The whole job through
  `pieria transcode` is in `docs/benchmarks/2026-12-28-hevc-transcode.md`. A live stream
  (`docs/benchmarks/2026-12-30-hevc-cpu-encoder-live.md`) takes 26.5 and 32.6 % fewer bits than
  libx265 `ultrafast` by VMAF and SSIM on the twelve excerpts it was tuned on, 28.9 and 32.9 % on
  twelve others, and is ahead by both on every one. On six more at 1920x1080 it is 0.8 % behind on
  one, by SSIM. The whole job at 1920x1080 takes 0.62 to 0.77
  of the playing time on the low-power machine at 3 to 6 Mbit/s and 8 bits, and 0.80 to 0.91 at 10.
- **The excerpt from 700 seconds is 14 % worse than libx265 because of a scene cut** at its
  eighth picture. libx265 codes a key picture there and this encoder a P picture three steps
  coarser, which every picture after is predicted from. On that excerpt libx265 itself takes
  5.7 % more bits with its scene cuts off, 12.5 % more without its finer quantisers for what
  later pictures are predicted from, 4.9 % more without sample adaptive offset and 1.3 % more
  without vectors from the picture before; on the excerpt from 330 seconds those are 1.9, 7.8,
  5.1 and 3.0 %, and weighted prediction changes nothing on either. So scene cuts and quality
  for what others are predicted from come with the look ahead.
- **What comes next,** in order. The shared control's settings measured for H.264. The look
  ahead on all threads and shared with `pieria-h264enc`, with runs of B pictures by content. A
  second reference picture and transform trees. The `medium` job. Speed at the higher bit rates,
  where a low-power machine is 0 to 4 % ahead of libx265.

Why: a server without a usable GPU keeps ffmpeg for H.265 until Pieria can encode it, and the
apps ask for H.265 where devices play it, as it halves a stream's bits. An encoder of its own
keeps Pieria's code its own and under one licence. Starting from an encoder whose every picture
is known to be what decoders make, with choices measured one at a time, lets the work on bit
rate and speed be checked against unchanged bytes and a known rate-distortion curve.

Date: 2026-12-28
