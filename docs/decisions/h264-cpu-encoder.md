Decision: Pieria encodes H.264 on the processor with an encoder of its own, the crate
`pieria-h264enc`, written from ITU-T H.264's free 2024 edition and published papers, so that a
server with no usable GPU can convert video without ffmpeg. It codes I, P and B pictures at a
constant quantiser or to a bit rate, a cap and a decoder's buffer, in Rust with vector code in its
hottest loops. Finer choices follow, and the host apps keep ffmpeg until it passes the speed rule.

- **The job to match** is ffmpeg's libx264 at `-preset veryfast` with a target bit rate, a cap
  and a buffer, key pictures forced at given segment starts, 8-bit 4:2:0 output, often scaled to
  1080p or 720p, at default threads. The goal is no more wall time and no more memory than that at
  the same quality and bit rate (`speed-and-memory.md`), on x86-64 with glibc and on aarch64.
- **Sources:** ITU-T H.264 (08/2024): first through the tables and clause references `pieria-h264`
  and `pieria-gpu` already hold from it, then its own text, against which the whole encoder was
  checked (below). And papers that describe methods rather than a code base, each named where it is
  used: Sullivan and Wiegand 1998 and Wiegand et al. 2003 (choosing modes by distortion plus λ
  times bits), Sullivan and Sun 2005 (dead-zone rounding), Zhu, Lin and Chau 2002 (hexagon search),
  Meenderinck et al. 2009 (the wave of rows), Kamaci, Altunbasak and Mersereau 2005 (a picture's
  bits as a power of its quantiser's step), and Shannon 1948 (the rate of Gaussian noise at a
  distortion, which the look ahead's cost is), Wang, Bovik, Sheikh and Simoncelli 2004 and Yeo,
  Tan and Tan 2013 (SSIM, and quantisers that follow it), Yang, Zhu, Fan and Peng 2013 (how far a
  loss goes on into the pictures predicted from it), and Shoham and Gersho 1988 (bits shared so that
  the last ones mend as much everywhere). No source of x264, OpenH264, the JM
  reference software, FFmpeg or any other encoder or decoder is read, nor descriptions of their
  code. ffmpeg and libx264 are run as black boxes, to check streams and to compare with.
- **Tools used:** High profile; I, P and B pictures; all of Intra 4x4, 8x8, 16x16 and chroma
  prediction; inter partitions down to 8x8 with vectors at quarter samples, from the picture
  before, the one after or the mean of both; spatial direct prediction; the 4x4 and 8x8
  transforms chosen by macroblock; P_Skip and B_Skip; CABAC with `cabac_init_idc` 0; the
  deblocking filter at its default strength; I_PCM where levels would cost more, by squared error
  plus λ times bits, or might pass the 3200 bits a macroblock may take. An inter block whose
  levels cost more than they mend goes without.
- **Not used,** for now or for good: CAVLC, as every device the apps serve decodes CABAC in High
  profile. Interlaced coding, weighted prediction, several references, partitions under 8x8,
  scaling matrices and other formats than 8-bit 4:2:0: each costs time at this speed, or no job
  asks for it. Odd sizes are refused, as 4:2:0 cropping goes by two samples.
- **B pictures: up to three in a row, the middle one a reference for the others.** Without that
  reference, BD-rate by SSIM of all planes against libx264 was 2 points better on one clip, 4 worse
  on another and the same on a third, so it pays a little; it holds four pictures in a decoder
  instead of two, which the level written counts. A run is as long as costs the least for each
  picture by the look ahead, or up to a quarter more than a shorter one: B pictures are coded
  coarser, and leave more to the others than the look ahead's costs say. Always taking three lost
  38 % by SSIM on a pattern scrolling two thirds of a sample a picture, where every third picture is
  whole samples away.
- **A look ahead** at half the width and height: each picture's cost to predict from itself and
  from the one before, by a small search, as tasks for the same threads. Twelve pictures wait for
  it. It chooses the runs, tells scene cuts, gives the rate control its costs, and gives the
  search of the whole macroblock a vector to start from, which alone saved 2 to 9 % of bits on
  three of four clips. Each search also starts from the way the whole picture drifts, found from
  the sums of its columns and lines, as a pan of 31 samples a picture was lost without it.
- **Where the look ahead's numbers come from:** its first version took half size, blocks of 8,
  Hadamard sums and a constant of 4 a block, and had neither a source nor a measurement for any of
  them. No encoder's source was opened for it, but it resembles what libx264 is generally known to
  do, and that general knowledge can't be ruled out as where it came from. So this part was chosen
  again from this project's own measurements of how well a cost says a picture's bits
  (`docs/benchmarks/2026-12-25-h264-look-ahead.md`):
  - *Half size* is the smallest that doesn't lose accuracy; full size takes three times as long.
  - *Blocks of 8* give each macroblock its vector, and 16 did worse on some clips.
  - *The cost* is now `log2(1 + mean square / D)` a sample, from Shannon's rate of Gaussian noise.
    It says the bits of the 1080p clips a fifth better than Hadamard sums or plain differences. `D`
    is 16 for scene cuts and runs, and 64 for the bits at the middle quantiser, as 16 took a still
    scene under light noise for dear; at the coarsest quantiser it is 4096.
  - *The constant* is 1, a sixty-fourth of what one binary logarithm counts for: anything from 0 to
    4 does much the same, and it only keeps a still picture from costing nothing. 4 has no merit of
    its own.
- **A scene cut** is a picture little of which is predicted from the one before, and which differs
  from that one in kind: more is left than of that one, or it takes a quarter more or less by
  itself, or its tones differ by much more than they do within either scene. The last two are what
  tell a cut to a simpler scene. It becomes a key picture unless it lasts for one picture, as
  flashes do.
- **Rate control:** a picture's bits are modelled as its cost times a factor learnt for its role,
  falling with the quantiser as measured on the benchmark's clips. The quantiser is the one at
  which the next six seconds bring the stream back to its target: the pictures seen, more like
  them and the ones before for four seconds in all, and then the stream's usual ones; coarser if the model says the buffer wouldn't last through
  the pictures seen. At most a second and a half of overspending is made up for: what the coarsest
  quantiser itself overspent is past saving, and starved the next scene for tens of seconds
  before. It may read only the sizes of pictures eight before in coding order, or four just after
  a scene cut, and takes those between as modelled, so the bytes don't depend on the threads.
- **Quantisers within a picture:** a macroblock is coded up to 3 steps finer than its picture where
  it is smooth and up to 3 coarser where it is busy, by nine tenths of a step for each doubling of
  its variance against what is usual in the picture. SSIM divides an error by the variance of its
  block, so the same bits do more where there is little (Wang et al. 2004; Yeo, Tan and Tan 2013),
  and VMAF agreed on the benchmark's clips. B pictures are coded 3 or 5 steps coarser than P
  pictures with it, not 2 or 3. A picture that is held back to fewer bits has no finer macroblocks,
  and what its rest takes is told from the steps that holding back added, not from those of the
  macroblocks' own: with these a clip came late that a test holds, or pictures were held back
  needlessly. The numbers are in `docs/benchmarks/2026-12-26-h264-cpu-encoder-even.md`.
- **Quality goes to what others are predicted from.** What a macroblock loses is lost again where
  later ones are predicted from it. The look ahead has each macroblock's vector to the picture
  before and what that leaves, so with no search of its own it is followed back, from the twelve
  pictures waiting to the one about to be coded, how much each macroblock is predicted from. By the
  rate of Gaussian noise the share `D / (D + E)` of a loss is handed on, where `D` is what coding
  loses and `E` what the prediction leaves (Yang et al. 2013; Shannon 1948). A key or P picture is
  coded 2 steps finer for each doubling of what its loss counts for, up to 4 finer or coarser than
  usual, and a macroblock 1 step for each doubling against its picture's mean. That step and the
  one for its detail are one sum, held to its range once. Taken at 3, as the model has it, both did
  worse. It is computed on one thread from costs that don't depend on the threads, and the rate
  control counts it for the pictures ahead too, so the buffer and the target hold as before.
- **Scenes share bits.** A scene's quantiser goes four fifths of the way to that of the scenes before,
  at most 2 steps and less so as it lasts: the last bits then mend about as much in each (Shoham and
  Gersho 1988). Pictures too dear for any quantiser don't count, as one of
  the buffer's tests failed with them.
- **What follows a scene is taken to be like the stream,** not like the scene. A stream spends its
  bits best at about one quantiser (Shoham and Gersho 1988), so a hard scene may take more than its
  time's share and an easy one leaves some. The usual picture is an average over the stream, half
  forgotten after a minute, that starts from what films take. From first principles:
  - A scene that would go on for four seconds may at most bring what was overspent to a second and
    a half of the rate, which has the last word, also after scenes share bits.
  - What is in the buffer past where it would soon be full is spent, as far as less than the rate
    was: what comes in while it is full is lost.
  - It costs where a clip gets harder all along, as one of the three synthetic clips does, and spends
    less than the target on some films (`docs/benchmarks/2026-12-26-h264-cpu-encoder-sharing.md`).
- **A picture has a most it may take,** from its model, the buffer and the level (A.3.3), and the
  macroblocks still to come go coarser when those done say that it would pass it. What a row may
  know of the rows above is fixed by how far behind them it must stay, so this too is the same on
  any number of threads. The tests hold streams, noise and cuts among them, to the buffer of
  annex C; the bound isn't a proof, as a picture's last macroblocks are estimated.
- **What the rest of a picture takes** is guessed from its macroblocks that are done, and taken for
  no less than the picture it is predicted from took in the same places, down to the last row that
  has to be there. A row starts on the left and sees only macroblocks above and before it, so in a
  still scene that is mended from the top down several rows at once took the rest for as cheap as
  those, and pictures passed their limit by up to 40 %. What counts is the bits the picture before
  would have taken at its own quantiser: one that ran out left much for the next to mend. The same
  numbers say when the macroblocks done were the dear ones and the rest is cheaper, which saves a
  picture from going coarser for one costly patch. That is believed only of pictures allowed more
  than three times their modelled bits, as believing it of all let some come late.
- **A step of the quantiser** is taken to save an eighth of the bits, and at a quantiser of 13 or
  less a sixteenth: large levels lose only a bit each in six steps. With an eighth there too,
  pictures a few rows tall passed their level's bits by up to 4 %. Bins are always taken to go
  down by a sixteenth.
- **Past the coarsest quantiser** a picture still has a way to take fewer bits: λ goes on growing
  as if there were quantisers up to 75, so that blocks and at last whole macroblocks go without
  levels that mend little for their bits, and intra macroblocks keep their means alone or nothing.
  Before, a scene that needed the coarsest quantiser and more bits than came in lived on what the
  buffer held, and ran it empty if the scene before had spent that. Coding a picture again would
  not have helped, as those were at the coarsest quantiser already. How many times its estimate a
  picture really took is made up for in the next ones, and a macroblock that takes an eighth of
  what its picture has left is coded again coarser: at most 67 of 490,000 on the benchmark's clips.
- **What the buffer was tried on:** 960 pairs of synthetic scenes at 320x180, 75 pictures each. It
  never ran empty; the version before failed 230 of them, 16 of which the coarsest quantiser from
  the start would have met. Of 1,930 random clips one failed, and one of 3,000 from 160x96 to
  320x180 with 10 to 64 bits a macroblock: both at 5 and 10 bits a macroblock, where the coarsest
  quantiser from the start overspends by 18 and 425 times the buffer. Before the picture before was
  asked, five and two failed, two of those with room to spare by the coarsest quantiser. Of 4,400
  more, made after the rule was settled, one failed, with 5 bits a macroblock and noise. With
  quantisers that follow the detail one more of the 1,930 fails, at 8 bits a macroblock of black
  and white noise. That is chance: of 96 clips like it 5 fail with them and 4 without, and of 1,400
  other random ones 3 and 2.
- **What the buffer isn't promised for:** pictures under 128x96, where one macroblock is much of
  the picture. Clips failed at 28x36 with 35 and 48 bits a macroblock, and at 16x16 with 256. Nor
  streams of key pictures alone, one of which failed at 386x288 with 256 bits a macroblock and a
  buffer of a quarter of a second. `Rate::Bits` says so. No job asks for either.
- **Memory is bounded up front:** the pictures waiting, in work and kept for others to be
  predicted from may take sixteen times what the host's `Limits` allow one allocation, 1 GiB by
  default. Fewer pictures are in work at once where that is too much, and a size is refused at
  which not even one fits: by default 6144x3456 is taken and 7680x4320, which no job writes, is
  not. A picture's source goes when it is coded and its strips once no other is predicted from it,
  whether or not the host has taken its data.
- **A picture comes in one of three ways.** `push` copies it. `push_owned` keeps the caller's buffer
  and gives back one that is no longer needed, so a caller goes round with as many as the encoder
  holds. `push_shared` takes an `Arc` of something else's picture, such as a decoder's, and reads it
  there line by line, whatever lies between the lines, until it is coded. Borrowed rows wouldn't do:
  the encoder needs a picture long after `push` returns, for its look ahead and on other threads. Cb
  and Cr may lie in turns or apart, and apart spares taking them so. The memory bound counts a
  picture shared as if it were the encoder's, though its holder pays for it.
- **Forced key pictures** are the caller's to ask for, picture by picture: at given times it asks
  at the first picture shown at or after each.
- **The level** written is the lowest whose limits take the picture's size, macroblocks a second,
  pictures held, and the cap and buffer of the rate asked for. At a constant quantiser no rate is
  promised and none is counted. A level also bounds the pictures a second by themselves, to 172
  below level 6 and 300 from it (`fR` in A.3), so faster ones are refused, however small.
- **Threads: a wave of macroblock rows down each picture and across pictures,** with one slice a
  picture. A row is coded once the row above is ahead of it and the reference picture's rows its
  vectors can reach are deblocked: vectors reach at most 40 samples down, so a row waits for
  three rows more of the reference than its own. That bound is the format's, not the thread
  count's. A picture's deblocking and its entropy coding each go strictly down its rows, done by
  whichever thread brings the row they wait for, while others code rows of this picture and the
  next. The other models weighed:
  - *Several slices a picture* were measured with libx264 (`-qp 28`, 1080p): four cost up to 6 %
    more bits on a low-rate clip, eight up to 10 % and sixteen up to 15 %, at a slightly lower
    SSIM, and on 16 cores sixteen slices were slower than libx264's own frame threads on all three
    clips (0.24 to 0.30 s against 0.18 to 0.21 s).
  - *Independent segments* need a segment's pictures in memory for each thread, some 540 MB each
    at 1080p for six seconds, and a live job waits for them.
  - *One thread a picture* is what libx264 does: fast, but its peak was 510 to 560 MB at 1080p on
    16 cores and about 330 MB on 4.
  The wave costs no bits, and one more thread costs a row's working memory; a picture more is kept
  in work for every three threads.
- **A row that comes up with the one above is left,** and its thread takes other work: a row left
  before that can go on now, or else a new one. It looks some fifty times first, as the row above
  is mostly a few microseconds from its next macroblock, but not where the system has taken its
  processor, as it does whenever a decoder shares them. The row left says which macroblock of the
  one above it goes on after, eight past what it needs, and the thread that codes that one wakes
  another. So no thread ever waits inside a row, only for work, and a job that fails or is given up
  ends that one wait. Before, a row gave its processor away up to 800 times and then slept 50
  microseconds at a time: 10.7 million times in a film's minute, which took the system 3 s of
  processor time. Blocking until woken, after the same looks, takes 1 % less processor time than
  leaving rows on four cores that decode too, in the same wall time, but 7 to 9 % more wall time on
  twelve threads, as threads then stand idle beside rows they could take; sleeping takes 14 % more.
  Rows left keep their working memory: the peak on twelve threads at 1080 lines is 8 % higher. The
  rows of the pictures in work, which the memory bound counts whole, are the most there can be.
  Times are in `docs/benchmarks/2026-12-26-h264-cpu-encoder-waits.md`.
- **Threads by default:** as many as the processors the process may run on, up to twelve. On 16
  cores the wave gained in full up to eight, 5 to 10 % from ten to twelve, and nothing past that
  but processor time.
- **The same bytes** come out for the same input and settings at any thread count, and on every
  architecture: nothing a row reads depends on when it is coded. Floating point is used by the
  rate control alone, and only operations every machine rounds alike.
- **No `unsafe` outside `simd`:** a reconstructed picture is kept as one strip for each macroblock
  row, one thread's alone while it is made and never changed once others may read it. Strips have
  the picture's edges repeated beside them and are read where they lie. The first version copied
  the lines a row's vectors can reach into a window for each row, some 20 MB a picture and
  reference at 1080p, which B pictures would have doubled.
- **Vector code** by the rules of `simd.md`, NEON on aarch64 and SSE4.1 on x86-64, for the loops a
  profile put first: sums of absolute and transformed differences, the samples at half places, the
  forward transforms, the 8x8 inverse one and quantisation, and the edge filters, which were left
  out at first and then took 7 to 10 % of the time on films, where libx264's take 1 to 2. Each gives
  its twin's bits, so the streams stay as they were. The arrays it is given have fixed sizes, so no
  window over a plane is needed; one more reads a block and a place in a plane as slices, for the
  look ahead. Left in plain Rust, as each takes under 3 % of the time, or the compiler already uses
  vector instructions for it: the intra predictors, the 4x4 inverse transform and the sums of
  squares. AVX2 waits for a machine that has it to be measured on. The numbers are in
  `docs/benchmarks/2026-12-25-h264-cpu-encoder-simd.md`. Decided 2027-01-02: the sums of squares
  have an SSE4.1 kernel on x86-64, where the compiler widened each sample to 32 bits before
  subtracting and the loop took 2.2 G of a conversion's 211 G instructions
  (`docs/benchmarks/2027-01-02-h264-cpu-encoder-cycles.md`). aarch64 keeps the plain loop.
- **Trials are left out where they seldom win,** each choice measured by bits and time, slow-moving
  video first (`docs/benchmarks/2026-12-25-h264-cpu-encoder-trials.md`):
  - *Direct prediction goes without a search* where it costs at most an eighth more than it does
    left and above, if searches there found nothing better. So at most every other macroblock does:
    with more, a wrong vector was handed on and one clip took 7 to 11 % more bits.
  - *Smaller partitions* are tried where the whole one leaves enough and one quarter differs a
    quarter more than another, from the lists of the whole one's best, to half samples only.
  - *A list* whose whole vector does half as badly again as the other's isn't looked at closer.
  - *Weights:* a B macroblock other than direct is charged 4 bits for what it costs those after it,
    and an intra one in a P picture 3, which saved bits. 10 had been a guess.
  These come from this project's own counts and measurements; no encoder's source was read.
- **Quality above libx264's was traded for time.** The encoder took 3 to 15 % fewer bits
  than libx264 by VMAF on all six jobs and 1.35 to 1.65 times as long on x86-64, on more cores
  than libx264 used, so what was missing was processor time. Each tool left was taken out by itself
  and its time and bits measured (`docs/benchmarks/2026-12-25-h264-cpu-encoder-speed.md`):
  - *Smaller partitions* cost the most, 14 to 24 % of the time, for 0 to 7 % of bits. They are
    tried where the whole macroblock leaves 576 λ of transformed differences in P pictures and
    1152 in B pictures, not 72, which keeps them where they gain most.
  - *Smaller intra blocks* were tried in key pictures alone, as they gained at most half a point in
    the others on the synthetic clips. On films 8x8 ones gain 6 %, so they are tried there again,
    where inter prediction leaves 128 λ or more. That comes before smaller partitions: where those
    were tried in P pictures of films, intra won in 66 to 88 % of the cases all the same, and most
    of the search for them is now left out.
  - *Quarter samples* are looked at only where a half sample beat the whole one: 2 to 4 % of the
    time for about a point. Without any, bits rose by 4 to 16 points on four of six jobs. Of two
    halves or quarters on opposite sides, the second is left out where the first is better than what
    there was, which costs next to nothing.
  - *Both transforms, the mean of both pictures, and early skipping no earlier* stay: each costs
    more bits than its time is worth.
  - *A shorter search and four neighbours instead of eight* stay out: they saved up to 5 %, but
    a test shows moves they miss. In B pictures, which few or none are predicted from, the last
    whole-sample step looks at only those diagonal neighbours that lie next to a better one of the
    four others. That pays for part of the quantisers above.
- **Small levels of inter blocks are kept** from two thirds of a step on, as those of intra blocks
  are, and not only from five sixths: 1 to 3 % fewer bits by SSIM and 6 to 11 % by VMAF. Not at the
  coarsest quantiser, where every bit is needed elsewhere, nor in chroma, which gained nothing.
- **Speed is judged on films too,** at the rates the host app uses for them, since synthetic clips
  at higher rates hid that films took more time than libx264. What was done about it writes the
  same bytes: the edge filters above; no transform for a block whose error costs less than the
  cheapest level, which could only be thrown away again; and no transformed difference summed
  twice. Everything tried that changes the bytes lost bits on some film and stayed out. So Sintel
  takes 0.79 to 0.85 of libx264's processor time, and Big Buck Bunny 0.91 at 1080 lines but 1.08 to
  1.12 at 720. By SSIM both films took 10 to 23 % more bits than libx264's, though by VMAF at most
  6 % more. The numbers are in `docs/benchmarks/2026-12-26-h264-cpu-encoder-films.md`.
- **Quality is judged on films too.** Quality for what others are predicted from, 8x8 intra blocks
  in P and B pictures, longer runs of B pictures, small levels and shared bits together took films
  from about 21 % more bits than libx264 by SSIM to about 3 % fewer. Each constant was set on two
  films and three synthetic clips together. Scenes kept aside, coded once at the end, gained as
  much, but had been further behind and still took 5 to 17 % more. About half of
  that was how bits are shared among scenes: against libx264 at a constant quality, our constant
  quantisers take 6 and 12 % more on two of them
  (`docs/benchmarks/2026-12-26-h264-cpu-encoder-quality.md`). With what follows a scene taken to be
  like the stream, those scenes take 2 to 13 % more.
- **Timings are the mean of four layouts of the code,** as where the compiler puts functions moves
  them by 3 to 6 %, more than most changes do.
- **The look ahead samples large pictures:** from 900 macroblocks on it goes by every other one,
  checkered, and by one in eight where it only compares lengths of runs. Its costs stay within a
  few percent of the whole picture's, bits within a point.
- **The look ahead's comparisons of runs are tasks too,** not the calling thread's work: on twelve
  threads the others had stood idle for 1.0 to 2.5 s in all while it did them.
- **Exactness is checked** by reconstructing every picture in the encoder and comparing it, byte
  for byte, with what `pieria-h264` and ffmpeg decode: the tests hold 29 synthetic streams with
  ffmpeg's checksums, the fuzz target `h264_encode` decodes whatever it encodes and codes it
  again on more threads, and `bench/h264_speed.py` compares every stream it times.
- **Checked against the specification's text,** for what no decoder complains of:
  - Limits: every row of table A-1 but level 1b, which the encoder doesn't use, and High's factor
    of table A-2; sizes, pictures held, vector ranges and bits of a macroblock (A.3.2); slices,
    direct prediction by 8x8, two-way prediction, and the bits of the first and of later pictures
    (A.3.3). A macroblock has at most 8 vectors, where the strictest level allows 16 to two.
  - Parameter sets and VUI: constraint flags, cropping, timing, vector lengths, pictures reordered
    and held (7.4.2.1.1, 7.4.2.2 and E.2.1), and the pixels' shape where the caller gives one
    (`Settings::sample_aspect_ratio`, as `Extended_SAR`). HRD parameters are left out, which stands for the
    level's own largest rate and buffer (E.2.2).
  - Order: the output of C.4 was run over the headers of 257 streams, up to three B pictures in a
    row, short and long, with key pictures at scene cuts and at given times. Every picture comes
    out in order with no more held than written; `frame_num` and `idr_pic_id` follow 7.4.3.
  - Ranges of levels, vectors and their differences, `mb_qp_delta`, and the transforms' sums
    (7.4.5, 8.5.10 to 8.5.13).
- **Two things were wrong and are mended.** A picture may hold no more bins than its bytes and
  macroblocks allow (7.4.2.10), and large levels have many bins for their bits: black and white by
  turns, sample by sample, needs about 40 % of the picture as `cabac_zero_word`s at every quantiser
  from 0 to 30. Such pictures are now padded. The padding counts against the level and the buffer,
  so what holds a picture to its bits counts bins too. The levels' are counted exactly as the coder
  makes them, in the pass that estimates their bits: no size is small enough to leave out, as one
  small level in the last place of an 8x8 block has 66. They hold a picture back only once it has
  more than its bits allow, as a step of the quantiser saves fewer bins than bits and would be
  asked for twice as many. And from a quantiser of 45 on, black predicted as white could take the
  inverse transform's sums past the 16 bits a decoder may hold them in (8.5.12 and 8.5.13). Such a
  block, and no other, now goes without its last levels.
- **Not guarded:** `pic_order_cnt` passes its 32 bits after 2^30 pictures without a key picture,
  more than a year at 30 a second.
- **Pictures more than twice as wide as high may pass their level** at a constant quantiser, where
  one side is easy and the other hard. All rows are coded side by side and come to the hard part
  before any has told the others of it. Grey beside black and white by turns or noise, split at one
  to five eighths of the width, took at most 1.21 of the level at 960x96, 1.15 at 1920x128, 1.07 at
  1920x368, 1.04 at 1920x544 and 0.99 at 640x272, but 0.94 at 16:9 and narrower. Of the bins a
  fifth is held in reserve, where of the bits it is a tenth: with a tenth 1280x720 took 1.015, and
  only padded pictures pay for it. A cure for the others would have to hold every picture back
  sooner or code some again, so it stays.
- **Quality and speed are measured** by `bench/h264_speed.py` on synthetic clips against
  libx264's veryfast preset: at constant quantisers, which compares the coding tools, and with
  the host app's own command, its rate, cap, buffer, key pictures and scaling, which decides. SSIM
  and, where ffmpeg has it, VMAF are taken at the rate each really produced, as BD-rate
  (`bench/bd_rate.py`), with wall time, processor time and peak memory. The numbers are in
  `docs/benchmarks/2026-12-25-h264-cpu-encoder.md`.

Why: every H.264 encoder Pieria has is a GPU's, so a server without one keeps ffmpeg for its most
common job. The threading model comes first because it decides what may depend on what: slices
would have to be paid for in bits for good, and whole pictures in memory. Starting from an
encoder whose every picture is known to be what decoders make lets the later work on speed be
checked against unchanged bytes.

Date: 2026-12-25
