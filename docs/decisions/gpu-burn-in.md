Decision: Subtitles are burned into decoded pictures on the GPU, after the picture shader has
scaled and tone-mapped them (the order of the `subtitles` filter in an ffmpeg chain that scales
and tone-maps first), by a second compute shader on the same output planes in the same command
buffer, so the pictures still never leave the GPU between decoding and readback.

- **What is laid over:** bitmaps (`picture::burn::Bitmap`), each RGBA with its colours already
  multiplied by its alpha, a place in the output picture and an opacity, as `pieria-ass` draws
  them. A decoder asks its `picture::burn::Overlays` for the bitmaps of each picture it puts
  out, by its number among them and its size, when `Process::burn_in` names a coding; the
  command line draws an ASS script at each picture's time.
- **Colour:** a bitmap's colours are display R'G'B'. They turn into Y'CbCr with the matrix and
  range the caller names (`picture::burn::Coding`), quantised at the output's depth by BT.709's
  and BT.2100's rules, and the codes go into the output as they come. The command line names
  what the script's `YCbCr Matrix` setting says, as ffmpeg's `subtitles` filter does
  (`docs/observations/subtitle-burn-in.md`): `TV.601` and `PC.601` BT.601 in the narrow or full
  range, `TV.709` and `PC.709` BT.709 likewise, `None` the output's own matrix and range (BT.709
  narrow after tone mapping, the stream's otherwise), and BT.601's narrow range where the
  setting is missing or unknown, as for SubRip and WebVTT files, which have no script. FCC's
  matrix is taken as BT.601's and SMPTE 240M's as BT.709's, the nearest Pieria has. As in the
  picture shader, the constants (three rows of R', G', B' coefficients and the code value of
  zero, in code values of the output) are worked out on the host in 64-bit floats (`picture::burn::rows`) and given as specialization constants; the
  shader is compiled once for each output depth (`composite-8.spv`, `composite-10.spv`), as a
  storage image's format is fixed in it. Laying a premultiplied colour over a sample is then
  linear in code values: the row's dot product with the colour, plus alpha times the code value
  of zero, plus one minus alpha times the sample.
- **Chroma for 4:2:0:** each luma sample has the bitmaps laid over it in order, and a chroma
  sample is the mean of what the luma samples of its 2x2 block (those inside the picture, so odd
  sizes average fewer) make of it, each laid over the chroma sample as it was. This is coverage
  averaged over the chroma sample: a block half covered by an opaque colour takes half of it. A
  sample no bitmap covers is never written, so it keeps its exact code value.
- **Rounding:** each result is the nearest code value, clamped to the code range only, as the
  picture shader's are.
- **Uploading only what changed:** bitmaps' pixels live in an atlas, one storage buffer of
  32-bit pixels in device memory, each bitmap's rows one after another at a place of its own.
  A bitmap is known by its pixels' `Arc` (`pieria-ass` keeps an event's picture while it shows),
  and the atlas keeps a clone while the bitmap is there, so no other bitmap's pixels can take
  its address. Each picture, bitmaps the atlas holds stay where they are; those no longer shown
  leave; new ones go in the first gap that holds them, or, where none does, the atlas is packed
  afresh from its start, made larger first if their total needs it (twice as large, at least
  65,536 pixels). Only new bitmaps are uploaded.
- **Tiles:** the shader runs one workgroup of 8x8 invocations (2x2 luma samples each) for each
  16x16 tile of the box the bitmaps reach, and each tile has the list of the bitmaps that reach
  into it, in order, worked out on the host. A picture's work follows what its bitmaps cover,
  not their number times the picture.
- **Pictures in flight:** each picture's data (8 words of record for each bitmap, the tiles'
  lists) and new bitmaps go into a host-visible staging buffer of its own (one for each readback
  buffer of a decoder, which is free once its picture is handed on), and are copied into the
  device buffers at the start of the picture's command buffer. Every picture is submitted on one
  queue, so a barrier there (every earlier compute shader's reads before the copies, the copies
  before this dispatch's reads) keeps a later picture from overwriting what an earlier one still
  reads. Growing a device buffer waits for the GPU to finish everything submitted.
- **Bounds:** one picture's bitmaps may take at most `Limits::max_allocation` bytes (64 MiB by
  default), raised for large pictures to 8 bytes a pixel (two whole pictures of bitmaps, within
  2 GiB at the decoders' largest, 16,384 across and down), as may its data, with at most
  `Limits::max_elements` entries in the tiles' lists and at most 4,096 bitmaps (twice what
  `pieria-ass` shows at once). So the atlas, the data buffer and each staging buffer stay within
  twice that limit, rounded up to a power of two; the atlas and data buffer, bound whole, must
  also fit the device's `maxStorageBufferRange`. Past any of these the picture is refused with
  an error, and decoding stops: a picture put out without its subtitles would be wrong, and a
  host can run the job another way. Bitmaps whose pixels don't hold their width and height (in
  64-bit arithmetic that can't overflow) are refused; parts outside the picture are clipped on
  the host; the shader also checks every index it reads against its buffer's length. A
  processor that failed (a picture that timed out may still be running) refuses to change its
  burn-in, as that would destroy objects the GPU may still use.
