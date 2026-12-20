# DTS LBR (DTS Express), as observed

ETSI TS 102 114 v1.6.1 clause 9 describes LBR, the low bit rate coding of DTS Express, but its
pseudo-code has broken loops and leaves out whole steps (listed at the end). This records what
was settled against a real stream and ffmpeg 9.0.2's decoder, run as a black box, and what
DTS's patent adds. It is the groundwork for a decoder; `pieria-dts` decodes the tonal part,
grid 1's noise in subbands 2 to 31, the time samples of subbands 0 to 5 with their LPC and
those of the second time samples chunk so far, and its frames stay incomplete
(`docs/decisions/dts-lbr.md`).

The material: one real DTS Express track of about 13 seconds, kept outside the repository;
ffmpeg's output for it and for copies edited in place (chunk IDs renamed, checksums broken);
copies whose frame chunks were rewritten to hold crafted chunks, and streams written from
scratch; scripts that read only those files, the specification's tables and ffmpeg's output.
FFmpeg's
source wasn't read. The model that wrote this may have met descriptions of ffmpeg's LBR decoder
in its training; nothing below rests on that, and each statement comes with the measurement
that backs it.

## The stream

- Each DTS-HD substream frame holds one LBR asset: the header of table 9-1 (`ucFmtInfoCode` 2,
  `nLBRSampleRateCode` 12 for 48 kHz, version 0x0800, `nLBRCompressedFlags` 0x36: LFE present,
  stereo downmix present, band limit "none"), then one LBR frame chunk with a checksum (ID 0x84,
  a standard chunk), then zero padding. A frame is 4,096 samples.
- The checksum is the 16-bit sum of the frame chunk's three header bytes and its data, the two
  checksum bytes left out. It matches in all 151 frames.
- The speaker mask names 5.1, but the residual chunks are numbered for four channel pairs, the
  last of them a single channel: seven coded channels, the embedded stereo downmix that
  `LBR_FLAG_STEREO_DOWNMIX` announces and the 5.1 channels. The children of each frame chunk come
  in this order: embedded channel sets (0x0b), LFE (0x0a), grid 1 for each pair (0x30 to 0x33),
  tonal scale factors (0x0e), the five tonal groups with scale factors (0x17 to 0x1b), high
  resolution grids (0x40 to 0x43), time samples 1 (0x50 to 0x53) and time samples 2 (0x60 to
  0x63), then a null chunk of length 0 and zeros to the end. Some residual chunks are missing
  from some frames: grid 1 of pair 0 from 40 frames, time samples 2 of pair 0 from 100.

## Bit order

Inside the frame chunk, fields are read least significant bit first: bits are taken from each
byte's lowest bit up, and a field of several bits has its first bit as its lowest. Two checks
settle it:

- **LFE continuity.** The LFE chunk starts each frame with the predicted value the encoder had
  reached (9.6.5.2, "read at the start of each frame to ensure frame-drop tolerance"). Read this
  way, it equals the last sample decoded from the frame before at all 150 frame boundaries, to
  within 4.2e-5; read most significant bit first, the two differ by up to 1.51.
- **Empty tonal groups.** The five tonal group chunks of the 101 frames without tones hold one
  byte each, and read this way each decodes to nothing but "next position" codes that step
  exactly through its group's positions (see below).

## Index-hopping codes

Tables 9-58 to 9-60 are binary trees, as table 9-18 walks them: starting at row 1, a row whose A
is 0xFF is a leaf whose value is B − 1; at any other row a 0 bit goes to the next row and a 1 bit
jumps B rows on. Read so, all 13 columns are complete prefix codes (their code lengths' Kraft sum
is exactly 1). Rows 14 to 17 of the `dPH` column are never reached. The last column of table
9-59, headed `rsdAmp` a second time, is the distance code `rsdAppx` of table 9-29: a unary code
for distances 1 to 5 with an escape.

A leaf with B = 0 is an escape. After it, 3 bits give a count n, and the value is in the next
n + 1 bits. Table 9-18 says n + 4. With n + 4, only 1,166 of the first 1,727 grid 1 bands read
from the 564 grid 1 chunks end at their eighth value, and 561 run past it. With n + 1, all 5,076
bands (nine in each chunk) end exactly at the eighth.

## Grid 1

