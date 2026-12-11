# Decoding TrueHD, as observed

What `pieria-truehd` reads beyond Dolby's high-level bitstream description and the MLP patents
(`docs/decisions/truehd.md` names the sources) was learned here. Two methods were used, both with
ffmpeg 9.0.2 run as a black box, never its code:

- **Parsing whole streams.** A layout is right only if every block of every substream segment of
  a stream parses to within the segment's last 16-bit word (the rest is padding), the segment's
  parity and CRC pass, and the decoded samples match ffmpeg's decode, `-c:a pcm_s24le`, sample for
  sample.
- **Crafted streams.** A script built access units around hand-written bits, with every check
  Dolby's description defines (check nibble, major sync CRC, restart header CRC, segment parity and
  CRC), and had ffmpeg decode them. ffmpeg refuses a segment whose blocks don't end in its last
  word ("length mismatch"), which tells a wrong layout from a right one; what it decodes shows
  what each field does.

## Streams decoded

- Six streams from Dolby's encoder, all 48 kHz with an 8-channel presentation in substreams 0, 1
  and 2: five with Atmos (a fourth substream, which isn't decoded) and one 7.1 without. They came
  from demonstration tracks: three in Blu-ray transport streams, beside the AC-3 stream that shares
  their packets, and three in Matroska; a fourth Matroska file held the same stream as one of the
  transport streams. They aren't in the repository.
- ffmpeg's TrueHD encoder (`-c:a truehd -strict -2`): stereo at 16 bits and 48 kHz, 5.1 at 24 bits
  and 96 kHz, from generated tones and noise, and the test files `tests/files/make.sh` makes.

In all, 2,484,359 access units from Dolby's encoder, 99,374,330 samples per channel, decoded
identical to ffmpeg's decode, every lossless check passing; and every crafted case below decoded
as ffmpeg decoded it.

## Block layout

After the two flags of Dolby's `block()` (header present, restart header present) and any
restart header comes the block header. Its fields, in order, each read only if the presence
bit named is set:

| Field | Bits | Presence bit | Confirmed by |
|---|---|---|---|
| New presence bits | 1 flag, then 8 | `0x01` | crafted: clearing each bit removed one field, below |
| Block size | 1 flag, then 9 | `0x80` | parse; crafted blocks of 8 to 40 samples |
| Matrices | 1 flag, then the matrix block below | `0x40` | parse; crafted |
| Output shifts | 1 flag, then a signed 4-bit shift per matrix channel | `0x20` | parse; crafted |
| Quantisation steps | 1 flag, then 4 bits per channel, 0 to the substream's last | `0x10` | parse; crafted |
| For each channel the substream codes: 1 flag, then | | | |
| FIR filter | 1 flag, then a filter | `0x08` | parse; crafted |
| IIR filter | 1 flag, then a filter | `0x04` | parse; crafted |
| Offset | 1 flag, then signed 15 | `0x02` | parse; crafted |
| Codebook | 2 | always | parse; crafted |
| LSBs | 5 | always | parse; crafted |

The presence bits were found by clearing one at a time and leaving out one field at a time: only
one omission decoded as predicted for each bit. The first guess at their order was wrong; the
crafted streams set it right.

A filter: order (4 bits); if not 0, a shift (4), coefficient bits (5), a coefficient shift (3),
the coefficients, each signed and shifted up by the coefficient shift, then a flag and, if set,
a state: state bits (4), a state shift (4) and one signed value per coefficient, shifted up.
ffmpeg refuses a FIR filter with a state, an FIR and IIR pair with different shifts, and orders
adding up to more than 8; Pieria refuses them too.

The matrix block: a count (4 bits), then for each matrix the channel it changes (4), fractional
bits (4; ffmpeg refuses more than 14), a bypass flag (1), and for each input a flag and, if set, a signed
coefficient of fractional bits + 2 bits, shifted up to 14 fractional bits. In substreams whose
restart sync word is 0x31EA the inputs are the matrix channels and two more (dither, below), and
nothing follows; with 0x31EB, the matrix channels only, then a 4-bit noise shift. Both forms were
found by parsing: Dolby's substreams 1 and 2 (0x31EB) parse only the second way, ffmpeg's and
Dolby's substream 0 (0x31EA) only the first.

The block's data, for each sample: one bit for each matrix with the bypass flag, in matrix order
(crafted), then each channel's code: the Huffman code if a codebook is set, then the LSBs less
the channel's quantisation step. After the data, one bit says whether the block is the segment's
last.

After a restart header the parameters are: blocks of 8, no matrices, no shifts, quantisation
steps 0, no filters, offset 0, no codebook, 24 LSBs (crafted: a block with no parameters read 8
samples of 24 bits each). Filter history, past samples and past IIR inputs, carries on through a
restart header unless a filter state replaces it (crafted).

In the stream's last access unit, a segment's padding may be followed by Dolby's terminator
(`0x348D3`, 18 bits), a flag, and the count of samples added to fill the unit (13 bits): ffmpeg
drops those from the end (one Dolby stream ended so, with 30).

## Huffman codebooks

Read out of ffmpeg's decoder: a crafted block repeated one bit pattern eight times as a
channel's codes, with no LSBs and no offset, for every pattern of 1 to 10 bits; the shortest
patterns that decoded to eight equal values are the codes. Each book is prefix-free; the two
9-bit patterns `000000000` and `010000000` are missing from each (the codes' Kraft sum is
510/512), and Pieria refuses them.

| Book | Values | Codes |
|---|---|---|
| 1 | −9 to 8 | 0 `110`, 1 `111`, −1 `101`, −2 `100`, 2 `011`, then for ±k one more 0 in turn |
| 2 | −8 to 7 | 0 `11`, −1 `10`, 1 `011`, −2 `001` … |
| 3 | −7 to 7 | 0 `1`, 1 `011`, −1 `001` … |

`crates/pieria-truehd/src/huffman.rs` lists every code.

## A channel's samples

With a code value `v` (0 without a codebook), `n` LSBs less the quantisation step `q`, the next
`n` bits `b`, and the offset `o`, the residual is `((v · 2^n + b) − c + o) · 2^q`, where `c` is
`2^(n−1)` for no codebook and codebook 3, and 0 for codebooks 1 and 2 (crafted, at `n` from 0
to 9 and `q` from 0 to 2). Where `q` is above the LSBs, a channel without a codebook reads no
bits (its residual is the offset times `2^q`); ffmpeg refuses it for a channel with one.

The prediction is the sum of the FIR coefficients times the past samples and the IIR
coefficients times the past IIR inputs, most recent first, shifted down by the filters' shift
(rounding down), then rounded down to a multiple of `2^q`. The sample is the residual plus the
prediction. The IIR filter's next input is the sample less the prediction before that last
rounding, not the residual: the two differ only where `q` is above 0, where a Dolby stream
showed it, and crafted streams with `q` of 1 and 2 confirmed it. An IIR state gives those inputs
before the block, most recent first.

## Matrices

The substream that completes a presentation (substream 2 for 8 channels) applies its matrices to
every channel of the presentation, those of the substreams before it included; their own
matrices aren't applied (Dolby's streams decode bit-exact only so). Each matrix, in order,
replaces its channel by the sum of the inputs times its coefficients, shifted down by 14
(rounding down), rounded down to the channel's quantisation step, plus the sample's bypassed bit
if any (crafted, with two bypassing matrices given different bits). Then each channel is shifted up by its output shift. A negative output shift
left samples unchanged in ffmpeg; it was never seen in a stream, and Pieria refuses it. Each
matrix channel then goes to the place in the presentation's channel order that the restart
header's channel assignment gives: in Dolby's streams, the assignment of substream 2 put the
channels in the 8-channel presentation's order (L, R, C, LFE, Ls, Rs, Lb, Rb), which ffmpeg
gives as FL, FR, FC, LFE, SL, SR, BL, BR in its own 7.1 order (BL, BR before SL, SR).

