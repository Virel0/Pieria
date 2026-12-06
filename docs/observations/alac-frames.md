# ALAC's frames, observed from three encoders

Apple publishes only the layout of ALAC's setup data, the magic cookie
(`ALACMagicCookieDescription.txt`, beside its open-source codec); `pieria_alac::Config` reads it
as that file describes. The frames were learned from files three encoders make, run as black
boxes: ffmpeg 9.0.2's `alac` encoder (`-c:a alac`, at its default and at `-compression_level`
0 and 2), Apple's encoder through ffmpeg (`-c:a alac_at`) and Apple's `afconvert -d alac` (16,
20, 24 and 32 bits, and `#352` frames). ALAC is lossless, so every reading of the bits was
checked by decoding whole files and comparing every sample with the encoder's input: 93 MP4
files of sines, chirps, clicks, noise and silence, 1 to 8 channels, 8 to 192 kHz. Frames the
encoders never write were then crafted and given to ffmpeg's decoder and Apple's (`afconvert`
to PCM): `crates/pieria-alac/tests/files/crafted.py` writes them and records what the two
decoders made of each in `crafted.txt`. The entropy coder is in `alac-entropy.md` and the
predictor in `alac-prediction.md`.

## Elements

A frame (one MP4 sample or Matroska block) is a run of elements, each starting with a 3-bit tag,
ended by tag 7 and padding to a byte. Every frame of every file has one element per channel or
pair of channels:

| Tag | Element | Observed |
|---|---|---|
| 0 | One channel | Mono frames; the centre and low-frequency channels of surround frames |
| 1 | A pair of channels | Stereo frames; the pairs of surround frames |
| 3 | A low-frequency channel | No encoder writes it; crafted, both decoders decode it as tag 0 |
| 7 | End | Every frame |

Crafted elements with tags 2, 4, 5 and 6 are refused by both decoders. Elements fill the
stream's channels in order, whatever their tags: two crafted one-channel elements decode as a
stereo frame in both decoders. A frame with fewer channels than the cookie's (one channel in a
stereo stream) is dropped by ffmpeg's decoder and filled with silence by Apple's; one with more,
or whose elements differ in length, is dropped by ffmpeg's.

Each element's header, after the tag:

| Bits | What | Observed |
|---|---|---|
| 4 | Instance | Counts up from 0 among the elements of each tag (channel 0, pair 0, pair 1, channel 1 for 5.1); a crafted 9 changes nothing in either decoder |
| 12 | Unused | 0; a crafted 0xABC changes nothing |
| 1 | Has length | Set on the last frame of every file whose length isn't a whole number of frames |
| 2 | Low bytes | 0 for 16- and 20-bit audio, 1 for 24-bit, 2 for 32-bit (below) |
| 1 | Escaped | Set on every frame at ffmpeg's level 0 and on frames of full-scale noise |
| 32 | Length | Only where "has length" is set: samples per channel, 628 for the last frame of 0.2 s at 44.1 kHz (8,820 = 2 × 4,096 + 628) |

In MP4, ffmpeg keeps every sample a frame decodes to even where the sample table gives the frame
less time: shortening the last sample's duration in a file of 8,820 samples by 300 left all
8,820. A frame without a length holds the cookie's frame length (4,096, or 352 with
`afconvert`'s `#352`). A crafted length of 0, or above the cookie's, is refused by both
decoders. Apple's encoder through ffmpeg ends its stream with a frame of 15 bytes claiming no
samples, which both decoders refuse; its last real frame holds a whole 4,096, silence after the
input.

## Escaped elements

After the header, each sample at the cookie's bit depth, two's complement, a sample of every
channel at a time (left, right, left, ...). Both encoders write the low-bytes field as 0 there.
In a pair, the field is ignored: crafted escaped pairs with it set to 1 or 2, at 16, 24 and 32
bits, decode the same in both decoders. A crafted 32-bit escaped pair with it 0 is refused by
ffmpeg's decoder, though Apple's decodes it. In a single channel the two decoders part: crafted
escaped channels of 16, 24 and 32 bits with it set decode to different samples in each
(`escaped-*` in `crafted.py`).

## Compressed elements

After the header: a mix shift (8 bits) and a mix weight (8 bits, two's complement), present for
one channel too, where both are 0; then for each channel a predictor header (`alac-prediction.md`):
mode (4 bits), shift (4), history factor (3), order (5) and as many 16-bit coefficients; then, if
the low-bytes field is set, each sample's low bits, 8 per byte, a sample of every channel at a
time; then each channel's residuals in turn (`alac-entropy.md`).

The bits each channel's residuals and predicted samples take are the bit depth less the low
bits, plus one for a pair: a 16-bit pair's values written whole are 17 bits, and a 20-bit
pair's without low bytes 21 (`alac-entropy.md`). Every sample is then the predicted value
shifted up by the low bits with the low bits below it, wrapped to the bit depth: crafted pairs
whose sums pass it come out wrapped in both decoders.

A pair is mixed where its weight isn't 0: the first channel decoded is `u` and the second `v`,
and the right channel is `u - ((v · weight) >> shift)`, the left the right plus `v`. Apple's
encoder writes shift 2 with weights 1 to 4; ffmpeg's shift 0 or 1, and weights up to 4. Neither
writes a negative weight, which the two decoders undo differently, nor a shift over 31, which
ffmpeg's refuses.

Low bytes: both encoders' 24-bit frames have 1, Apple's 32-bit frames 2, and its 20-bit and
everyone's 16-bit frames none. Escaped frames come from ffmpeg's level 0 and from both encoders
on full-scale noise. A crafted 3 is decoded by ffmpeg's decoder but loses its low bits in
Apple's; a crafted 32-bit pair with none, whose channels would take 33 bits, is refused by both.
A 32-bit single channel with none decodes alike in both.

## Channels

Encoding sources whose channels are sines of different frequencies, in each layout ffmpeg's
encoder takes, and matching each decoded channel with the source's:

| Channels | Elements | Order |
|---|---|---|
| 1 | one | C |
| 2 | pair | L R |
| 3 | one, pair | C L R |
| 4 | one, pair, one | C L R Cs |
| 5 | one, pair, pair | C L R Ls Rs |
| 6 | one, pair, pair, one | C L R Ls Rs LFE |
| 7 | one, pair, pair, one, one | C L R Ls Rs Cs LFE |
| 8 | one, pair, pair, pair, one | C Lc Rc L R Ls Rs LFE |

These are the orders the cookie description gives for each channel count, and both encoders
write them, with no channel layout in the cookie. ffmpeg's 6.1 puts its side pair in Ls Rs and
its back centre in Cs, its 6.1 (back) its back pair and back centre; its 7.1 (wide) puts the
front centre pair in Lc Rc and the back pair in Ls Rs. Apple's decoder keeps this order and
ffmpeg's reorders the channels to its own layouts; every channel matches.