Table 9-29 holds once the escape is read as above: each band has a first value (`fstRsdAmp`),
then pairs of a distance (`rsdAppx` + 1) and a change (`rsdAmp`: an odd code v adds (v + 1) / 2,
an even one subtracts v / 2) until the eighth value. At 48 kHz a chunk has nine bands (2 to 10,
table 9-23's `ScalefactorToGrid1`) followed by grid 3 averages (`avgG3` − 16): table 9-23 has
29, for subbands 4 to 32, but ffmpeg's decoder reads 28, as its stereo part shows (below). A
silent band
is a first value of 0 and one distance of 7, coded through the escape, with no change. Values
reach 49 in loud frames, many through the escape, yet a band's first value differs from the band
below's by 1 in the median and by at most 10, which a misread escape wouldn't give.

After the averages, a stereo pair's chunk has the partial stereo grid (table 9-23), measured for
the first pair below ("Grid 1's stereo part"). Read after 29 averages, as here first, it ran into
codes no encoder would choose; after 28 it doesn't. The single channel's chunk (pair 3) runs out during the averages in 88 frames, which the scalable
format allows (9.4.2.6) but which wasn't checked further.

## LFE

Tables 9-36 and 9-37 hold as printed for 16-bit input: 16 bits of initial predicted value with
its sign in the top bit, 8 bits of step index, then 64 codes of 4 bits, four to each of the 16
subframes, from 35-byte chunks.

## High resolution grids

Each chunk starts with the quantizer profile byte, then 64 fields of 4 bits: LPC reflection
codes for subbands 0 and 1, both channels, both halves of the frame, 8 each (table 9-31). Over
all frames, 8 is the most common code of each of the 8 coefficients, and the first coefficient's
codes spread widest (1 to 12, the others within 4 to 12): the pattern reflection coefficients of
decreasing size give. What the codes and the rest of the chunk hold is settled below, under
"Subbands 0 and 1".

## Tonal groups

Chunk group k (1 to 5, the shortest base functions first) is read with `prsDist[5 − k]` and has
16 >> (k − 1) positions in the frame. A frequency difference of 0 moves to the next position, 1
moves 8 positions on, and more places a tone (difference − 2) past the one before; the group
ends when its positions are used up. Every empty group chunk in the stream reads so. The fields
of each tone are settled below, under "The tonal part"; read so, all 755 group chunks of the
real track end within a byte of their length.

## ffmpeg's decoder

- For this stream it gives two channels at 48 kHz: the embedded stereo downmix, though it warns
  "Embedded LBR stereo downmix is not implemented" for every such stream.
- Its output depends on pair 0's residual chunks and the tonal chunks only. With the residual
  chunks of pairs 1 to 3, the embedded channel sets chunk or the LFE chunk renamed to a reserved
  ID (checksums recomputed), its output is bit for bit the same.
- It doesn't check the checksum: with the stored checksum of every frame damaged, its output is
  bit for bit the same.
- Its output is a tonal part plus a residual part, as 9.6.1 says. With the tonal chunks renamed,
  and with pair 0's residual chunks renamed, the two outputs add up to the full output within
  1.5e-7. With both renamed only a floor is left (peak 2.4e-8): noise at grid 1's lowest level, below.
  55 of the 151 frames have tonal output.

## The tonal part

Measured on streams made from the real track's frames with each frame chunk rewritten to hold
only crafted tonal chunks (scale factors, ID 0x0e, and groups, 0x17 to 0x1b), and on the
crafted stream `crates/pieria-dts/tests/files/lbr-tonal.dtshd`. A stream of the same frames
with no chunks at all decodes to a floor of at most 2.4e-8, the same on both channels; it was
subtracted, and what is left is linear in the tones. Each statement below held for every tone
tried to within float rounding (residual energy at most 3e-14 of the signal's) unless it says
otherwise. Group g is 0 for the shortest base functions, 4 for the longest.

- **Frequency.** A position's first tone counts its frequency `Freq` from 1, and each tone adds 1
  after it, as table 9-17 says. Code 3 of `prsDist` steps 3, where `fstAmp` prints 4, and an
  escaped `prsDist` value is a code index, read on as the others. A tone sounds at
  `Freq` · 48,000 / (512 · 2^g) Hz.
- **Time.** A tone at position p of a frame starts 2,816 + 256 · 2^g · p samples after the
  frame's first: the 11-subframe shift of table 9-13. It lasts 512 · 2^g samples, so the longest
  run two frames on.
- **Fields.** After the frequency come the main channel in 3 bits, its amplitude code
  (`tnlScf`), its phase in 3 bits, then for every other coded channel in order a presence bit
  and, where set, an amplitude below the main one's (`dAmp`) and a phase difference. 3 bits and
  one presence bit for each other channel held with 5, 6 and 7 coded channels (the header's
  speaker mask changed to 3, 4 and 5 full-band channels, plus the embedded downmix's 2); a main
  index of 7 takes 7 presence bits. Any other count makes ffmpeg drop the group. Channels 0 and 1
  are the output's left and right; tones on the others are read and not heard.
- **Phase difference code.** Table 9-59's `dPH` column isn't the code: by brute force over all
  bit strings of 2 to 7 bits, the code is `01` 0, `00` 1, `11` 7, `1000` 2, `1001` 6, `1011` 3,
  `10100` 5, `101010` 4 and `101011` an escape (3 bits n, then n + 1 bits). A secondary channel's
  phase is the main phase less the value, modulo 8; its amplitude code is the main one's less
  `dAmp`'s value, whose code and escape table 9-59 gives right.
- **Scale factors.** The amplitude code adds scale factor `FreqToSf[min(Freq >> (3 + g), 31)]`
  of the frame's scale factors chunk (table 9-17 prints `Freq >> (7 − g)`), and all six are 0 in
  a frame without the chunk; none carries over.
- **Amplitudes.** Code q gives no tone at 0 or below, 0.3744617 at 1, 19/32 · 2^((q − 2)/2) from
  2 to 55, and no tone above 55, that tone alone; all times 2^−25 at the output's full scale of 1.
  Table 9-41 prints rounded values up to 2 % off and stops at 46.
- **Synthesis.** Tones are synthesized into spectra of 128 lines, one every 128 samples (table
  9-19 says 256 lines), as 9.6.2.3.3 prints, with these changes: `Phase` weighs 32, not 64, and
  there is no `+ (xFreq >> 1)` term. A base function takes 4 · 2^g spectra, spectrum s weighted
  by `wavSynEnvelope[((s + 1) << (4 − g)) − 1]`; table 9-43's coefficients hold to their 5
  decimals. Lines below 0 fold onto line −k − 1 without the sign change 9.6.2.3.3 describes, and
  are left out where `xFreq` is 0. The transform is y[n] = Σ X[k] cos(π/128 (n + 64.5)(k + ½))
  for n from 0 to 255, which takes `CurPhase` + 64 in place of `CurPhase`; then a window and
  overlap-add.
- **Window.** The window isn't table 9-51's: fitted by least squares over 60 tones of all
  groups, it has 0 at both ends, is 14 % below the table's near them and 0.14 % above 1 in its
  middle, and w[n]² + w[n + 128]² runs from 0.984 to 1.003, so it doesn't reconstruct perfectly.
  Its two halves agree to 5.5e-8; `crates/pieria-dts/src/lbr/synthesis/coefficients.rs` holds
  it. No formula for it was found.
- **Damage.** A group chunk cut short keeps the tones before the cut, but ffmpeg reads on past
  the chunk's end ("Tonal group chunk too short") into data that depend on the frames before, and
  what it adds after the cut, in that frame and the next, couldn't be reproduced. A tone whose
  `xFreq` is above 122, so that its lines reach past 127, gives output that depends on the tones
  around it ("Invalid spectral line offset" above 124); it wasn't reproduced either. Pieria keeps
  the tones before a cut and leaves out lines past 122.

Checked: with its residual, LFE and embedded channel set chunks removed, the real track decodes
in Pieria to within 2.4e-7 of ffmpeg on both channels over all 151 frames (peaks 0.32 and 0.35),
and the crafted stream to within 2e-8, but 1.9e-6 on a tone of peak 6.7.

## The residual part: noise and grid 1

Measured on streams made from the real track's frames with each frame chunk rewritten to hold
only a crafted grid 1 chunk for pair 0 (ID 0x30), and on the crafted stream
`crates/pieria-dts/tests/files/lbr-noise.dtshd`. ffmpeg's output was taken apart again: a
block-banded least-squares fit through the tonal part's transform and window gives each
128-sample step's 128 lines, and the subband stage below turns lines 4b to 4b + 3 back into
subband b's samples.

- **Subband stage.** Each subband's 128 samples in a frame go through 8-point MDCTs, one every 4
  samples: block j of a frame takes samples 4(j − 1) to 4j + 3, the first 4 from the frame
  before, windowed by table 9-34, X[k] = Σ w[n] x[n] cos(π/4 (n + 2.5)(k + ½)); its 4
  coefficients are lines 4b to 4b + 3 of spectrum j. Fitted over 33 blocks of subband 2, this
  convention leaves 1.8e-17 of the energy where the 5 others tried leave 2e-3 to 4e-2. Subbands
  2 to 9 invert to their samples with a residual energy of 1e-14 of theirs, so they don't
  mix; the aliasing cancellation of 9.6.4 shows only higher up (below).
- **Noise generator.** Where time samples are missing, each sample is s / 2^31, s being the
  state of the generator s ← 1,103,515,245 · s + 12,345 modulo 2^32 read as a signed 32-bit
  number. It starts from s = 1 when the decoder starts and runs on from frame to frame. Each
  frame draws 7,680 values: 128 for each of subbands 2 to 31 of the first channel in order, then
  3,840 more, which are heard in neither output channel. Recovered from the floor of a stream
  without chunks: three consecutive samples of subband 5 fix the state, and the 128 samples of
  each of subbands 2 to 9 in each of the first 10 frames then match the generator's values to
  a residual energy of at most 8e-14. One step back from the first sample is state 1.
  Subbands 0 and 1 get no noise. Both output channels get the same.
- **Grid 1 values.** Each band's 8 values hold for 16 samples each. Between a band's first
  value v and the next coded one, d values on and changed by c, value k is v + c · k / d with
  the division truncated toward zero; checked against values changing up, down and in steps
  of 1 to 7. A distance that runs past the eighth value ends the chunk: the values read so far
  stay and all others are 0, the averages included.
- **Chunks cut short.** ffmpeg reads a band's value (a first value, a distance or a change, each
  with its escape) only while 20 bits or more of the chunk are left; with fewer the chunk ends
  there, as above. A change is applied once read, so a pair whose change ends with fewer than 20
  bits after it is still applied. Found on 146 cuts at every byte of 30 layouts of one band and
  47 random chunks of 5 bands cut at random bytes, all of which it explains; a threshold of 19
  bits misses 21 of them and one of 21 bits 19. The averages are
  read without that check, on past the chunk's end: there the reader's position stops 8 bits
  past the end, and every code read from then on starts there, taking its bits from the bytes
  that follow the chunk in the frame chunk. Past the end of a chunk followed by chunk 0x7e of 30
  bytes, the averages read 15 (code `01`, from the length byte 0x1e) one after another;
  followed by chunk 0x7d of 5 bytes, 14 (`10`, from 0x05); followed by a standard chunk, 13
  (`0000`, from its length's high byte 0); and what the following chunk holds after its header
  doesn't count. Checked on 37 frames of random grid 1 chunks cut at random bytes and followed
  by random chunks: the model reproduces ffmpeg's subband lines to a residual energy of 3e-14
  of theirs. Past the frame chunk's end the bytes ffmpeg would see weren't measured; Pieria
  reads zeros there.
- **No chunk.** In a frame without a grid 1 chunk for the first pair, ffmpeg's floor is the
  noise of a grid 1 chunk at level 0 throughout: taken so, the frame before three cut frames
  above accounts for what spills into them to a residual energy of 2.4e-14. Pieria adds it so:
  the frames of `lbr-tonal.dtshd` that hold the floor alone (RMS 4.4e-9) match ffmpeg's to
  8e-15, and the frame without grid 1 in `lbr-stereo.dtshd` to 9.3e-10.
- **Grid 1 to subbands.** Chunk band 0 scales subband 2, band 1 subband 3, band 2 subbands 4 and
  5, and bands 3 to 8 subbands 6, 9, 13, 18, 24 and 31. A subband k above one of these, in a gap
  of n subbands to the next, takes ((128 − w) · a + w · b) >> 7 of the two bands' levels a and b,
  with w = round(128 k / n): subbands 7 and 8 take (85 · a + 43 · b) >> 7 and (43 · a + 85 · b)
  >> 7, which held for all 110 pairs of bands 3 and 4 measured (a model with weights 2/3 and 1/3
  fails on 14 of them). Measured for subbands 10 to 31 with each subband alone audible (the others
  silenced through their averages) under 6 settings of bands 4 to 8: all 132 levels match, where
  weights truncated rather than rounded miss 8 and a linear share of the change truncated toward
  zero misses 56. Then each subband s from 4 on has its grid 3 average less 16 taken from its
  level (average s − 4). Table 9-44's weights aren't what ffmpeg applies.
- **Levels.** A level dequantizes with the tonal amplitudes (level 2 at 19/32, 3 dB a level up,
  level 1 at 0.3744617), with level 0 at 2^−2.25 of level 2's, which the tonal part leaves out.
  Levels above 55 give silence. Measured for levels 0 to 60 and 70, to 1e-7.
- **Bytes.** Grid 1's values, the averages less 16 and the levels are kept modulo 256: a band
  that falls 10 below 5 stands at 251, which subtracting an average of 200 brings back to 51; a
  band at 250 with an average of −16 gives level 10; a band rising from 250 by 10 reaches 4; and
  a band below 0 next to one at 33 gives subband 25 level (110 · 33 + 18 · 247) >> 7, less its
  average. A level is heard only from 0 to 55, so a value below 0 without such a wrap is
  silent, as before. Checked on 39 frames of random grid 1 chunks (values 0 to 55, changes of
  up to 12, averages −16 to 24), whose subband lines match the model to a residual energy of
  3e-14 of theirs.
- **Scale.** A level's amplitude scales subband 2's noise by 0.069 384 86, subband 3's by twice
  that, subband 4's by three times and subbands 5 to 9 by four times (0.277 539 44). These hold
  for streams whose scaled bit rate (`nScaledBitRate`) over their full-band channels, rounded
  down, is 32,000 or more; below, the scale falls linearly to 0.85 of it at 14,000 and stays
  there. Measured at 29 rates and 4 speaker masks: the original bit rate and the LFE don't
  count, and a rate 1 below a multiple of 5 with five channels gives the scale of 4 below it.
- **Subbands from 10 on.** Their sample i is the generator's value for it times its scale,
  half of subband 5's (0.277 539 44 at full rate), times 1 + 0.098125 · g · (|u2| + 2 |u3| +
  3 |u4| + 4 |u5|), uk being sample i's generator value in subband k and g the scale's share for
  the bit rate above (1 at 32,000 a channel and more, 0.85 at 14,000 and less). The values of
  subbands 2 to 5 count whatever their own levels, silent or not. Measured with one subband at
  a time audible: the model leaves a residual energy of at most 1.6e-14 of each subband's in
  subbands 10 to 31, under 10 settings of the lower bands, the averages and the subband's
  own level, and the weight's
  ratio to the first term is 0.098125 to within 8e-8; at bit rates of 25,600 and 12,800 a
  channel it is 0.09289 and 0.08341, g times 0.098125. The noise's mean scale is so about 0.745
  of subband 5's, the 2.95/4 seen before.
- **Aliasing cancellation.** Between subbands i and i + 1 for i from 12 to 30, the subband
  stage exchanges lines as 9.6.4 describes, with one sign changed: with a = AL1 · x3 and
  b = AL1 · y0, x3 being line 3 of subband i and y0 line 0 of subband i + 1, x3 becomes
  x3 + b − a and y0 becomes y0 − b − a (9.6.4 prints y0 + b + a); lines 2 and 1 likewise with
  AL2. With one subband audible, its lines 0 and 3 keep 1 − AL1 of their value and pass AL1 to
  the touching line of the neighbour below or above, with the signs above; subbands 10 and 11
  pass none, and subband 12 passes to 13 but not to 11. The tonal part's lines aren't touched:
  the crafted stream below puts tones in lines 65 to 110 with grid 1 under them and matches.

Checked: `lbr-noise.dtshd`, grid 1 in bands 0 to 3 with averages, time changes, levels past 55
and below 0, a tone and a broken chunk, decodes in Pieria to within 3e-7 of ffmpeg on both
channels (peak 1.22), the floor ffmpeg adds in frames without grid 1 (at most 2.4e-8) included.
Streams of the real track's frames with grid 1 in band 0 alone at levels 0 to 49, or changing
within the frame, decode to within 2.4e-8 of ffmpeg in every frame. `lbr-high.dtshd`, grid 1
in every frame: all bands flat, changing, wrapping as bytes, at level 0, loud and under tones,
decodes in Pieria to within 1.9e-6 of ffmpeg (RMS up to 1), every sample within 1e-6 of its
value plus its 256-sample block's RMS; the stream of 39 random grid 1 frames, to within 1.2e-6
(RMS up to 0.42). The real track as a whole is still 3.4 dB from ffmpeg's output (the
difference holds 46 % of its energy): its time samples and high resolution grids aren't
decoded.

## Time samples in subbands 2 to 5

Measured on streams of the real track's frames rewritten to hold a grid 1 chunk at a known
level, a high resolution grid chunk (ID 0x40) holding only its quantizer profile byte and 32
bytes of LPC codes 8, and a crafted first time samples chunk (ID 0x50), and on the crafted
stream `crates/pieria-dts/tests/files/lbr-samples.dtshd`. Each subband's 128 samples were taken
back from ffmpeg's output with the subband stage above and divided by the level's amplitude.

- **Layout.** The chunk holds 64 bits of LPC codes for subband 2, then subbands 2 to 5 of the
  pair's first channel only, in order. Before subband 4 comes grid 2's first band, 8 groups of a
  bit and, where it is set, 8 values. Before each of subbands 4 and 5 come 8 grid 3 values, one
  for each 16 samples. Then each subband has its stereo byte (table 9-28's `nSubbandMidSide`),
  its coding method bit and its samples. Placing known samples after fields of each length in
  crafted chunks, and finding them back at every bit offset, found each of these lengths. The
  stereo byte changes nothing heard while the second channel isn't coded: 12 values tried.
- **What the chunk needs.** ffmpeg reads it only with a grid 1 chunk and a high resolution grid
  chunk in the frame: without the profile the chunk is left out, and without grid 1 the noise
  is drawn for every sample, 512 more draws in a frame of four whole subbands. A chunk of the LPC
  codes alone gives noise in all four subbands. The LPC codes change subband 2's samples (below);
  codes 8, which all 151 frames of the real track hold, leave them as they are.
- **Quantizers.** Table 9-24's formula, in integers or not (no profile tells them apart), gives
  each subband's quantizer from the profile's steepness and overall level, but the profile's
  low 3 bits, `maxSB`, take subbands 2 to 5 to other subbands' quantizers, not as table 9-24's
  `QLevels[maxSB] = QLevels[0]` says: for `maxSB` 0 to 7 they take those of subbands
  (2, 3, 4, 5), (2, 3, 4, 5), (0, 2, 4, 5), (3, 0, 4, 5), (5, 3, 0, 4), (2, 5, 3, 0),
  (2, 6, 5, 3) and (2, 6, 5, 4). Measured on all 256 profiles from the values of random
  samples: each of the 1,024 quantizers fits exactly one such subband index.
- **Samples.** The method bit is read for every quantizer, and tells only 3 levels apart.
  2 levels: a bit each, 1 for +0.47, 8 at a time. 3 levels: with method 0, 5 samples to a byte,
  the first the most significant base-3 digit, a byte of 243 or more giving 5 samples at 0;
  with method 1, `0` for 0, `10` for −0.645 and `11` for +0.645. 5 levels: 3 to 7 bits, the
  first the most significant base-5 digit, 125 or more giving 3 at 0, whatever the method.
  8 levels: table 9-28's `nCodeVal` read as a code, each code taking the bits that tell it
  apart: `10` 2, `11` 3, `000` 1, `010` 4, `011` 0, `0010` 5, `00110` 6, `001110` 7 and
  `001111` 4 again (levels of table 9-46). 16 levels: 4 bits each. The values are tables 9-45 to
  9-50's. Checked on 128 random samples for each quantizer and method; the decoded values
  match to 2.4e-7.
- **Scale.** A sample is its value times 2^−1.5 times its level's amplitude (that of the noise,
  above), whatever the bit rate: measured at scaled rates of 32,000 to 251,624 to 1e-6. Its
  level is grid 1's less, from subband 4 on, grid 2's value for its 2 samples (subbands 4 to 9,
  noise included) and its grid 3 value less 16 for its 16 samples, as bytes. Checked at levels 1
  to 4 and 30: a level below 0 is silent and level 0 has the noise's level 0 amplitude.
- **Grids 2 and 3.** Grid 2's code is `11` 0, `01` 1, `00` 2, `100` 3, `1010` 4, `10110` 5, and
  `10111` then `1` 6, `01` 7, `001` 8, `0001` 9, `000000` 10, `000011` 11, `0000010` 12,
  `0000011` 16, `00001010` 14, `00001001` 17, `000010000` 18, `000010001` 13, `000010110` 15,
  and `000010111`, then 3 bits n and the value in n + 1 bits. Grid 3's is `1` 16, `01` 15, `000`
  17, `0010` 14, `00110` 18, and `00111` then `0` 13, `11` 19, `100` 12, `1011` 20, `10100` 11,
  `101011` 21, `1010100` 10, and `1010101`, then n and n + 1 bits. Found by trying every tail of
  6 bits after each escape, and of 6 or 7 more after the prefixes that needed them, with known
  samples after them; the values read through n were 1, 5, 20 and 25. Table 9-27 and 9-30's
  chains of comparisons don't read so.
- **Noise.** The generator draws only for the samples not read: a subband cut short draws for
  its samples from the cut on, in order, and the second channel's 3,840 draws are all made.
  From subband 10 on, the noise's shape takes subbands 2 to 5's samples before their levels:
  the noise values times their share of the noise scale, or the time samples' values times
  2^−1.5, each over the noise scale's quarter (5.0956 times a time sample's value), whatever the
  bit rate: measured with subband 2 held at one of 4 values, residual energy at most 5e-12.
