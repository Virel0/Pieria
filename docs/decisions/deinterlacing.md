Decision: `transcode --deinterlace marked` makes whole pictures of the frames a stream marks as
interlaced, on the processor, before they are scaled and encoded. A crate of its own does it,
`pieria-deinterlace`, one picture out for each frame in.

- **Asked for, never by default.** Without the option fields go out woven as they are stored, as
  before, so nothing that converts today changes. A host that knows its source is interlaced gives the
  option, or gives it for every source: frames the stream says are whole pass byte for byte.
  `marked` leaves room for a later kind that doesn't trust the stream.
- **Streams that can't be interlaced keep their route**, a GPU's decoder included, as without the option.
  VC-1's sequence header says so for every picture. Of H.264 the first picture says nothing of the others,
  but a sequence parameter set with `frame_mbs_only_flag` allows no fields at all. The probe reports
  (`frames_only`) whether every set in the file's configuration record and first frame has it, as
  in `libx264`'s progressive streams. Where one doesn't, or can't be read, the stream is decoded on the
  processor. Where a later set in the stream says otherwise after all, its fields go out woven, as
  without the option: the decoder is chosen before the first picture, and reading the whole file to
  choose it would cost every conversion.
- **Which frames.** MPEG-2 says it with each frame (`progressive_frame` in a sequence that isn't
  progressive), VC-1 with its frame coding mode, MPEG-4 Part 2 for its whole sequence. H.264 says it in
  three places: fields coded as pictures, frames of macroblocks that may be fields, and the picture
  timing message, which wins where it is there. H.265 stores fields as pictures of their own,
  each half as high; those go out as they do without the option. AV1, VP8 and VP9 have no interlaced
  frames.
- **The moment of the field shown first.** Its lines are kept as they are. The other lines are made as
  they were at that moment, from the frame and the one before it. The one after it would bring
  nothing (45.81 dB without it and 45.83 dB with it, over the same clips), and would hold every
  picture back by one.
- **The methods are published ones**, each over 20 years old by now:
  - *weaving still places and filtering moving ones*, faded by the amount of movement: T. Doyle and
    M. Looymans, "Progressive scan conversion using edge information", 1990; A. M. Bock,
    "Motion-adaptive standards conversion between formats of similar field rates", 1994;
  - *low vertical detail from the field itself and high detail from the fields beside it*: M. Weston's
    three-field vertical-temporal filter at BBC Research, 1988;
  - *along an edge* rather than straight down where that matches better: Doyle and Looymans again;
  - *the median* of the lines above and below and the same line in the fields beside: M. J. J. C.
    Annegarn, T. Doyle, P. H. Frencken and D. A. van Hees, in the 1980s;
  - *finding film* by which fields match: Y. Faroudja's work of the 1980s.
  G. de Haan and E. B. Bellers, "Deinterlacing: an overview", Proceedings of the IEEE, 1998, describes
  and compares them all. No deinterlacer's code was read. As `patents.md` says, this is no legal
  advice.
- **Pieria's own numbers.** How much a sample moves is measured over five lines and three columns and
  put into one of 16 classes. Each class mixes six sums in 64ths: lines above and below, the
  same line before and after, the mean along the best edge, the median, and two that bring back the
  detail the others lose. The mixes are least squares over moving free films and stills moved by parts of a
  sample, whose lost lines are known, luma and chroma apart, rounded to integers. Two things
  are set by hand: still luma is woven whatever the fit says, and luma's two corrections count 1/32
  more, which costs 0.06 dB and brings VMAF from under `bwdif`'s to over it. Luma's last
  three classes are fitted to rolling and crawling text as well, which moves by more than nearly
  anything in the films: 0.03 to 0.12 dB less over those, and up to 5.7 dB more on text.
- **Logos.** Detail that stands still while the film moves around it, as a channel's logo does, can't be
  told from two pictures alone: a stroke of text running by may happen to match. So each luma sample of both
  fields has a count, one byte, of the pictures in a row it stood out in. It stands out where the mean of
  the two pictures is further from the lines above and below than anything in the 3 by 3 samples around it
  moved, as then no movement accounts for it; where it is over four times further, that counts twice.
  From a count of 4, so after two to four pictures, the sample is woven whatever moves around it, and
  the samples beside it aren't made from the logo's lines. This rule is Pieria's own. The numbers were chosen
  on one set of clips, with noise, MPEG-2 coding, fading and half-transparent logos among them, and
  checked on another. A lower count takes text that crawls over film for a logo: from 2 that
  comes out 2.7 to 3.6 dB under `bwdif`, and from 1 4.6 to 5.9, where it is now 0.2 to 1.2.
