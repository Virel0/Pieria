# MPEG-4 Part 2 video, as observed

MPEG-4 Part 2 is the video of DivX and Xvid files. ISO/IEC 14496-2 defines it and is sold, so
`pieria-mpeg4` reads it as observed here (`docs/decisions/mpeg4-part2-decoder.md`). No text of the
standard and no other decoder's source was consulted. The model that wrote this code may have met
descriptions of the format in its training; what is used is what the checks below confirm. ITU-T
H.263, which is free, defines the format MPEG-4 Part 2 grew out of, and many codes proved to be its
own; those are named with their table there.

## What was compared

- Encodes from two independent encoders, ffmpeg's `mpeg4` and Xvid (as `libxvid` in ffmpeg), each
  asked for one tool at a time and then for many together: 35 streams, of whole and uneven sizes.
- Pictures written bit by bit, in which one element takes every value or every code word in known
  surroundings: a Python script for the first look, `src/tables/measure.py` for the tables, and
  `src/synth.rs` for whole random streams.
- Two decoders, run as black boxes: ffmpeg's and Apple's VideoToolbox. Apple's takes Simple Profile
  only (I- and P-pictures, packets, one or four vectors at half samples).

So what Simple Profile has rests on two decoders. **B-pictures, quarter samples, weighting matrices,
interlaced pictures and global motion rest on ffmpeg's decoder alone**, with this much more: Xvid's
encoder was written apart from it, and a wrong reading of its streams would drift from picture to
picture, which none does.

The crafted streams, whose blocks have a DC term only, give the same samples exactly. In the encodes
the transforms round apart: against ffmpeg's floating-point inverse DCT an I-picture's samples differ by
one level at most, and as pictures are predicted from each other that grows to 3 or 4 levels at single
samples of 5 of the 35, the others staying within 2. From 0 to 1 % of samples differ, and 5 % in one. The
exceptions are under "Where ffmpeg differs".

## Units

The stream is units that start with `00 00 01` and a code, as in MPEG-2. A header ends with a 0 and
ones up to a whole byte.

| Code | Unit |
|---|---|
| `00`–`1F` | a video object: nothing in it |
| `20`–`2F` | the layer header: size, rate and tools |
| `B0`, `B1` | a sequence's profile and level, and its end |
| `B2` | user data: the encoder's name |
| `B3` | a group of pictures: 5 bits of hours, 6 of minutes, a one, 6 of seconds |
| `B5` | the visual object: colour |
| `B6` | a picture |

**Visual object:** a flag for a version and priority (4 and 3 bits), 4 bits of type (1 for video), a
flag that the signal is described, then 3 bits of format, 1 for full range, and a flag for three
bytes: primaries, transfer and matrix.

