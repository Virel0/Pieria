Decision: `pieria-mp3` decodes MP3 (MPEG-1, MPEG-2 and MPEG-2.5 Layer III) at every sample
rate: mono, stereo, dual channel and joint stereo (mid/side and intensity stereo), long, start,
stop, short and mixed blocks, with the bit reservoir. Every table and constant is measured from
ffmpeg's and Apple's AudioToolbox's decoders by the scripts in `crates/pieria-mp3/src/tables/`,
as `mp3-and-aac-sources.md` says, and `docs/observations/mp3-*.md` record how. Where the two
decoders disagree, Pieria follows ffmpeg's, the decoder whose jobs Pieria takes over and its tests
compare with: a count1 quadruple cut off by the end of the granule is dropped; a block's window
follows its own block type alone; mixed blocks at MPEG-2 rates end region 0 at line 36; and a
right channel with MPEG-2 intensity stereo takes no preflag and positions 16 and up as no
intensity stereo. It also decodes MPEG audio layers I and II (MP1 and MP2) at MPEG-1's and
MPEG-2's rates, mono, stereo, dual channel and joint stereo, through the same filter bank, from
the layouts and tables `tables/measure_layers.py` measured (`docs/observations/mp2-layout.md`);
codes past a class's last level follow ffmpeg's formula, where AudioToolbox reads level 0. Not
decoded: free format, layers I and II at MPEG-2.5's rates and two-channel Layer II at 8 kbit/s
(no allocation both decoders read), mixed blocks at 8 kHz (the decoders disagree on their
lines) and intensity stereo in mixed blocks (not measured): the first two are `Unsupported` at
the header, the others for the frame. The CRC isn't checked. A frame whose main
data starts before the first frame decoded gives silence. For speed, Huffman tables hold each
codeword with the sign bits after it, the long-block inverse MDCT runs four subbands at a time
through a nine-point FFT, and the filter bank's DCT-II halves down to small DCT-IV matrices, in
safe Rust; these change the output only by the order of floating-point operations (by at most
4.2e-7 on the test files), and the `mp3_twins` fuzz target checks them against their plain
forms.

Why: MP3 has no free specification, and a decoder of Pieria's own was needed to take over
decoding MP3 from ffmpeg. Measuring from two decoders keeps one decoder's quirks out of the
tables; where they disagree only on streams no encoder Pieria has seen writes (crafted mixed
blocks, intensity stereo at MPEG-2 rates, cut quadruples), one has to be chosen, and ffmpeg's is
the one Pieria's output is checked against. LAME doesn't write mixed blocks, so refusing what
can't be measured costs nothing for its files.

Date: 2026-12-05