- **Running out.** A code is read only while as many bits are left in the chunk as its longest
  takes: 4 for 16 levels, 6 for 8, 2 for coded 3 levels, and a whole pack or group of 8 2-level
  bits. Its padding bits count: the last byte's zeros give one more 16-level sample at −1.3125.
  The stereo byte is read only with 20 bits or more left, and a subband's method bit only with
  20 or more left after it; with fewer the chunk's reading ends, grids 2 and 3 included: with 27
  bits left at subband 3 it holds nothing and grid 2's bits after it change nothing, with 28 it
  holds 9 samples of 2 bits.

Checked: `lbr-samples.dtshd`, each quantizer, method and `maxSB` the stream tries, grids 2 and
3 through their escapes, packs past the last value, chunks cut within a subband and at a
subband's start, a chunk without profile and one without grid 1, decodes in Pieria to within
2.8e-8 of ffmpeg (frame RMS up to 6e-3), the floor ffmpeg adds without grid 1 included. And
`lbr-edges.dtshd`, 32 frames under 4 overall levels at which any two of subbands 0 to 7 have
other quantizers, each with every `maxSB`, 4 frames under profiles of steepness 1 to 3 (0x6a,
0x92, 0xd6 and 0xda, under which a steepness weight of any whole number from 0 to 120 but 40
gives one of subbands 2 to 5 another quantizer), then chunks ending with 1 bit left in 3-level
codes, 5 and 6 left in 8-level codes, and 20, 27 and 28 left where subband 3 starts, decodes to
within 1.2e-9 of ffmpeg (RMS 4.7e-4). The real
track with each frame's grid 1 chunk ended after its averages (the stereo part removed), its
high resolution grid chunk after the LPC codes and its first time samples chunk as it is decodes
to within 1e-7 of ffmpeg over all 151 frames (peak 0.15). The whole real track is still 3.4 dB
from ffmpeg's output: subbands 0 and 1, the second time samples chunk and the stereo part aren't
decoded.