**Layer header:** 1 bit, 8 of type, a flag for the version and priority (4 and 3 bits; version 1
where it isn't set); 4 bits of sample aspect ratio (1 to 5: 1:1, 12:11, 10:11, 16:11, 40:33; 15: two
bytes follow); a flag for 2 bits of chroma format (1 for 4:2:0), 1 of low delay and a flag for 79 bits
of buffer sizes; 2 bits of shape (0 for whole pictures); a one, 16 bits of ticks a second, a one, a
flag for a fixed picture length in ticks (which ffmpeg doesn't use), which takes as many bits as the highest tick number; a one,
13 bits of width, a one, 13 of height, a one. Then the tools: interlaced (1 bit), overlapped motion
*off* (1), sprites (1 bit in version 1, else 2; 2 means global motion: 6 bits of how many points, 2 of
accuracy, 1 of brightness change), other than 8 bits (1), weighting (1, then for each of the intra and
inter matrices a flag and its weights in zigzag order, a 0 ending them with the last one repeated),
quarter samples (1, not in version 1), complexity estimation *off* (1), packets *off* (1), partitions
(1, then 1 for reversible codes), two flags of later tools (not in version 1), scalability (1).

**Picture:** 2 bits of type (I, P, B, S), a one for each second gone by and a 0, a one, the tick, a
one, and a flag for whether anything follows. Then for P and S whether means round down (1 bit); for
all, 3 bits for the quantiser from which on DC terms are coded with the other coefficients (never, 13,
15, 17, 19, 21, 23, always); interlaced ones, top field first and the vertical scan (1 each); S, the
points' movements; 5 bits of quantiser; and 3 bits of forward (P, B, S) and backward (B) vector range.
A B-picture counts its seconds from the reference frame before it, others from the last reference
frame.

**Packets:** a 0 and ones up to a whole byte, then zeros and a one: 16 zeros in an I-picture, 15 and
the forward range in a P-picture, 15 and the larger range, 2 at least, in a B-picture. Then the
packet's first macroblock in as many bits as the last one's number takes, 5 bits of quantiser, and a
flag for the picture's times, type, DC limit and ranges again. Nothing in a packet is predicted from
the ones before it.

**Partitions:** I- and P-pictures may say first every macroblock's type and DC differences or vectors,
then a marker (`110 1011 0000 0000 0001` after DC differences, `1 1111 0000 0000 0001` after vectors),
then what else is said of each, then every coefficient.

## Macroblocks

The types and chroma patterns are H.263's Tables 7 and 8, the luma pattern its Table 12, the change of
quantiser its Table 13 and the vectors its Table 14. An intra macroblock has 1 bit, before the luma
pattern, for whether coefficients are predicted; an S-picture's has 1 for whether it moves with the
picture. In interlaced pictures a coded macroblock has 1 bit for blocks that take every other line,
and one with a vector 1 bit for a vector for each field, then which field each comes from.

**Vectors** are coded from the middle one, across and down, of the vectors left, above, and above to
the right (for a macroblock's four blocks, as H.263's Annex F has it), none from another packet. A
difference is Table 14's, and with a range over 1, `range - 1` more bits follow its size. The sum wraps
round within ±32 · 2^(range - 1). Where a macroblock has two field vectors, both are coded from the one
predictor, its part down halved towards zero, and its neighbours see their mean across, halves away from an even number, and
their sum down.

**B-pictures:** where the P-picture after skipped a macroblock, nothing is said. Else 1 for a direct
one without coefficients; else 1 bit for no coefficients, then the kind: `1` direct, `01` both
directions, `001` backward, `0001` forward; 6 bits of pattern; with coefficients and
unless direct, a quantiser change (`0` for none, `10` for −2, `11` for +2); then the vectors, each coded
from the last of its direction in the row. A packet starts from 0 again, but where the macroblock before
is in the same row, only for the top field: the bottom field's last vectors go on.
A direct macroblock takes the vector `v` of the same place in the frame after, `part` of the way over
`whole` ticks: forward `part · v / whole` and the difference sent, backward that less `v`, or
`(part − whole) · v / whole` where no difference is sent, divisions towards zero. Interlaced ones do the
same for each field, in half ticks between the fields themselves, a frame lasting as long as from the
first reference frame with a B-picture after it to that B-picture.

**Direct across packets:** of the four vectors a direct macroblock takes from the frame after, the
fourth counts as 0 where the macroblock to the right there is in another packet and has four vectors
too. ffmpeg's encoder does the same: the PSNR it reports for its own pictures is that of decoding them
so. Without the rule, frames of its streams with packets fell from 44 to 35 dB. Of 580 such macroblocks
in 20 random streams, the 55 with such a neighbour all needed it and none of the others did.

## Intra blocks

**DC:** a size code (measured; not H.263's or MPEG-2's), then the difference as in MPEG-2. It is times
8 for quantisers up to 4; above, for luma 2q to 8, q + 8 to 24 and 2q − 16 after; for chroma
(q + 13) / 2 to 24 and q − 6 after. Measured for all 31. It is predicted from the block above where
|left − corner| < |corner − above|, else from the left one, 1024 standing for a block that isn't there
or isn't intra; the prediction is divided by the block's own scale, to the nearest.

**Coefficients:** where the macroblock says so, the first row or column is predicted from the same
block's as the DC, scaled by the two quantisers, to the nearest; the scan is then the horizontal one
for a prediction from above, the vertical one (MPEG-2's alternate) from the left. Interlaced pictures
can ask for the vertical one throughout.

## Coefficients

Inter blocks' codes are H.263's Table 16. Intra blocks' have the same words with other meanings: 102
codes, each found by trying every word of up to 12 bits with either sign, alone and before a known
coefficient. After the escape `0000 011`: `0` and a code whose level counts from the highest its run has
a code for; `10` and a code whose run counts from one past the longest its level has; or `11`, 1 bit
for the last, 6 of run, a one, 12 of level, a one.

**Scaling** without weighting is H.263's: q · (2|l| + 1), less 1 for an even q. With it, it is MPEG-2's:
2|l| (+ 1 in inter blocks) · weight · q / 16, and the last coefficient's lowest bit is flipped where the
sum is even. The weights a stream doesn't send were measured one by one.

`measure.py` checks the DC sizes, both coefficient tables, the scans and the weights against
`tables.rs` and `tables/coefs.rs` with any ffmpeg, in a few seconds.

## Predictions

Half samples are H.263's, with the picture's rounding. Outside the picture its nearest sample goes on,
from the frame's whole macroblocks, not its size as shown; a field's edge is the frame's, whichever
field's line that is. The second direction of a B-picture is averaged with the first, halves up.

**Quarter samples:** the half sample between two is (20, −6, 3, −1 on either side) / 32, clipped; a
quarter one is its mean with the nearer whole sample. Both round as the picture says. The block is
filtered across, one line more than it has, and the result down. The filter sees the block and one
sample past it; further out, both ways, the line is mirrored with its end sample repeated. A macroblock
with one vector is one block of 16, and one with four, a direct one, or a field, blocks of 8.

**Chroma** goes by half samples. One vector is halved, a quarter counting as a half. Four are summed and
rounded as H.263's Table 18 does. Quarter-sample vectors are first halved towards zero, a field's
downwards one down.

**Global motion:** each point's movement is a length code and as many bits, and a one. With no point or
one, the picture moves as a whole, in parts of 1/2 to 1/16 of a sample, by bilinear means. Two points
turn and scale it and three also shear it; their positions count over the powers of two from the
picture's size up, in 1/16 samples. Neighbours see such a macroblock as moved by the mean of its samples'
movements. 480 random crafted streams of five sizes gave ffmpeg's samples exactly.

## Where ffmpeg differs

- **Far vectors:** ffmpeg limits where a block starts, so one from far outside the picture keeps its
  fraction there. Apple's decoder doesn't, nor does Pieria: past the edge every sample is the same.
- **Direct macroblocks at half samples** with one vector: ffmpeg predicts four blocks or one, by its
  build's options. The luma is the same; the chroma vector may round otherwise. Pieria takes one.
- **Uneven sizes:** past a picture whose size isn't whole macroblocks, ffmpeg goes on from the size
  shown. Pieria goes on from the whole macroblocks, as Apple's decoder does.
- **Weighting's parity:** ffmpeg leaves out the flipped bit unless asked to be exact (`-flags +bitexact`).

## Not covered

Packets of S-pictures that repeat the picture's header are taken as lost, as where the movement stands in
them wasn't found out.

Refused as unsupported: shapes, static sprites, brightness change with global motion, overlapped motion,
scalability, chroma other than 4:2:0, more than 8 bits, complexity estimation, reversible codes, and
partitions in interlaced pictures. No file with any of them was at hand.

Old encoders made streams that break the format, which ffmpeg knows by the name in the user data: DivX
4 and 5.0, the first Xvid builds, and ffmpeg's own of the time. Pieria reads them as the format has it,
so their edges or chroma may drift. It doesn't look at the name.