## Dither (sync word 0x31EA)

The two dither inputs come from the 23-bit register the restart header seeds. For each sample,
the first is bits 15 to 22 of the register and the second bits 7 to 14, each as a signed byte,
shifted up by the restart header's dither shift; then, with `x` bits 7 to 22 of the register,
the register becomes `(r · 2^16) XOR x XOR (x · 2^5)`, kept to 23 bits. Found from crafted
matrices that copied the two dither inputs to the output, for single-bit seeds and others: the
outputs were linear in the seed, and this register fitted all 25 seeds over 40 samples each. The
register runs on from sample to sample across access units until the next restart header.

## Noise (sync word 0x31EB)

A matrix with a noise shift `s` above 0 adds `t · 2^(s + 7)` to its sum before the shift by 14,
where `t` is a value from a 256-entry table (a shift of 0 adds nothing; with `s` of 1 and 2, the
added noise rounds together with the rest of the sum, not on its own). Each access unit draws
`N` table values, the power of two at or above its samples (64, 128 and 256 at 48, 96 and 192
kHz, crafted): for each, the index is bits 15 to 22 of the register, which then becomes
`(r · 2^8) XOR i XOR (i · 2^5)`, kept to 23 bits. The last matrix applied takes values 1, 4, 7 …
for samples 0, 1, 2 …; the one before 2, 7, 12 …; the `j`-th from the last value
`j + 1 + sample · (2j + 3)`, modulo `N`. The table was read out by seeding the register so that
the first index was each value in turn (with `s` of 15, to see each value whole); the indexing,
from which seed bits changed which outputs for one and two matrices, and confirmed by a Dolby
stream whose substream 2 applies five or seven matrices with noise; the `N` values a unit draws,
from where the second access unit's noise picked up.

## The lossless check

A restart header's lossless check is that of the presentation's samples since the restart
header before it, as US 6,611,212 describes it: each 24-bit sample rotated by its channel number,
exclusive-ored together, and the three bytes exclusive-ored. Which interval, the direction of
the rotation (left) and the numbering (the matrix channel, before the channel assignment) were
told apart on a Dolby stream with every other choice failing; every restart header of the six
Dolby streams and both ffmpeg streams then checked.
