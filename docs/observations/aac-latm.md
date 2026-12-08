# AAC in LATM, as observed

LATM is the multiplex DVB broadcasts carry AAC in: transport stream type 0x11, where ADTS is
0x0F. Its frames come in LOAS's sync layer. The standard that defines both (ISO/IEC 14496-3) is
paid, so this file records what ffmpeg 9.0.2 makes of streams crafted bit by bit: its `loas`
demuxer, its `aac_latm` decoder, its `latm` muxer and ffprobe. No standard text, and no
decoder's source, was read. The model that wrote the scripts had met descriptions of LATM's
syntax in its training and used them only to choose which cases to try. Each rule below is
taken from what ffmpeg's output showed.

The method: the raw frames of an ADTS file (ffmpeg's encoder for AAC LC, AudioToolbox's for
HE-AAC and HE-AACv2, through ffmpeg) were put into LOAS frames by a scratch script, with one
choice changed at a time. ffmpeg decoded each crafted stream, and the result was compared with
its decode of the ADTS file, sample for sample. "Decodes" below means identical to the ADTS
decode, every sample. "Refused" means ffmpeg gave no samples for the elements concerned.
`crates/pieria-audio/tests/files/latm.py` keeps the crafting that the committed test files use.

## The layout read

- **LOAS frame:** an 11-bit sync word, `0x2B7`, then 13 bits giving the length in bytes of the
  AudioMuxElement that follows. In ffmpeg's muxer output the element ends within 7 bits of that
  length, padded with zeros to a byte. The 25 frames of a 0.5-second stream, read this way, each
  ended there.
- **AudioMuxElement:** a bit saying whether the stream's config is the one in force (1) or
  follows (0). Then the StreamMuxConfig if it follows. Then a payload length in bytes, each
  byte of 255 adding another, and then the payload: the raw AAC frame, as in ADTS after its
  header. The payload starts wherever the config's bits end, not on a byte.
- **StreamMuxConfig, version 0**, as ffmpeg's muxer writes it: the version bit (0), a bit
  ffmpeg sets, 6 bits of subframes less one, 4 of programs less one, 3 of layers less one, all 0.
  Then the AudioSpecificConfig, inline. Then a 3-bit frame length type (0), an 8-bit buffer
  fullness (`0xFF`), a bit for other data and a bit for a CRC, both 0. Reading ffmpeg's own
  streams with this layout lands every payload length exactly on its element's end.
- **Version 1** adds a bit after the version, which must be 0, and a value before the
  "same time" bit. Values are 2 bits giving their bytes less one, then the bytes. The
  AudioSpecificConfig comes after its length in bits, given as such a value, and is padded to
  that length. Streams with a value of `0x1234` there, and with configs padded by 5 and 21
  bits, decode.

ffmpeg's muxer repeats the config every 20 elements (its `smc-interval`), and the others say the
one in force is used. Sending the config in every element, or in the first alone, decodes
alike: a repeated config that is the same doesn't reset the decoder.

## What ffmpeg's decoder takes