- **Times on the command line:** `pieria gpu-decode --subtitles FILE [--fonts DIR]` gives each
  picture the time of its place among the pictures put out, times the stream's frame duration:
  two ticks of H.264's VUI timing, one of H.265's (or of its video parameter set's, where the
  VUI gives none), AV1's timing info where its pictures are an equal interval apart; else, for
  AV1 in IVF, IVF's timestamp of the temporal unit (one shown frame each) in IVF's time base. A
  stream with none of these is refused. Soft-telecined H.264, whose pictures last two or three
  fields as picture timing SEI messages say, is not timed by those messages: unverified, and
  likely early. The renderer works within limits raised for large pictures as the atlas's are,
  so 8K and other pictures past the defaults' 11 megapixels can be drawn.
- **Streams cut part-way in:** `--subtitle-offset SECONDS` draws on a picture at time t the
  subtitles due at t + SECONDS on the subtitles' timeline, for text and picture subtitles,
  from a file or a Matroska track alike. Picture times are as above: frame-rate timing counts
  from 0 at the first picture put out; IVF's timestamps are taken as they are, so an IVF
  stream that kept its file's timestamps needs no offset. The subtitles' timeline is a
  subtitle file's own times, or for a Matroska track its file's times less the video's first
  picture put out (`burn-in-from-matroska.md`). So for a stream whose first picture is at P in
  its file, the offset is P less that timeline's zero: P less the file's start for a subtitle
  file converted as Melete converts it (ffmpeg writes its times from the file's start), P less
  the first video picture for a track. SECONDS is digits with at most nine after a point, read
  exactly to the nanosecond; a sign, an exponent, `NaN`, infinity, more places, a value past
  an `i64` of nanoseconds (9,223,372,036.854775807 s) or the option without `--subtitles` is
  refused with exit status 2. A picture's time plus the offset past the largest time is held
  there. Only the subtitles' clock moves: no picture is dropped or retimed.
- **Melete's ffmpeg call, which this takes over:** Melete seeks with `-ss O` before `-i` and no
  `-copyts`, so ffmpeg decodes from the keyframe before O, drops the pictures before O and
  gives the filters each picture at its time in the file less the file's start and O
  (`docs/observations/subtitle-burn-in.md`). Text subtitles, converted to an ASS file with
  times from the file's start, are drawn between `setpts=PTS+O/TB` and `setpts=PTS-O/TB`, so
  on the file's timeline. Picture subtitles come from the same seeked input (`[0:N]` into
  `overlay`), moved by the same seek, so they're paired with no `setpts`. In both, the
  subtitle at T in the file is drawn on the picture at T. With Pieria, Melete hands
  `gpu-decode` a stream starting at its picture at O and `--subtitle-offset` the same `O` it
  writes into `-ss` and `setpts` (`{:.3}` seconds), for an ASS file it converted; for a
  Matroska track, O less the video's first picture's time from the file's start, which is O
  where the video starts the file. Where the stream starts at an earlier keyframe K, the
  offset is K's time instead, and the pictures before O are for the caller to drop.
- **Fonts on the command line:** `--fonts` takes the regular files in the folder that start as
  TrueType, OpenType or collection files do (`00 01 00 00`, `true`, `OTTO`, `ttcf`), whatever
  their names, as `pieria fonts` saves a video's attachments as `font{index}`: at most 1,000,
  each within `Limits::max_allocation` and all within four times it. They are read once and
  shared by every renderer. A family or character they and the video's attached fonts lack is
  looked for in the system's font folders, then drawn with Noto Sans, built in
  (`fallback-font.md`).