## Subband 2's LPC

Measured on streams of the real track's frames rewritten as above, with subband 2's samples at
16 levels and known, the LPC codes set, and the subband's samples taken back from each output
channel; and on the crafted stream `crates/pieria-dts/tests/files/lbr-lpc.dtshd`.

- **Filter.** The first channel's 8 codes (the chunk's first 32 bits) give reflection
  coefficients k1 to k8, and the subband's samples y go through the all-pole filter
  y[n] = x[n] + Σ a_k y[n − k], k from 1 to 8, the a_k from the step-up recursion
  a_j ← a_j − k_i · a_(i − j), a_i = k_i, for i from 1 to 8. A single code other than 8 at place
  i gives a filter with lag i alone: fitting 8 lags to the samples from the 24th on, in 32 such
  frames (4 codes at each place), leaves a residual energy of at most 2e-14 and the other lags
  within 3e-7 of 0. With codes at two places (16 frames) and at all eight (4 frames), the fitted
  a_k match the recursion with this sign to within 7e-7, and with the other sign are off by 0.7
  to 4.7.
- **Codes.** Code c gives k = sin((8 − c) · π / 17) up to 8 and sin((8 − c) · π / 15) above it:
  measured on each of the 16 codes, to within 4e-8 (code 0 gives 0.995 734 16, code 15
  −0.994 521 92).
- **Where.** The filter runs on the samples after their levels: with grid 1's first band rising
  from level 20 within the frame, ffmpeg's samples match filtering the scaled samples to 9e-7 and
  scaling the filtered ones to 0.21. It runs on the samples read and the noise after a cut
  alike, but only in a frame where subband 2's samples are read: in frames whose chunk ends
  before them (codes alone, or with 16 bits after the stereo byte), nothing is filtered.
- **When.** A frame's codes take over from its 16th sample, and its first 16 samples are filtered
  with the frame before's codes; where the frame before read no codes (no chunk, a chunk without
  a profile, or fewer than 32 bits), with none, which leaves them as they are. Codes
  read in a frame whose samples aren't read still count for the next frame's first 16 samples.
  The filter's memory runs on from frame to frame through unfiltered frames. Checked with 4
  kinds of frame between a frame of codes 4 and one of codes 8.
- **Channels.** Only the left output channel is filtered: the right channel's subband 2 holds
  the samples as read. The chunk's second 32 bits, the second channel's codes, change neither
  channel. The noise shape of subbands 10 and
  up takes subband 2's samples before the filter.
- **Form.** With three code sets taking turns frame by frame (drift estimates, below, of 5e-7 to
  4e-6), the direct form above with the frame's set taking over at its 16th sample matches
  ffmpeg's subband 2 to 1.5e-6 of its RMS; a lattice filter with the same reflection
  coefficients misses by 1.0, and the direct form with the set taking over at sample 0 by 0.98.
- **Rounding.** For filters with poles near the unit circle the two decoders' outputs drift
  apart, to a level that holds over hundreds of frames and grows with the filter's
  conditioning: with every code the same, 1e-4 of the frame's RMS for codes 2 and 12, 1e-3 for
  13, 1.5e-2 for 1 and 0.24 for 14. The drift is single precision's rounding, carried on by the
  filter. Pieria with the filter in double precision follows the exact filter, and ffmpeg is
  0.35 to 9.7 times as far from it as Pieria in single precision is, over all 26 code sets
  compared (6.8e-3, 2.4e-4, 8.1e-4 and 0.35 for codes 1, 2, 13 and 14), so ffmpeg's output
  there is its own rounding, not the exact filter's. Of the single precision arithmetic tried
  (40 variants: the coefficients from single or double precision, the recursion with or without
  fused multiply-adds, the products summed from either end, onto the sample or apart, with or
  without fused multiply-adds), the recursion in single precision with fused multiply-adds
  comes closest: over 26 runs of 12 frames (uniform and mixed codes 4 to 12, subband 2 and
  subbands 0 and 1), 73 of 312 frames fall outside the LPC test's tolerance against 180 with
  the coefficients rounded from double precision; how the products are then summed changes it
  by less (57 to 73). None matches bit for bit, which would need ffmpeg's exact arithmetic
  from the levels on, which the output doesn't give away. This ffmpeg build runs on a processor
  with fused multiply-adds; one built without them would round otherwise.
- **Coefficients.** Past the drift limit two sets tell the recursions apart, as whether a
  filter decays or grows depends on its coefficients alone. With each step of the recursion a
  fused multiply-add, codes 15, 12, 14, 14, 0, 0, 0, 2 give a filter whose free response decays
  (0.9997 a frame, simulated in double precision on the single precision coefficients) and
  codes 15, 14, 1, 0, 1, 0, 0, 2 one that grows (1.13 a frame); with each product rounded before
  its subtraction, the first grows (1.25) and the second decays (0.95). Given a frame of samples
  at level 1, then frames whose samples are silent (grid 1 at 60), ffmpeg's left channel decays
  from an RMS of 9.1e-4 to 2e-7 over 16 frames under the first set and grows from 3.6e-3 to
  4.8e-2 over 24 under the second, as Pieria's does with fused multiply-adds (within a factor of
  2.4 frame by frame) and not without (1.2e-1 and 2.7e-5 at the end). Codes 0, which diverge in
  every variant, grow 181 times a frame in ffmpeg over 14 frames, against 176.5 in the simulation
  with fused multiply-adds and 264 without. Within the drift limit the difference is smaller but
  shows: over 8 streams of 22 random sets, 6 frames each, the worst frame taken as matching used
  0.70 of the LPC test's tolerance either way, but with products rounded apart 1.34 of it; and
  over 6 streams of 14 changes from a set past the limit (drift 1e-6 to 1e-3, 3 frames) to one
  within it (7 frames), the error carried on through the frames taken as matching used up to 0.57
  of the tolerance with fused multiply-adds and 3.6 times it without.