- **The payload runs to the element's end.** Payload lengths written 1, 10 and 31 bytes short
  decode. So the decoder reads the frame from its start to the element's end, and the length
  only checks it. The element is refused when the length runs past the end ("incomplete
  frame"), or when more than 256 bits follow the declared payload, padding included. The limit
  was found by adding undeclared bits after the payload, and padding version 1 configs so that
  those bits came to exactly 256 and 257: 256 decoded, 257 was refused.
- **Other data** is read past by its declared length alone. ffmpeg doesn't step over the data,
  so only the 256-bit limit counts: in version 0, 200 declared bits decoded and 300 were
  refused; in version 1, 16 declared bits decoded.
- **A CRC** in the config (8 bits) decodes, in both versions.
- **The "same time" bit** cleared, with one subframe, decodes as when set.
- **Several subframes** (1, 3, 63): ffmpeg reads the first payload alone and applies the
  256-bit limit to what follows it. So an element whose later frames are short decodes its
  first frame, and the rest are refused. In a stream of two frames to an element, ffmpeg decoded
  one frame: the element whose second frame was 7 bytes.
- **Several programs or layers** are refused ("Not yet implemented in FFmpeg"), and so is version
  1 with its second bit set.
- **Frame length type 1** (a 9-bit frame length in the config, and no length before each
  payload): frames padded with zeros to the longest decode. The length is in bytes, and the
  256-bit limit applies to it as to a written one. A length 31 bytes short of the padded frames
  decoded, 32 short was refused. Types 2 to 7 are refused.
- **Frames before the first config:** in a LOAS stream and in a transport stream, the first 3
  and the first 10 frames sent before any config decode, with the config found later. ffprobe
  finds it ahead. In Matroska, ffmpeg gives the decoder the config stored with the track, and
  the frames before decode with it. A track stored without one loses those frames (3 and 10
  frames, as many as were sent early).
- **A different config mid-stream** (44100 Hz after 48000 Hz, or mono after stereo): ffmpeg
  reconfigures, prints "audio config changed" and decodes on at the new rate or channels.

## HE-AAC in the config

The AudioSpecificConfig is read as in MP4 (`aac-he-signalling.md`), with these differences:

- **Version 0 has no extensions after it.** A config of the core followed by the SBR
  extension (`0x2B7`, then its flag and rate) is refused in version 0. ffmpeg reads the
  extension's first bits as the frame length type (2), and every payload as empty. In version
  1, where the config's length bounds it, the extension is read: flag set decodes SBR; flag
  clear decodes the core alone, warning that SBR was found though signalled absent. Parametric
  stereo's extension with its flag clear decodes a mono core to one channel. All of these match
  MP4.
- **The explicit form** (object type 5 or 29) decodes in both versions.
- **The explicit form's output rate.** For a 24000 Hz core, every rate index from 0 to 5
  (96000 to 32000 Hz) gave 2048 samples a frame, reported by ffprobe at 48000 Hz. Indexes 6 to 12
  (24000 Hz down to 7350) gave 1024 at 24000 Hz. Only the rate twice the core's decodes as the
  ADTS file does. 44100 Hz for the 24000 Hz core decoded to the same length, but 45,054 of its
  45,056 samples differed, by up to 1.34. For a 22050 Hz core, 48000 Hz decoded as 44100 did.
- **ffprobe's profile, rate and channels** match those it reports for the same frames in ADTS,
  for LC, HE-AAC, HE-AACv2 and a mono core with SBR, over the core alone in the config, the
  explicit forms and the extensions.

## Containers

- **Transport streams:** ffmpeg writes LATM with stream type 0x11 and its LOAS frames in the PES
  packets of private stream 1 (stream ID `0xBD`). Its HLS muxer, copying, keeps both. ffprobe
  calls the stream `aac_latm`, its tag `[17][0][0][0]`. Durations and start times are those of
  the same frames in ADTS.
- **Other stream types:** ffprobe tells LATM from ADTS by the frames, whatever the stream type
  says. With `aac-latm.ts`'s program map rewritten, it named the stream `aac_latm` under type
  0x06 (DVB's private data) without descriptors, with a language, a `LATM` registration, DVB's
  ancillary data descriptor or DVB's AAC descriptor, and under types 0x0F, 0x12, 0x80 and 0x90.
  ffmpeg decoded each as it decodes `aac-latm.ts`. It named the same frames AC-3 under DVB's
  AC-3 descriptor and under type 0x81, and decoded nothing; under type 0x05 it named them data.
  `aac.ts`'s ADTS frames under type 0x11, and under 0x06 with DVB's AAC descriptor, were `aac`.
  Frames before the first config made no difference: `latm-he-mono.ts` under types 0x06 and
  0x0F was `aac_latm` too.
- **Matroska:** ffmpeg's copy writes an `A_MS/ACM` track whose private data is a WAVEFORMATEX
  (Microsoft's 18-byte layout: the format tag first, the count of extra bytes last) with
  format tag `0x1602`. Its extra bytes are the AudioSpecificConfig: 2 bytes for a config of
  the core alone, 4 for the explicit form. Each block is a whole LOAS frame. ffprobe reads it
  back as `aac_latm`. Blocks without the LOAS header (the element alone, or an element without
  its config bit) are refused by the decoder.
- **`A_AAC/LATM`** as a Matroska codec ID is read by ffmpeg as plain AAC. Its LOAS frames then
  don't decode ("channel element 2.11 is not allocated").
- **MP4:** ffmpeg's muxer refuses `aac_latm` ("Could not find tag for codec aac_latm").

## Damage

`crates/pieria-audio/tests/files/latm_damage.py` damages three of the test transport streams
and counts the frames ffmpeg decodes as it decodes them undamaged: within 1% of the peak,
sample for sample, of one of the undamaged decode's frames. There are 221 cases: every
transport packet of each file left out, each bit of the first two configs in `aac-latm.ts`
flipped, and in each of its frames a false sync word (its length running past the file's end,
or 5 bytes holding a config of two programs) or its own sync word cleared.

- **A packet left out** loses ffmpeg the frames it held and those cut short by it. Leaving out
  the packet holding the first frames of `aac-latm.ts`, with its first config, left ffmpeg 7 of
  its 23 frames.
- **A false sync word** in a frame's body loses ffmpeg that frame and usually no more.
- **A config bit flipped** in the second config of `aac-latm.ts` lost ffmpeg one to three
  frames, or none where the bit was one it doesn't use. In the first config, where the file has
  no repeat before the second 20 frames later, ffmpeg still kept 20 to 23 frames for 40 of the
  48 bits, 2 for 7 and none for 1.
  It reported the rate and channels of the second config, decoded the damaged element's own
  frame wrongly, and decoded the frames after it as undamaged. A channel configuration of 10
  ("invalid default channel configuration") went the same way.
- **How ffmpeg keeps them.** Matching each frame ffmpeg gave to the undamaged decode's, and
  `ffprobe -show_frames`'s times, showed what happens in those cases. Where the damaged config
  of frame 0 names another rate (96000, 24000 or 7350 Hz) or other channels (3, 6 or 10), its
  own frame fails to decode ("Number of bands exceeds limit", "invalid default channel
  configuration") and gives nothing. Frames 1 to 19, which carry no config, decode with the
  good config of frame 20: frame 1 differs, as it lacks the frame before it to overlap with,
  and 2 to 22 are right. The same happened to frame 20's config damaged to 24000 Hz: frame 20
  gave nothing, and frames 21 and 22 decoded with the config before. So a config whose frame
  fails isn't kept, and where none repeats, ffmpeg starts from one whose frame decodes.
- **Configs ffmpeg decodes alike.** A config naming object type 3 (SSR), in frame 0 or 20,
  decoded every frame as the undamaged file does: the encoder's LC frames decode under it.
  ffmpeg reads the 3 bits after an SSR config's channels as it reads LC's, since the payload
  that follows them decodes. The same holds outside LATM: `ff-mono-16k-clicks.aac` with its
  ADTS headers' profile set to 2 (object type 3), and its Matroska and MP4 copies with the
  config's object type set to 3, decoded to the same 7,168 samples as the file itself, and
  ffprobe named the profile SSR. A frame with gain control data, SSR's own tool, gave ffmpeg's
  "Gain control is not implemented" under SSR's ADTS header as under LC's. Pieria now decodes
  SSR's object type as LC's and refuses gain control frame by frame, as before.
  A first config at 32000 Hz decoded frames 0 to 19 to the undamaged samples, at 32000 Hz,
  which ffprobe and ffmpeg's output report; at frame 20 ffmpeg printed "audio config changed"
  and its last three frames differ.
