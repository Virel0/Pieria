Decision: `pieria-wavpack` decodes lossless WavPack: 8, 16, 24 and 32-bit integers and 32-bit
floats, mono, stereo, false stereo and multichannel frames, any sample rate, in WavPack files
and Matroska (`A_WAVPACK4`). The block header, its flags and the sub-blocks' framing and IDs
come from the author's "WavPack 4 & 5 Binary File / Block Format" document; the sub-blocks'
contents, the entropy coder, the decorrelation passes and the rebuilding of 32-bit integers and
floats were learned by observation (`docs/observations/wavpack-*.md`), from ffmpeg's encoder's
files checked sample for sample against the encoder's input, and from crafted blocks. ffmpeg's
decoder is the only other WavPack decoder at hand, so what the encoder never writes was judged
by it alone: where it decodes a crafted block by a rule that also decodes every encoded file,
Pieria follows it; where it refuses a block, or decodes it by no rule observed, Pieria refuses
it as invalid (decorrelation terms other than 1 to 8, 17, 18 and the negative ones in stereo,
negative terms in mono, more than 16 passes, two kinds of bits shifted into 32-bit integers, a
block without passes that isn't silent, numbers of 32 bits or more in the bitstream, and blocks
missing a sub-block ffmpeg's decoder needs). A block whose checksum, or whose extra bitstream's
checksum, doesn't match is refused too, as is a block whose header's float flag and float
details disagree (decided 2026-12-06, after fuzzing found such a block giving float bit patterns
as 16-bit samples; ffmpeg's encoder writes both or neither). Hybrid (lossy) mode was refused as unsupported: ffmpeg's
encoder doesn't make it, so it couldn't be observed; since 2026-12-15 it is decoded, with its
correction files, as `wavpack-hybrid.md` says. Since 2026-12-16 `wvunpack` judges crafted
lossless 32-bit blocks too: Pieria reads the extra bitstream `wavpack --optimize-int32` writes
(sub-block 0x2C), and refuses one of odd length, as `wvunpack` does (`wavpack-int32.md`). DSD
audio is out of scope. Speakers come from the frame's WAV channel mask, as WAV's do; mono and stereo
without one are the centre and the front pair. Every block carries all it needs, so
`each_frame_threaded` decodes a file's frames on worker threads (`threads.md`), giving the
frames, errors and stopping point one thread gives; `pieria-audio` decodes WavPack files so.

Why: WavPack's document describes its blocks but not how their audio is coded, and
`alac-and-wavpack-sources.md` has the rest learned by observation where the document isn't
enough. WavPack is lossless, so the encoder's input checks every observed detail exactly,
whatever the number of decoders; for blocks no encoder writes, one decoder is all there is to
learn from, and refusing what it doesn't explain keeps Pieria from guessing.

Date: 2026-12-05
