# Test streams

No VC-1 encoder is at hand (ffmpeg has none), so the tests write their own streams
(`src/synth.rs`): pictures of random content laid out field by field as SMPTE ST 421:2013's
syntax tables give them, for each profile, each way of coding a frame and each coding tool.
The writer knows nothing of what a stream decodes to.

`src/tests.rs` holds a checksum of each stream's decoded pictures. To check them against
another decoder again, have the tests write the streams and the decoder's pictures out:

    VC1_SYNTH_DUMP=/some/folder cargo test -p pieria-vc1 written_streams

and decode each `NAME.rcv` (annex L's layout, which ffmpeg reads as `vc1test`) or `NAME.vc1`
with ffmpeg, comparing its pictures with `NAME.yuv`:

    ffmpeg -i NAME.vc1 -fps_mode passthrough -f rawvideo -pix_fmt yuv420p NAME.ffmpeg.yuv
    cmp NAME.yuv NAME.ffmpeg.yuv

`VC1_SYNTH_PRINT=1` prints the table of checksums instead of checking it, for when the writer
changes. `docs/observations/vc1-cpu-decode.md` names the streams ffmpeg decodes otherwise.

`src/tests/fields.rs` does the same for streams of interlaced field pictures
(`src/synth/field.rs`); its test is `written_field_streams`.

`files/` holds nine of the streams as the writer makes them, which seed the `vc1_cpu` fuzz
target; a test checks they are still what the writer makes.