- **Drift estimate.** 2^−24 · Σ |a_k| · √(Σ h_n²), h being the filter's impulse response over
  1,024 samples, follows the distance between the decoders: over 119 random code sets of 12
  frames each, the distance (the median of the last six frames) is 0.10 to 11 times the
  estimate, 1.3 in the median, where both stay finite. Against the LPC test's tolerance, with
  the recursion as above: over 1,584 frames (every uniform code and 56 random sets, 11 frames
  each, in subband 2 and in subbands 0 and 1), the first frame outside it came at an estimate
  of 1.2e-6; under 3e-7 the worst frame used 0.62 of it, and 0.65 in 24 runs of 40 frames at
  1e-7 to 3e-7. With the coefficients rounded from double precision the first came at 3.2e-7
  (every code 6). With every code the same, the estimate is under 3e-7 for codes 7, 8 and 9
  only. The real track's 1,208 code sets are all under 7.8e-7, 61 of them over 3e-7.
- **Carried error.** A frame's error sounds on through the filter's memory: 4 frames of codes
  14 then codes 7 missed ffmpeg by 636 times the tolerance in the fourth frame of codes 7 and 7
  times in the fifth; codes 1, or a set of codes 12 to 15, before codes 7 by up to 1.3 times in
  the fourth. The
  distance between Pieria's samples and the exact filter's, run in double precision, follows
  this: over 4,032 frames of 288 runs whose sets change part way, a limit of 1e-2 of the
  samples' RMS on it, with the drift limit and the reach below, let no frame outside the
  tolerance through.
- **Divergence.** Some filters stable in exact arithmetic diverge in single precision: with
  every code 15 in a high resolution grid chunk at profile 0x3f, ffmpeg's output passes 1e8
  of RMS in the first frame and is NaN from the fourth; with every code 0, it grows about 200
  times a frame, to 6e19 in the eighth. After 3 frames of codes 15 (finite, up to 2e24), codes
  8 bring ffmpeg back in the second frame; after 6 (NaN), they don't, as 0 times NaN stays NaN:
  ffmpeg's output stays NaN until a frame whose samples aren't filtered (no chunk, or codes
  alone), and for up to 2 frames after the last frame its filter gave NaN in. Pieria
  in single precision may stay finite where ffmpeg diverges: 6 frames of sets with a drift
  estimate over 1 didn't pass 16 in Pieria.
- **Unstable sets.** Pieria takes a set whose drift estimate passes 1 as diverging, in case
  ffmpeg's filter diverged where Pieria's doesn't. No measurement tells that rule from its
  absence. ffmpeg's coefficients are Pieria's (above), so its filter grows only where Pieria's
  does, at about the same rate, and its memory reaches NaN only by growing past single
  precision's 3.4e38, long after Pieria's samples have passed 16, which counts as diverging on
  its own. Measured with a build without the rule: over 6 streams of 11 sets past drift 1 (8
  frames each at levels 0 to 55, then 5 frames of codes 8) and 7 runs of sets chosen to stay
  within 16 in Pieria, it took 7 frames more as matching, all within 0.34 of the LPC test's
  tolerance of ffmpeg's output, and none outside it. The rule only keeps frames that match
  incomplete.
- **No printed values.** The specification prints no coefficients for the codes: 9.6.3.5 names
  the steps (the codes, their conversion to the direct form, the filter) and table 9-31 only
  reads the 4-bit codes; none of the tables in 9.9 is for LPC, and DTS's patent doesn't cover
  it. Each code's single precision coefficient is its sine rounded to the nearest: with one
  code at the first place, a filter of lag 1 alone, over 40 frames, it misses ffmpeg's subband
  2 by 4.7e-7 of the RMS for code 0 and one unit in the last place either side of it by
  1.1e-5; 3.3e-7 against 7.3e-6 for code 15, 1.9e-7 against 1.1e-6 for code 1, and likewise,
  with smaller margins, for codes 2 to 5 and 11 to 14. Codes 6, 7, 9 and 10 change the output
  by less than the measurement's floor, 1.2e-7.
- **Arithmetic not found.** The rounding can't be matched in part: a model of Pieria's own
  arithmetic finds Pieria's subband 2 with every code 2 to within 8.6e-8 of its RMS, and one
  unit in the last place on any input sample puts it 1.5e-6 or more away. Against ffmpeg, none
  of 864 combinations (4 ways of computing the 16 levels, 8 orders of applying their scale, 3
  recursions, 9 sums of the products) comes nearer than 9.2e-5 with every code 2. With codes 0
  and 15 at two places, whose recursion rounds alike in every variant, and the samples silent
  after a known state, none of the 18 orders of summing the three products in single
  precision, with or without fused multiply-adds, nor a filter memory in double precision,
  comes nearer than 1.9e-6. ffmpeg's levels are closer to table 9-45's decimals rounded to
  single precision than to Pieria's computed ones: 1.14e-7 against 1.45e-7 with codes 8.
- **Another build.** ffmpeg n9.1 built by GCC for x86-64, without fused multiply-adds, decodes
  `lbr-drift.dtshd` as this build does to within 0.15 of the LPC test's tolerance in its frames
  of codes 8 and within 0.61 in the frames of the set just past the limit and of codes 6. In
  frames 62 to 65 and 72 to 75, which Pieria takes as matching and decodes within 0.50 of this
  build, the two builds differ by 0.76 to 2.53 times the tolerance; in frames 56 to 71 by up to
  35.6 times, against 5.05 for Pieria; in the first frame of codes 14 by 5,200 times, against
  1,000. The other committed LBR files decode alike in both builds, to 1.4e-7 of the RMS.
  Matching ffmpeg's decoder there depends on how it was built.
- **The limits, measured again.** Over 1,200 runs of 12 frames in subband 2 and in subbands 0
  and 1, half with one random set of drift 2e-7 to 1.2e-6 throughout and half with 3 frames of
  a set past 1e-6 before it, frames 1 to 11 against ffmpeg's decode: with a drift limit of 3e-7
  and a carried error limit of 1e-4, 957 frames of the first kind are taken as matching, one of
  them at 1.01 times the LPC test's tolerance, and 508 of the second, 18 of them (in 7 runs)
  outside it, the worst at 30.9 times: error carried on from the set past the limit, while
  Pieria's own samples stray from the exact filter's by 1.2e-5 of their RMS, under the 1e-4
  allowed. A carried error limit of 2e-6 leaves the frame at 1.01, which strays by 6.1e-7; one
  of 6e-7 leaves none outside, the worst at 0.73, with 564 frames of the first kind and 225 of
  the second taken as matching. On 800 runs more, from other random sets, 6e-7 left none
  outside either (0.69 at worst), where 2e-6 let one through at 3.08 times the tolerance. A drift limit raised to 5e-7 takes 2,959 frames of the first kind, 3 outside
  the tolerance (worst 1.18), and to 7e-7, 4,697 with 26 outside (worst 2.11). On the real
  track, with a carried error limit of 1e-4, 75 of the 76 frames not taken as matching are
  within the tolerance its comparison in the decision uses (1e-6 of each sample plus its
  block's RMS, plus 3e-8); drift limits of 5e-7, 7e-7 and 8e-7 would take 134, 145 and 151
  frames, the last including frame 107 at 1.35 times that tolerance, and up to 7e-7 frame 13
  stays the first not taken. Carried error limits of 1e-5, 3e-6, 1e-6 and 6e-7 take 73, 72, 69
  and 61.

Checked: `lbr-lpc.dtshd`, every code at its own place in consecutive frames, codes at two and
eight places, codes read without samples, 32 bits of codes alone, a frame without a chunk, a cut
within the samples, the second channel's codes and grid 1 changing, decodes in Pieria to within
1.9e-6 of each sample plus its block's RMS of ffmpeg on both channels (frame RMS up to 1e-3).
The crafted stream `crates/pieria-dts/tests/files/lbr-drift.dtshd` (runs of sets past the drift
limit, carried error, divergence and the frames after it) decodes in Pieria to within the LPC
test's tolerance of ffmpeg in every frame Pieria took as matching under those limits (7 of 91;
49 are within the audibility bound, below), and its runs of the
two sets above decay and grow as ffmpeg's, each frame's RMS within a factor of 4 of ffmpeg's.
The crafted stream `crates/pieria-dts/tests/files/lbr-carried.dtshd` (4 runs of 3 frames of a set
past the drift limit, then 9 of a set within it, in subband 2 and in subbands 0 and 1) decodes
within the tolerance in every frame Pieria took as matching under those limits (3 of 53, at most
0.35 of it; 35 are within the audibility bound, below); with a carried error limit of 1e-4, 28
were taken, 11 of them outside it (up to 9.23 times).

## Subbands 0 and 1