- **On HDR pictures:** subtitles are SDR display R'G'B'. On PQ or HLG pictures that aren't
  tone-mapped (BT.2100: BT.2020's primaries and non-constant-luminance matrix), each colour is
  placed so that SDR's full signal lands at BT.2408's HDR reference white of 203 cd/m2
  (`picture::burn::hdr`), in 64-bit floats on the host for the constants and the CPU's
  reference, as above:
  1. The script's `YCbCr Matrix` rule is kept by reading the codes it gives with BT.709's
     matrix in the range it names (narrow for `TV.*`, full for `PC.*`): the colour BT.709
     video would show for them. Only the matrix moves colours, so white stays at 203 cd/m2
     and black at 0 whatever the output's range. `None` and picture subtitles (taken as
     BT.709) leave colours as they are; a missing setting moves colours as BT.601's codes on
     BT.709 video do. The result is clamped to 0 to 1, as an SDR display shows it, so no
     subtitle passes 203 cd/m2.
  2. Display light by BT.1886's EOTF with a black of 0 (a power of 2.4), the inverse of
     tone mapping's last step (`gpu-shaders.md`), so a colour placed in HDR and tone-mapped
     back keeps its light below the EETF's knee (a test holds it to that).
  3. BT.709's primaries to BT.2020's by the 3x3 matrix worked out from both sets of primaries
     and D65 (the inverse of tone mapping's), times 203 cd/m2. BT.709's gamut lies inside
     BT.2020's, so every component stays from 0 to 203 cd/m2.
  4. PQ: SMPTE ST 2084's inverse EOTF (white 0.5807, 10-bit narrow code 573). HLG: BT.2100's
     inverse OOTF for its reference display of 1,000 cd/m2 and system gamma 1.2 (display
     light Fd of luminance Yd is scene light Fd Yd^((1 - 1.2) / 1.2), Yd from BT.2020's
     coefficients), then the OETF (white 0.7499, code 721), BT.2408's 75 % HLG reference
     level; the same display tone mapping assumes for HLG.
  5. BT.2020's matrix in the output's range, at its depth, as in step 1 of SDR's coding.

  A pixel's colour is taken out of its own alpha first (its premultiplied R'G'B' divided by
  its alpha, at most 1), placed, and multiplied by its alpha and opacity again, so the "over"
  stays linear in code values as for SDR: laid over the picture's PQ or HLG signal, chroma
  averaged over each block likewise. The command line does this where the stream's transfer
  is PQ or HLG and `--tonemap` isn't given; a stream whose matrix is neither BT.2020's
  non-constant luminance nor unsaid, or whose primaries are neither BT.2020's nor unsaid, or
  `--matrix`, is refused with exit status 4, as its pictures wouldn't be BT.2100's. In the
  library, burning into HDR output is refused unless the picture shader keeps colours (no
  tone mapping, no change of matrix).
- **Checked against:** the CPU's maths in 64-bit floats (`picture::burn::reference`), straight
  from the bitmaps rather than from the atlas and lists, which the GPU test holds every device
  to within one code value; and ffmpeg's `subtitles` filter as a black box on the same picture,
  scored with SSIM over the text (`docs/observations/subtitle-burn-in.md`).

Why: Drawing on the GPU after the picture shader keeps decoded pictures on the GPU, as the
decoder's processing does, where ffmpeg's chain brings each picture back to the CPU to draw on
it. Compositing in the output's Y'CbCr rather than converting the picture to RGB and back
touches only the samples a bitmap covers, and leaves the rest exactly as the picture shader
wrote them. Constants worked out on the host keep the shader to arithmetic the CPU reference
repeats in 64-bit floats, as the picture shader's are. Averaging what each luma sample makes of
the chroma sample is the box filter over premultiplied colour, which is linear, so a bitmap
covering part of a block tints the block in proportion and edges don't fringe. An atlas known
by `Arc` uploads a subtitle once while it shows, which is how subtitles change: a line stays for
seconds, so most pictures upload nothing. Tile lists bound the shader's work by what the
bitmaps cover, so a script with many events small or large costs the GPU no more than their
pixels. Coding colours as the script's `YCbCr Matrix` says, rather than in the output's own
Y'CbCr, matches what ffmpeg's `subtitles` filter puts out, so subtitles keep the colours Melete's
viewers see today; scripts made for VSFilter, which leave the setting out, were authored for
BT.601's codes. `--subtitle-offset` takes seconds written as Melete writes them for `-ss` and
`setpts`, so it can pass the same string; it's named for what it moves, as `gpu-decode`
neither seeks nor drops pictures, which a name like `--start` would suggest. Reading it as
decimal digits rather than a float keeps `NaN`, infinities, signs and rounding out at the
command line, and refusing a negative offset costs nothing, as a stream's first picture is
never before its subtitles' zero.

On HDR pictures, ffmpeg's `subtitles` filter and `overlay`, which Melete uses, put SDR code
values in as they are (`docs/observations/subtitle-burn-in.md`): white text at about
9,900 cd/m2 on PQ, which displays clip to their peak, and a mid grey at 93 cd/m2 rather than
38. BT.2408 places SDR's white at 203 cd/m2 when SDR and HDR are mixed, the level it gives
graphics and a white card, so subtitles sit where the picture's own white does; and as tone
mapping's white is 203 too, a subtitle colour below its knee keeps its light on the same
pictures tone-mapped. Blending
in the output's non-linear signal rather than in linear light keeps the composite as it is for
SDR: linear in code values, samples no bitmap covers exactly as the picture shader wrote them,
and chroma averaged in the same space as luma, so 4:2:0 edges don't fringe. Linear light would
instead turn every covered luma sample, with the chroma it shares with three others, through
PQ's EOTF or HLG's OOTF and back, rounding the picture under every outline and shadow. ASS and
picture subtitles are drawn for blending in SDR's non-linear signal, and PQ and HLG are
non-linear signals spaced for the eye too, so edges stay close to SDR's look: a white pixel
half covering black comes out at 9.0 cd/m2 on PQ and 25.7 on HLG, against 38.8 for the same
blend in SDR at 203 cd/m2 and 102 in linear light. Taking each colour out of its alpha before
placing it is what keeps edges right: placing the premultiplied colour (a darker grey at the
same alpha) would darken every edge twice.

Pictures processed on the processor have bitmaps laid over them there with the same maths
(`processor-scaling.md`, 2026-12-26).

Date: 2026-12-11
