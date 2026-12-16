Decision: `pieria-wavpack` decodes WavPack's hybrid mode as WavPack's own decoder, `wvunpack`,
does: a hybrid file alone to its lossy samples, and with its correction file (`.wvc`) to the
lossless ones. Hybrid coding, the correction file and noise shaping were learned from
`wavpack` and `wvunpack` run as black boxes, and are recorded in
`docs/observations/wavpack-hybrid.md`; ffmpeg's decoder, which decodes hybrid files without
their correction files, is a second reference. Where the two differ, Pieria follows `wvunpack`
(the bitrates of a stereo block are balanced only where flag bit 10 says so; a bitrate word past
0x7FFF is a large bitrate); except that a block with the hybrid flag but no hybrid profile,
which `wvunpack` decodes as if lossless and no encoder writes, is refused as unsupported. Lossy
integers stop at the ends of their bytes per sample, as `wvunpack`'s do, where lossless ones
wrap.

The correction file is passed beside the main file, not inside it: `Decoder::block_corrected`
takes a block's correction block, `each_frame_corrected` and `each_frame_threaded_corrected` a
correction file to pair with the main file block by block (a correction block for the same
place, length and flags). A main block without a match decodes lossy, as `wvunpack` decodes a
file without its correction file; a matching correction block that doesn't decode (its
checksum, or the main block's, wrong) fails its block as any damaged block does. `pieria-core`'s
`Source` gains `companion`, a second file that completes the source, `None` by default:
`pieria-audio` decodes a WavPack file with its companion as the correction file, and the
command line, which opens files by name, gives a `.wv` file the `.wvc` file beside it, where
there is one, for the commands that decode audio.

Hybrid blocks decode on a path of their own, so lossless decoding runs the same code as before.

Why: `wvunpack` is the format's reference decoder and the one that reads correction files, and
hybrid files are lossy, so its output, not the encoder's input, is what a lossy decode must
match; with the correction file the encoder's input checks every detail exactly. A companion on
the source keeps the correction file out of every function between the command line and the
decoder, and leaves hosts that hand Pieria their own sources free to give one or not.

Date: 2026-12-15