Measured on streams of the real track's frames rewritten to hold a grid 1 chunk at level 30 and
a crafted high resolution grid chunk, without a first time samples chunk, subbands 0 and 1
taken back from each output channel; on the crafted stream
`crates/pieria-dts/tests/files/lbr-low.dtshd`; and on the real track.

- **Layout.** After the quantizer profile byte come 8 sets of 8 LPC codes, each read where 32
  bits or more are left: subband 0's first channel for each half of the frame, its second
  channel's, then subband 1's likewise. Then for each subband its stereo byte (read with 20 bits
  or more left) and each channel's method bit and samples, as in the first time samples chunk:
  the first channel's are the left output's, the second channel's the right's. Then a band of
  scale factors (table 9-29) for subband 0's first and second channel and subband 1's, read as
  grid 1's bands are: each value only with 20 bits or more left, the values not read 0. Known
  samples written so are found in each channel's subband to a residual energy of 1e-14; with 8
  bits after the last band, only its first value is read, with 16 all of it.
- **Quantizers.** Subbands 0 and 1 take the quantizers that table 9-24's formula gives
  subbands (0, 1), (1, 0), (3, 1), (1, 2), (1, 2), (1, 2), (1, 2) and (1, 2) for `maxSB` 0 to 7.
  Found by reading random bits under each quantizer for 32 profiles (overall levels 0, 3, 6 and
  7) and keeping the one that gives ffmpeg's samples, and checked on all 256 profiles with
  crafted samples: all match.
- **Levels.** A channel's sample is its value times 2^−1.5 times the amplitude of its band's
  value for its 16 samples, as grid 1's levels give it: checked at levels 0, 1, 2, 20, 24, 28,
  32 and 55; 56 is silent. Grid 1's chunk and grids 2 and 3 don't count.
- **Stereo.** Bit i of a subband's stereo byte, the lowest first, makes samples 16 · i to
  16 · i + 15 of the left channel (a + b) / 2 and of the right (a − b) / 2, a and b being the
  two channels' samples after their levels: checked with 12 values and with the channels at
  other levels (to within 2e-7; taking the levels after the sum misses by 0.6).
- **LPC.** Each set's codes give a filter as subband 2's do. The first half's set filters
  samples 16 to 79, the second half's samples 80 to the next frame's 15th; the frame's first 16
  samples take the frame before's second half's. Each channel takes its own sets, after the
  stereo matrix: filtering before it misses by 0.9. A channel is filtered only in a frame where
  its samples are read.
- **Missing samples.** Samples not read are 0. A channel cut short draws a noise value for each
  sample not read, which isn't heard, before subband 2's draws (cut after 41 samples, subband 2's
  noise starts 87 values on); a channel not read at all draws none.
- **Grid 1.** Unlike the first time samples chunk, these subbands are decoded in a frame without
  a grid 1 chunk.

Checked: `lbr-low.dtshd`, each `maxSB` under 4 levels, every LPC set, stereo bytes over LPC and
levels changing within the frame, a chunk cut within the samples and one of 3 code sets, a frame
without grid 1, scale factors cut short and past a band's eighth value, a chunk at profile 0 that
ends 20 bits after subband 1's stereo byte starts (the byte is read, nothing after it; reading it
only with 21 bits left reads 6 samples of subband 1 instead, and misses ffmpeg by 1.4 times the
frame's RMS), decodes in Pieria to
within 1.2e-9 of ffmpeg (frame RMS up to 5.1e-4), but 1.7e-8 in the frame without grid 1 and the
next, where ffmpeg adds its floor. The real track with each frame's grid 1 chunk ended after its
averages and its second time samples chunks removed, high resolution grid chunks as they are,
decodes to within 3.3e-7 of ffmpeg over all 151 frames (128 dB from the difference); the whole
real track is now 12.8 dB from ffmpeg's output: the second time samples chunk and the stereo
part aren't decoded.

## The second time samples chunk

Measured on streams of the real track's frames rewritten to hold a grid 1 chunk at level 30, a
high resolution grid chunk of a quantizer profile and LPC codes 8, a first time samples chunk of
8 bytes of LPC codes 8 and a crafted second time samples chunk (ID 0x60), each subband taken
back from the output channels; on draws of the noise generator, counted as the offset of the
generator's values in a later frame without chunks; on the real track; and on the crafted
streams `crates/pieria-dts/tests/files/lbr-second.dtshd`, `lbr-second-24.dtshd` and
`lbr-second-32.dtshd`.

- **Layout.** The chunk starts with grid 2's second and third bands, one channel each: 8 groups
  of a bit and, where it is set, 8 values, as in the first chunk. Then come up to 12 entries,
  table 9-28's loop over positions 6 to 17 (`nMaxMonoSubband` is 18). Each entry has a 5-bit
  subband index, grid 3's 8 values for that subband, a stereo byte, the coding method bit and
  the samples of the pair's first channel, which land in that subband of both output channels.
  Known samples in 4 layouts of 12 entries were found in their subbands to a residual energy of
  2e-14, and a 13th entry wasn't found.
- **Indices.** An index below 6 is subband 6: samples given indices 0, 3 and 6 land there. Where
  an index comes again, its grid 3 values aren't read again and its samples replace the earlier
  ones; the earlier samples aren't heard and draw no noise. Checked on 5 layouts with repeats,
  in which every later entry was found once the repeat was written without grid 3 values.
- **Grid 3.** Grid 3's values of a subband are read once a frame. An entry before position 12
  has its subband's unless already read; the entry at position 12 is preceded instead by those
  of every subband from 4 up to `G3AvgOnlyStartSB` not read yet in the frame, in order, the
  first chunk's subbands 4 and 5 included; entries from position 13 on have none. The entry at
  position 12 was found after 14, 16, 19 and 14 sets of values for 4 layouts, as this counts,
  and with subbands 4 and 5 read by a whole first chunk, only where the block left them out;
  values set apart for each subband changed that subband's level by their value less 16.
  Each value is read only while 20 bits or more are left, and the reading ends there, the values
  not read at no change: in 2 frames of the real track, values read with 23 bits left or more
  apply and those with 18 or fewer don't. Crafted chunks of subband 7's values in the first entry
  set the edge: a value of 10 as the sixth with exactly 20 bits left applies, as the fifth with
  19 it doesn't; and in the entry at position 12, the fourth subband's first value with 20 bits
  left applies.
