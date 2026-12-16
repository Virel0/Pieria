# WavPack's decorrelation, observed

How a block's residuals become samples, learned as `wavpack-blocks.md` says: from ffmpeg's
encoder's files, checked by decoding 101 files to the encoder's input and by every block's
checksum, and with crafted blocks decoded by ffmpeg's decoder.

## The passes' sub-blocks

**0x2, the passes**: a byte each, the term plus 5 in its low five bits and the delta in its top
three: ffmpeg's level 0 writes `57 56`, terms 18 and 17 with delta 2; its other levels up to 16
bytes, terms 1 to 8, 17, 18 and, in stereo, -1 to -3, deltas 0 to 2. The last byte's pass is
applied first. The order was found by reading the passes, weights and samples each forward and
backward against the first block of a level-0 file: only this reading decoded it.

**0x3, the weights**: a signed byte per pass and channel, in the order of the passes' bytes
(the pass applied last first), left then right; passes past the data keep 0. A byte `b` is the weight `8b`, plus `(8b + 64) >> 7` where
`8b` is positive, in 1024ths: 127 is 1024, 1.0.

**0x4, the samples before the block**: logarithms (`wavpack-blocks.md`), in the same order,
until the data ends: for terms 17 and 18 the left channel's last sample and the one before,
then the right's; for the negative terms one sample a channel; for terms 1 to 8 that many,
oldest first, left and right in turn. ffmpeg's encoder writes them only for the first passes
listed; the rest start from 0.

## A pass

Each term predicts every sample `x` from earlier ones, `p`, and adds the weight `w` times it to
the residual `e`: `x = e + ((w · p + 512) >> 10)`, the product taken whole and the sum wrapped
to 32 bits. Then, where `p` and `e` are both nonzero, `w` moves by the delta: up where their
signs agree, down where they don't. For terms 17 and 18, `p` is `2·x1 - x2` and
`(3·x1 - x2) >> 1` of the channel's last two samples; for 1 to 8, the sample that many back.
The cross-channel terms take the other channel: -1 predicts the left from the right's last and
the right from the new left; -2 the right from the left's last and the left from the new right;
-3 each from the other's last. Their weights stay within ±1024. All of these decoded the
encoder's files; crafted stereo blocks of terms -1, -2 and -3 at deltas 1 and 7, with weights
near ±1024, decode in ffmpeg's decoder as this gives, and so does one of terms -3, -1, 2 and 17
at delta 7 whose samples pass 32 bits, which wrap there. The products are taken whole:
a crafted block whose sample before the block is -2^31, at weight 1.0, decodes to -2^31, where
a product wrapped to 32 bits would give 0.

Crafted passes of other terms (-4, 0, 9, 16, 19) decode in ffmpeg's decoder as one of the
valid terms or as no pass, by no rule observed, and negative terms in a mono block as no pass;
17 passes are refused. Pieria refuses them all, and takes up to 16 passes.

## After the passes

**Mid/side.** In a stereo block with flag bit 4 set, the right channel is `b - (a >> 1)` and the
left `a` plus that, from the passes' `a` and `b`. ffmpeg's encoder sets it block by block.

**The checksum**, the header's last field, is of the samples here, interleaved: from all ones,
three times itself plus each sample, wrapped to 32 bits. It matched every block of every file;
ffmpeg's decoder checks it only with `-err_detect crccheck`, and Pieria refuses a block whose
checksum doesn't match.

**The shift**, flag bits 13 to 17, moves every sample up: crafted shifts of 3 and 8 decode so.

**32-bit integers** (sub-block 0x9: bits sent apart, zeros, ones, duplicates). Bits sent apart
come from the extra bitstream (0xC), below each sample, a sample of each channel in turn: 32-bit
sources give 8, every sample matching. Then zeros shift in below (`zeros` = 8 for 24-bit
sources), or ones (`(x + 1) << n` less 1), or copies of the lowest bit (`(x + lowest) << n` less
the lowest); crafted blocks of each decode so, and ffmpeg's encoder writes duplicates for clicks
(1). Two of them together are read by ffmpeg's decoder in an order of its own (ones before
zeros, duplicates before zeros, something else for ones with duplicates), so Pieria refuses them.
The extra bitstream's checksum, its first 4 bytes, is of the samples after both, from all ones,
nine times itself plus three times each sample's low 16 bits plus its high 16 bits. The 101
files decoded with it taken before the shift, so none of their blocks both sent bits and
shifted others in; blocks that do, from ffmpeg's encoder and from `wavpack`'s, match only
after it (`wavpack-int32.md`).

**Width.** Integers wrap to the block's bytes per sample (`wavpack-blocks.md`).
