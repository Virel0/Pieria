# WavPack's blocks, from the format document and observed

WavPack's author publishes "WavPack 4 & 5 Binary File / Block Format" (2020): a block's 32-byte
header, its flags, and the framing of the metadata sub-blocks after it with their IDs.
`pieria-wavpack` takes those from it. What the document leaves out, what each sub-block holds
and how the audio is coded, was learned from the files ffmpeg 9.0.2's encoder (`-c:a wavpack`)
makes, run as a black box, and from crafted blocks decoded by ffmpeg's decoder. WavPack is
lossless, so every reading was checked by decoding whole files and comparing every sample with
the encoder's input (floats bit for bit), and every block's checksum: 101 files, compression
levels 0 to 8, 8, 16, 24 and 32-bit integers and 32-bit floats, 1 to 8 channels, 6 to 384 kHz,
sines, chirps, noise, clicks, silence, and floats with negative zeros, infinities, NaNs and
denormals. ffmpeg's is the only other decoder at hand; for a lossless format the encoder's input
checks it, but where a crafted block goes past what the encoder writes, ffmpeg's decoder is the
only judge. `crates/pieria-wavpack/tests/files/crafted.py` writes the crafted blocks and records
what ffmpeg's decoder made of them in `crafted.txt`. The entropy coder is in
`wavpack-entropy.md`, the passes in `wavpack-decorrelation.md` and floats in `wavpack-float.md`.

## From the document

The header (all little-endian): `wvpk`, the block's size less 8, the version, the high bytes of
the 40-bit block index and total, the total's and the index's low 32 bits, the samples per
channel (0 for a block without audio), the flags and a checksum of the decoded data. The flags:
bytes per sample, mono, hybrid, joint stereo, cross-channel decorrelation, float data, the
initial and final blocks of a multichannel frame, a left shift (bits 13 to 17), a 4-bit sample
rate index (15 for another rate), false stereo and DSD. Each sub-block: an ID byte (its low six
bits the function, 0x20 for one a decoder may skip, 0x40 for an odd length, 0x80 for a 3-byte
size), its size in 16-bit words, and its data. The document names the IDs but not what they
hold.

## Observed

ffmpeg's encoder writes version 0x410; ffmpeg's demuxer doesn't take 0x401 or 0x411 as WavPack,
and its decoder takes crafted 0x402 and 0x40F. Pieria takes the document's 0x402 to 0x410.

**Sample rates.** Encoding a tone at each rate and reading the index: 0 to 14 are 6000, 8000,
9600, 11025, 12000, 16000, 22050, 24000, 32000, 44100, 48000, 64000, 88200, 96000 and 192000 Hz.
At 7000, 12345, 50000, 176400 and 384000 Hz the index is 15 and a sub-block 0x27 holds the rate
in 3 bytes (`581b00` for 7000).

**Channels.** Mono and stereo files are a block a frame, both initial and final. With more
channels, sub-block 0xD in the frame's first block holds the count, then the WAV channel mask in
4 bytes (`063f000000` for 5.1, `083f060000` for 7.1), and the encoder pairs the channels in mask
order into stereo blocks, the last alone if the count is odd: 5.1 is three stereo blocks, 6.1
three and a mono. ffmpeg's decoder gives them in that order. `-optimize_mono` on identical
channels gives false stereo (bit 30 set, bit 2 clear): one channel's data, given as both.

**Sub-blocks.** Every block with audio holds 0x2 (passes), 0x3 (weights), 0x4 (samples before
the block), 0x5 (medians) and 0xA (the bitstream); ffmpeg's decoder refuses a crafted block
without any of them. 24-bit sources come out as 32-bit samples with 0x9 `00080000`, 32-bit ones
with 0x9 `08000000` and an extra bitstream, 0xC; floats with 0x8 and usually 0xC. Their contents
are in the other files. A sub-block 0xC starts with a 4-byte checksum before its bits.

**Logarithms.** The weights' samples and the medians are 16-bit values `v` whose high byte is a
power of two and low byte a fraction: `v` gives `(t[v & 255] + 256) >> (9 - (v >> 8))`, or `<<`
past 9, negative values the negation of their magnitude's. The table `t` was measured entry by
entry: crafted blocks with one pass of term 8 at weight 1.0, residuals of zero and 16 samples
before the block, logarithm `0x900 | i` each, decode to `256 + t[i]` (`exponent-table-*` in
`crafted.txt`). All 256 entries equal 256 · 2^(i/256) rounded, less 256 (the nearest of them to
a half is 0.003 away). From a power of 32 up, ffmpeg's decoder gives the most negative 32-bit
value, for positive and negative logarithms alike.

**Blocks without passes.** At the end of a stream of silence ffmpeg's encoder writes a block
with empty pass, weight and sample sub-blocks whose bitstream is one run of zeros. ffmpeg's
decoder gives any block without passes as silence, even a crafted one whose residuals aren't
zero; Pieria decodes them, and refuses one that isn't silent.

**Matroska.** ffmpeg's `A_WAVPACK4` tracks have the version (2 bytes, `1004`) as codec private
data. A block of the track holds a frame: the samples per channel, then each WavPack block's
flags and checksum and, where the frame has more than one block (its first not both initial and
final), its size in 4 bytes, then its sub-blocks. Decoding them so gives the same samples as the
`.wv` file the encoder made from the same input.

**Range.** Integers wrap to the block's bytes per sample: crafted 16-bit residuals of 40,000 and
70,000 come out as -25,536 and 4,464, 8-bit 200 as -56 and 24-bit 9,000,000 as -7,777,216.
