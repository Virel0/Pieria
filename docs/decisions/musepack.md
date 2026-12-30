Decision: `pieria-mpc` decodes Musepack files (`.mpc`) of stream versions 7 and 8 to 32-bit floats of
one or two channels. It is ported from the makers' decoder, `libmpcdec` (`ported-decoders.md`).

- **Refused**: stream versions before 7, which `libmpcdec` doesn't read either, and more than two
  channels. The error says which.
- **How exact**: within a millionth of full scale of the makers' decoder, a thirtieth of a 16-bit
  step, on every file compared. The two add the same numbers in another order.
- **The filter bank** is MPEG audio's, whose window has the same values as Musepack's, so
  `pieria-mp3`'s is used. `Polyphase` is public for that.
- **Start and end**: the 481 samples the filter bank starts with are left out, as are the samples
  the header says come before the sound, and those of the last frame past its end. ffmpeg leaves
  all of them in. Where a file has no frame to push the last samples out of the filter bank, a
  silent one does it; the makers' decoder leaves those samples out.
- **Damage**: only the stream header has a checksum. A frame of version 7 whose bits don't add up
  to the length before it is left out (a wrong length loses the frames after it too), and so is the rest of a version 8 packet once a frame of it
  runs past the packet's end. The makers' decoder stops there.
- **Seeking**: decoding starts at the packet that holds the sample asked for. Version 7's scale
  factors build on those of every frame before, so those are read, without the samples. The makers'
  decoder starts 32 frames early with made-up ones instead. A decode from any sample gives the
  same samples as one from the start, but for noise in version 8: an encoder may leave a band out
  for the decoder to fill with random numbers, and which ones come depends on all noise before.
  The file's own seek table isn't needed.
- **Replay gain** in the header is read (`pieria_mpc::Gain`) and not applied.
- **Tags** are in an APE tag, as Monkey's Audio's are (`docs/observations/ape-tags.md`). Chapters,
  which version 8 allows and ffprobe doesn't list, are stepped over.
- **An ID3v2 tag** before the header is stepped over. ffprobe doesn't open such a file.
- **The length** `pieria probe` gives is the header's, to the sample. ffprobe's is rounded down to
  whole packets (`docs/observations/stream-durations.md`).
- **Cut short**: `pieria identify` steps through the packets to the one that ends the file, or,
  with `--full`, through a version 7 file's frames.
- **One thread**: five minutes of sound take under half a second on a low-power processor
  (`docs/benchmarks/2026-12-29-musepack.md`).

Why: Music libraries hold both versions, and `libmpcdec` is the only full account of either. The
test files compare every 61st sample with what it gives. Those of version 8 are from the makers'
encoder, at five qualities and all four sample rates. That encoder no longer writes version 7, so
those are written by a script in the tests, with every quantizer and codebook the format has. No
file from an encoder of the time has been tested.

Date: 2026-12-29