- **Nothing lighter or darker than what it is made from**, where luma moves little: there, sums
  that bring detail back are held between the line above, the line below and the same line woven. Chroma, and what
  moves more, gains nothing from that.
- **Film stays film.** Interlaced streams often hold film: both fields of a frame of one moment, or a
  telecine's two frames of five that mix two moments. Each tile of 32 by 16 luma samples is tried: do the fields
  comb as they are, and would the lines of the frame before fit better? A frame that fits in every tile goes
  on untouched, one that fits the frame before gets its lines, and anything else is filtered. That
  gives film back exactly, or nearly so where it is noisy. Not combing isn't proof enough: text that
  rolls by a line a field has every line look like the one beside it. So a field whose lines
  all lean to the line above, or all to the one below, where there are edges both ways and the
  picture moves, is filtered. Film's lines lean both ways about equally.
- **A picture that repeats the one before** has nothing moving from that to itself, and yet its fields
  may be of two moments. It is made from the last picture that differs, and so comes out as the
  one it repeats did. It counts as a repeat where no tile is more than five steps a sample from the
  one before, and that one at least four times further from the one before it: coding leaves
  repeats a little apart, and what moves slowly does so steadily. After three repeats it is taken to
  stand still, and woven: a title that stays on the screen gets all its lines after a sixth of a second.
  A repeat says nothing of what stands still, so it isn't counted for logos.
- **Segments don't depend on where a run starts.** The first interlaced picture of each segment is made
  from the one after it, not the one before, which a run from there doesn't have at hand. Where that
  only repeats it, both wait for the next, up to three of them. So a run
  with `--from` makes the same pictures as a whole one, and a cut between segments never mixes two
  sides. A segment's only picture is made from itself alone. A change of size or depth starts anew.
  The counts for logos start anew with each segment too, or a run from there would differ. The price is that
  a logo's thinnest strokes are filtered, not woven, in the first two to four pictures of each.
- **Scene cuts need nothing of their own**: everything moves there, and that class uses the
  frame's own lines.
- **On the processor only, for now.** With the option, every stream that may be interlaced is decoded
  there under `--api auto`, and the pictures are scaled there too, then handed to any encoder at 8
  bits. `--api vulkan`, `vaapi` or `nvdec` with it is refused (status 4, or 2 where the pair was refused
  already). `gpu-decode`, whose processing is the GPU's, doesn't take it (status 2). `trickplay`
  does without: its pictures are small enough that several lines make up each one put out.
- **Integers, with vector code** under `simd.md`'s rules for 8 bits, for SSE4.1 and NEON, held to its
  twins byte for byte by tests and the `deinterlace` fuzz target. Pictures of 10 bits have the plain
  code alone: interlaced ones are rare outside studios.
- **A line at a time, from where the decoder has the picture** (Decided 2027-01-02): for H.264 of 8 bits
  the decoder's picture and the one beside it are kept, not copied. The scaler asks for the rows it filters.
  The kept field's are lent to it out of the decoder's memory, and the missing ones are made then, into
  room for as many as an output row is made of. Each thread does both for its part of the picture, so one
  start of threads does for two steps, and what is made is read while it is in the caches. Where parts
  overlap, each counts for itself what stands still in its lines. A picture that isn't scaled is made whole
  straight into the encoder's buffer. Other codecs' pictures, and those with a change of colours or 10 bits,
  are made whole first as before, and come out the same.
- **On two threads from four processors on** and one for every four where that is more, at most four, and
  no more than one for each 524,288 luma samples; scaling has as many where pictures are made whole
  first (`processor-scaling.md`). So a television or DVD picture is made on the thread that hands it on.
  Every count makes the same pictures.

Why: old television and DVDs are interlaced, and on today's screens woven fields comb wherever
something moves. A host's conversions of them needed ffmpeg's `bwdif` for that alone.

What was measured is in `docs/benchmarks/2027-01-01-deinterlacing.md`, and what reading pictures where they
lie gained in `docs/benchmarks/2027-01-02-deinterlacing-in-place.md`.

**Not within the speed rule yet** (`speed-and-memory.md`): interlaced H.264 at 1920x1080 scaled to 720
rows takes 1.14 of ffmpeg's time on a low-power x86-64 machine, in half its memory, as decoding such
frames takes the processor longer. Since then it takes 7 % less, which wasn't timed against
ffmpeg again. Until it is within the rule, that conversion isn't taken over from
ffmpeg, and the option being there doesn't say it is. 576i MPEG-2, and 1080i kept at its size, are within it.

Date: 2027-01-01