- **Room for an entry.** An entry is read only with 28 bits or more left at its index; with fewer
  the reading ends. It shows in the grid 3 values right after the index, which otherwise need 20:
  a subband's first value of 10 with exactly 23 bits left applies and with 22 doesn't, both in the
  first entry (subband 7) and in the entry at position 12 (subband 4's, the first of its block).
  An entry's samples need more than 28 bits anyway: the stereo byte and the coding method bit
  take 20 each.
- **`G3AvgOnlyStartSB`.** It is table 9-20's: 32 subbands times 16, 18 or 24 kHz over 24 kHz,
  truncated, 21, 24 or 32, by the original bit rate (table 9-1's `nLBRBitRate`) against 100 and
  176 times 500 + 250 for each full-band channel. Measured by the number of sets before the
  entry at position 12: at 174,999 and 175,000 bit/s and 307,999 and 308,000 with 5 full-band
  channels, 149,999 and 150,000 with 4 (2 speaker masks, with and without LFE) and 124,999 and
  125,000 with 3. The scaled bit rate doesn't count.
- **Quantizers.** An entry takes its position's quantizer, not its subband's: with the two
  differing under 3 profiles, samples coded at the position's quantizer were found and those at
  the subband's weren't. Positions 6 and 7 take, for `maxSB` 0 to 7, the quantizers table 9-24's
  formula gives subbands 6, 6, 6, 6, 6, 4, 0, 0 and 7, 7, 7, 7, 7, 6, 4, 3: found from the values
  of random samples under each of the 256 profiles, each fitting one quantizer to a residual
  energy of 1e-14. Positions 8 and 9 take their own: it fits 118 and 116 of the 128 profiles
  of `maxSB` 4 to 7, and no quantizer fits the rest, whose random bits read on into later
  entries.
- **Grid 2.** The second band's values, one for each 2 samples, take their level away from
  subbands 10 to 17, the third band's from subbands 18 to 31, noise included: a group of 3s
  lowered subbands 10 to 12's first 16 samples by 3 levels and left subbands 7 and 9 as they
  were.
- **What the chunk needs.** ffmpeg reads it only with grid 1, the high resolution grid chunk and
  a first time samples chunk in the frame: without any one of them, an entry's samples weren't
  found.
- **After the entries.** Table 9-25 goes on with the second channel's grid 1 and grid 2 and its
  time samples; ffmpeg's decoder reads none of it. With random bits after 12 entries (60 to 1,800
  of them, 30 frames under each of 2 profiles and 12 under each of 2 more), its output was bit
  for bit the same as with none, and the noise generator drew as many values. In 21 of the real
  track's 151 frames the chunk holds 39 to 572 bits after its 12 entries. A whole 13th entry
  after 12, of subband 20, not coded otherwise, or of subband 9, coded before, isn't read either.
- **Running out.** The stereo byte and the method bit are read as in the first chunk (20 bits or
  more left) and the samples as in the first chunk. 128 chunks cut at random within 4 bytes
  before to 5 bytes after an entry's index, stereo byte or method bit, under random profiles,
  indices and stereo bytes, decode as these rules say.
- **Noise.** A subband whose samples were read in part draws noise for the rest as it is read,
  before the frame's draws for the subbands not coded: a chunk ending one 8-level sample short
  moved subband 2's noise one value on, and a chunk cut 8 samples into subband 10 left that
  subband's last 120 samples at the frame's first 120 values. Those values take the full noise
  scale (0.277 539 44 times their level's amplitude, to 4e-8), without the shape the noise of
  subbands from 10 on has.

Checked: `lbr-second.dtshd`, all 12 entries with grid 2's bands and grid 3 through their
escapes, after a whole first chunk and after LPC codes alone, indices below 6 and repeated, each
`maxSB` under 4 levels and steepnesses that give positions 0 to 7 other quantizers, 2, 3 and 5
levels, chunks cut within a subband's samples, within the grid 3 values before position 12 and
within a subband's, and after a first chunk cut short, a 13th entry after 12, and grid 3 values
with 19, 20, 22 and 23 bits left as above, decodes in Pieria to within 1.2e-6 of
each sample plus its block's RMS of ffmpeg on both channels (frame RMS up to 0.011), but 2.6e-8
in its frame without grid 1 and the next, where ffmpeg adds its floor; `lbr-second-24.dtshd`
and `lbr-second-32.dtshd`, at bit rates that set `G3AvgOnlyStartSB` to 24 and 32, to within
1.1e-6. The real track with each frame's grid 1 chunk ended after its averages decodes to
within 3.1e-7 of ffmpeg over all 151 frames (129 dB from the difference), against 3.3e-7
without its second time samples chunks before; the whole real track is still 14.8 dB from
ffmpeg's output: grid 1's stereo part isn't decoded.

## Grid 1's stereo part

Measured on streams of the real track's frames rewritten to hold a crafted grid 1 chunk for the
first pair at level 30 and nothing else, each test frame after one without grid 1, each subband
of each output channel taken back from the output and divided, sample by sample, by the same
frame decoded without the stereo part; on the real track; and on the crafted stream
`crates/pieria-dts/tests/files/lbr-stereo.dtshd`.

- **Layout.** After the 28th average come table 9-23's `nMin` for each channel, 4 bits each, then
  64 `stGrid` codes (table 9-60 as printed): for each group of 4 subbands from subband 2 (the
  last, 30 and 31), the left channel's 4 points, then the right's. Single codes set apart in
  each of the 64 places changed one group, channel and point each, in that order, the earliest
  point first. Read after 29 averages, the first field had seemed to take only 2 bits.
- **Gains.** A point's index is its code plus its channel's `nMin`, and its gain a power of
  2^(1/4) by index from 0: 0, 0, 1, −1, 3, −3, 5, −5 and so on to 19, −19 at 20 and 21, then 23,
  −23, 27, −27, 31, −31, 35, −35, 39, −39, 39 and −43 at 22 to 33: the gains of codes 0 to 23
  under several `nMin`, each a power of 2^(1/4) to the measurement's precision, the same at levels
  10, 30 and 45. Past 33 ffmpeg's gains are 1 at 34, 2^−22.85 at 35 and 1 from 36 to 66: values
  read from past its table, so Pieria takes a frame with an index past 33 as not matching.
- **Where.** Each channel's residual samples from subband 2 to 31 take their group's gain, time
  samples and noise alike, after grid 1's levels; the noise's shape from subband 10 on is taken
  from the samples before the gains. Subbands 0 and 1 don't.
- **In time.** A point's gain is reached at the end of its 32 samples, from the point before (the
  frame before's last for the first), linearly in amplitude: at sample 16 of a frame starting at
  7 and reaching 15 quarter steps the gain is 12.29.
- **When.** ffmpeg's decoder reads the part only with 8 bits or more left after the averages: with
  2, 4, 6 or 7 left, the next frame's gains start at 1, as after a frame without the part. It
  reads the codes on past the chunk's end as it reads grid 1's averages, and the frame takes the
  gains only if the last code ends within the chunk, its padding bits included: one ending
  exactly at the end applies, one bit past doesn't. A part that doesn't apply leaves the frame at
  gain 1 but its last points, read so, are the next frame's start: after a part whose chunk held
  34 of its codes, the next frame started from those codes' gains and from `0000` (3) for the
  codes read past the end, where zeros follow. A frame without grid 1, or whose grid 1 runs out within its bands or
  averages, leaves the next frame starting at 1.
- **Sign.** In a frame where the part applies, the right channel's samples of a subband with a
  stereo byte (both time samples chunks) change sign in each 16 samples whose bit is set, lowest
  bit first, the rest of a subband read in part included: on the real track, subband 3's
  byte 33 flipped its samples 0 to 15 and 80 to 95. Without the part, the bytes change nothing.

Checked: `lbr-stereo.dtshd`, every index from 0 to 33 on both channels, ramps from frame to frame,
no part, parts ending at and a bit past the chunk's end, 7 and 8 bits after the averages, both
time samples chunks with their stereo bytes, with and without a part, no grid 1 chunk and one cut
within its bands, decodes in Pieria to within 1e-6 of each sample plus its block's RMS of
ffmpeg's on both channels, plus 3e-8 for the floor ffmpeg adds in its frame without grid 1. The
real track, whole, decodes to within that of ffmpeg in 150 of its 151 frames, 129 dB from the
difference; frame 107 is 2.7e-7 off a sample of 0.27 (1.35 times the allowance) and frame 106
1.08 times it, single precision's rounding.

## The audibility bound

Measured on the real track; on the committed crafted streams; on 6,700 randomized runs written
by the crate's own writer, decoded by two builds of ffmpeg (9.0.2 for arm64 with fused
multiply-adds, the reference, and n9.1 built by GCC for x86-64 without); and on the 2,000 runs
of "The limits, measured again", decoded by the arm64 build. A step is one step of 16-bit PCM,
2^−15 of a full scale of 1; a frame's difference is the largest of its samples' on both channels.
A run's first frame isn't counted.

The 6,700 runs and their measurement are in the repository, in
`crates/pieria-dts/src/lbr/tests/runs.rs`, as two ignored tests. With a build of ffmpeg at hand:

```sh
mkdir runs
PIERIA_LBR_RUNS="$PWD/runs" cargo test --release -p pieria-dts --lib write_runs -- --ignored
mkdir runs/arm64 && cd runs/arm64    # one folder for each build, named after it
for f in ../*.dtshd; do
    ffmpeg -v error -f dts -i "$f" -f f32le "$(basename "$f" .dtshd).f32"
done
cd ../..
PIERIA_LBR_RUNS="$PWD/runs" cargo test --release -p pieria-dts --lib measure_runs -- \
    --ignored --nocapture
```

The second test prints, for each build's folder, the figures of "The runs" and "The factor"
below and the largest difference over the spread, and fails if a frame taken as complete is a
step or more from a build's decode. The decodes take 2.8 GB for each build. The real track and
the 2,000 earlier runs, which are built on its container, aren't in the repository, so their
figures can't be made again from it.

- **The real track.** Pieria's decode is within 2.98e-7 of ffmpeg's in all 151 frames (0.0098
  of a step; the median frame 1.7e-10), at a peak of 0.43. That is the transforms' rounding: the
  largest spread (below) of a frame is 6.3e-8. 127 frames are within one step of 24-bit PCM
  (1.19e-7) and 24 aren't, the first of them frame 13; frame 22, complete under the limits
  before, is 2.68e-7 off. All are within 2^−19.
- **Spread.** Pieria runs each LPC filter in single precision with the coefficients of the
  recursion in fused multiply-adds, again with those of the recursion that rounds each product
  (its products summed from the far end), and in double precision. A frame's spread is the sum,
  over the five syntheses, of the most either single precision run strays from the double
  precision one, and a frame counts the largest spread of itself and the 2 frames before. A
  frame's difference from ffmpeg's decode, less 2e-6 of its peak and 3e-8 for the transforms, is
  at most 12.7 times that spread against the arm64 build and 8.9 times against the x86-64 build
  among frames with a spread under 1e-4 and a difference of 0.05 of a step or more, and within
  0.96 and 4.1 times it in 99 of 100 frames with a spread. Past a spread of 1, where filters
  grow towards divergence, one frame of the x86-64 build was 186 times it away.
  The first run alone doesn't cover the x86-64 build: its distance from the exact filter is
  exceeded up to 8,000 times, and 12 times in 1 frame of 100.
- **The runs.** 4,800 runs of 12 frames: an eighth each of one set of drift 2e-7 to 1.2e-6 in
  subband 2 and in subbands 0 and 1, the same after 3 frames of a set of 1e-6 to 1e-3, sets of
  any drift up to 100 changing every 1 to 4 frames at a level of 5 to 55 (subband 2, subbands 0
  and 1, both), and a set under 8e-7 new in each frame for both at levels 20 to 49. 400 runs of
  40 frames, sets of any drift held 4 to 20 frames. 1,500 runs of 12 frames with the filtered
  subbands at levels 25 to 55 over noise at level 8, where the LPC syntheses decide: 84,900
  frames in all, 45,037 of them within a step of the arm64 build and 43,028 of the x86-64 build.
- **The factor.** A frame is taken as within the bound where 2e-6 of its peak, 3e-8 and a factor
  times its spread sum to no more than a step. Frames taken, and those of them past a step
  from the arm64 and the x86-64 build:

  | Factor | Taken | Past, arm64 | Past, x86-64 | Worst taken, steps |
  |---|---|---|---|---|
  | 1 | 41,984 | 9 | 392 | 5.41 |
  | 4 | 40,373 | 2 | 14 | 2.88 |
  | 16 | 38,600 | 0 | 0 | 0.29 |
  | 32 | 37,685 | 0 | 0 | 0.19 |
  | 64 | 36,387 | 0 | 0 | 0.10 |
  | 128 | 35,049 | 0 | 0 | 0.06 |

  The limits before took 1,943 of these frames. Of the 22,000 frames of the 2,000 earlier
  runs, 21,977 are within a step of the arm64 build; a factor of 64 takes 20,636, none past a
  step (the worst at 0.035), where the limits before took 1,324; factors of 1 to 128 take 21,810
  to 20,276, none past a step.
- **Other bounds.** With a factor of 64, a bound of 2^−19 takes 122 of the real track's frames
  and one of 2^−23 (one step of 24-bit PCM) 78, none past its bound, and both leave frame 13 as
  the first not taken.
- **The crafted streams.** With a factor of 64 every frame of the committed streams is taken
  but 42 of `lbr-drift.dtshd`'s 91, 18 of `lbr-carried.dtshd`'s 53 and 26 of `lbr-bound.dtshd`'s
  37. The frames taken of the streams before `lbr-bound.dtshd` are within 0.0625 of a step of
  the arm64 build (1.9e-6, at peaks of 4.1 and 6.7 in `lbr-high.dtshd` and `lbr-tonal.dtshd`)
  and 0.078 of the x86-64 build.
- **The probe stream.** `lbr-bound.dtshd` comes with both builds' whole decodes, so that its
  test compares every sample. Its 11 frames taken are within 0.17 of a step of both builds.
  Its first frames repeat the run above with the largest difference for its spread, with the
  noise one level lower: frame 3 is 2.85 steps from the arm64 build and 2.0 from the x86-64
  build, and is taken with a factor of 4. Codes 13 in subband 2 are 2.2 to 3.4 steps from the
  arm64 build and 11.3 to 11.8 from the x86-64 build at level 30 (frames 9 to 11), and within
  0.01 at level 4. A set in subbands 0 and 1 whose two recursions give coefficients that differ
  much (frames 16 to 20) is 0.009 to 0.48 of a step from the arm64 build and 0.89 to 69 steps
  from the x86-64 build. Codes 2 in subband 2 at level 34 (frames 24 to 26) are 0.70 to 0.93 of
  a step from the arm64 build and 1.7 to 3.7 steps from the x86-64 build. The loudest frames
  the writer makes, every level at 55, peak at 10 to 13 times full scale: with codes 8 they
  are 0.16 and 0.17 of a step from both builds and taken (frames 30 and 31); with codes 7 they
  are 0.13 to 0.20 off and not taken (frames 32 to 34), as 2e-6 of such a peak leaves the
  spread a third of a step at most. A frame at a peak of 0.83 (frame 29) is 0.012 off.

### With the transform through an FFT

Measured 2026-12-19, after the tonal part's DCT-IV moved to an FFT (`dts-lbr.md`). The frames
taken as complete are the same as before in every file below and in all 6,700 runs. The largest
difference of a frame taken as complete from each build's decode, in steps, before and after;
the real track is decoded by the arm64 build only:

| File | arm64, before | arm64, after | x86-64, before | x86-64, after |
|---|---|---|---|---|
| real track | 0.0098 | 0.0059 | | |
| `lbr-bound.dtshd` | 0.17 | 0.094 | 0.17 | 0.125 |
| `lbr-carried.dtshd` | 0.0017 | 0.0017 | 0.0094 | 0.0094 |
| `lbr-cut.dtshd` | 0.0039 | 0.0012 | 0.0039 | 0.0012 |
| `lbr-drift.dtshd` | 0.0011 | 0.0010 | 0.0088 | 0.0089 |
| `lbr-edges.dtshd` | 3.8e-5 | 2.3e-5 | 3.8e-5 | 1.9e-5 |
| `lbr-high.dtshd` | 0.0625 | 0.027 | 0.0625 | 0.027 |
| `lbr-low.dtshd` | 3.8e-5 | 1.9e-5 | 3.8e-5 | 1.9e-5 |
| `lbr-lpc.dtshd` | 9.2e-5 | 6.1e-5 | 9.2e-5 | 5.3e-5 |
| `lbr-noise.dtshd` | 0.016 | 0.012 | 0.016 | 0.012 |
| `lbr-samples.dtshd` | 0.00092 | 0.00049 | 0.00092 | 0.00049 |
| `lbr-second.dtshd` | 0.0012 | 0.00061 | 0.0011 | 0.00073 |
| `lbr-second-24.dtshd` | 0.00098 | 0.00049 | 0.00098 | 0.00073 |
| `lbr-second-32.dtshd` | 0.0013 | 0.00073 | 0.0015 | 0.00073 |
| `lbr-stereo.dtshd` | 0.0039 | 0.0029 | 0.0039 | 0.0029 |
| `lbr-tonal.dtshd` | 0.0625 | 0.078 | 0.078 | 0.078 |

Over the runs the factors take the same frames as in "The factor" above; at a factor of 64 the
worst is 0.062 of a step from the arm64 build and 0.096 from the x86-64 build, at 16 0.124 and
0.29, and within a step are 45,039 frames of the arm64 build and 43,031 of the x86-64 build.
The loudest frames of `lbr-bound.dtshd` (30 and 31, codes 8 at 10 to 13 times full scale) are
0.078 and 0.094 of a step from the arm64 build and 0.11 and 0.125 from the x86-64 build.

## What DTS's patent adds

US 7,548,853 ("Scalable compressed audio bit stream and codec using a hierarchical filterbank and
multichannel joint coding", DTS, filed 2006) describes the same codec: its chunk order, the base
function correction coefficients of table 9-43 and the grid 1 weights of table 9-44 appear as
its figures 20 and 19. Its description adds:

- grid 1 values are dequantized with the table used for tonal amplitudes (table 9-41),
  interpolated linearly to 8 per band, and weighted into a grid of 32 subbands by 64 time slots
  with the figure 19 weights;
- time samples that are missing or invalid are replaced by pseudo-random values between −1 and 1
  with a white spectrum (no generator is given);
- the inverse hierarchical filterbank: per subband, the new samples are buffered, windowed with a
  2M-point window, overlap-added and transformed by 2M-point MDCTs; the coefficients of all
  subbands are grouped, tonal components added, and an N-point IMDCT, window and overlap-add give
  the output (N = 256, 32 subbands and M = 4 in its example);
- the stereo grid gives, for cells of 4 subbands by 32 samples, the ratio of a secondary
  channel's power to its primary's, quantized with the tonal amplitude table.

It gives no LPC, no grids 2 and 3, no quantizer tables, no time sample syntax, no window shapes
beyond their outline, and no random generator.

## Not settled

What a decoder still needs, none of which the specification or the patent gives in usable form:

1. the stereo part's gains for indices past 33, which ffmpeg's decoder takes from past its
   table;
2. grid 2's and grid 3's values past 56, which table 9-27 says are 0 and 16;
3. how ffmpeg's decoder would decode a second time samples chunk's second part, which it
   doesn't read for the embedded stereo downmix;
4. LFE interpolation and band limit resampling, which this stream doesn't exercise in ffmpeg's
   stereo output.
5. the arithmetic of ffmpeg's LPC synthesis, bit for bit, which frames past the drift limit
   would need and which differs between its builds (`Subband 2's LPC`).
