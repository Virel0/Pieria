# How ffmpeg writes HLS chunks in MPEG-TS, as observed

Melete's copy job has ffmpeg's HLS muxer write a chunk per video keyframe, as MPEG-TS, from a copied H.264 stream and its audio. `pieria_ts::Writer` writes the same chunks. ITU-T H.222.0, which is free, defines the transport stream itself. It leaves many choices to the muxer: packet IDs, when to send a clock reference, how to group audio into PES packets, which times to write. Players have only ever met ffmpeg's choices in Melete's streams, so the writer makes the same ones. They were learned by observing ffmpeg's output, as recorded here.

FFmpeg's source wasn't read. The model that wrote this code may have met descriptions of ffmpeg's behaviour in its training. Every rule below was confirmed against ffmpeg's own chunks, and the last check compares whole chunks byte for byte.

## Files observed

All were made with ffmpeg 9.0.2 as a black box, from generated picture (`testsrc2`, 64×48 to 320×240) and tone:
- **Video:** H.264 from x264 with B-frames, at 2, 23.976, 24, 25, 30 and 60 frames per second. Variations:
  - keyframes every half second to every 10 seconds;
  - open-GOP keyframes (x264's `open-gop`);
  - x264's access unit delimiters (`aud`), four slices per picture (`slices=4`), and parameter sets repeated in the stream (`repeat-headers`);
  - a file starting at 10 seconds, and starts 30 and 50 ms late.
- **Audio:**
  - AAC from ffmpeg's encoder at 44.1 and 48 kHz, and HE-AAC from Apple's encoder through ffmpeg's wrapper;
  - AC-3 at 96 and 448 kb/s;
  - E-AC-3 at bit rates chosen to give frames around the grouping limit below;
  - MP3 at 8 to 48 kHz;
  - Opus.
- **Containers:** Matroska and MP4.

Each went through Melete's copy job's options for an MPEG-TS stream:

```sh
ffmpeg -copyts -i file:INPUT -map 0:0 -map 0:1 -c:v copy \
  -bsf:v h264_mp4toannexb,dump_extra=freq=keyframe -c:a copy -avoid_negative_ts disabled \
  -hls_segment_options avoid_negative_ts=disabled -f hls -hls_time 0.001 -hls_list_size 0 \
  -hls_segment_type mpegts -start_number 0 -hls_segment_filename 'c%d.ts' ffmpeg.m3u8
```

Also once with Melete's seek: `-noaccurate_seek -ss 20.001`, and its filter dropping audio before the keyframe. Scripts outside the repository dumped every transport packet's header, adaptation field and PES header, and split the video into NAL units.

## Tables

| What | Observed |
|---|---|
| First in every chunk | a service description table (packet ID 0x11, ETSI EN 300 468); then the program association table; then the program map. Never repeated within a chunk, even one 10 seconds long |
| Association table | transport stream 1, version 0; program 1, its map on packet ID 0x1000 |
| Program map | program 1, version 0; the clock on the video's packet ID; no program descriptors |
| Packet IDs | 0x100 for the video, 0x101 for the audio, in the order the streams were mapped |
| Table packets | a pointer field of 0, the section, then 0xFF to the packet's end |
| Continuity counters | every packet ID's counter runs on from chunk to chunk, the tables' too |

Streams in the map, with the stream ID of their PES packets:

| Codec | Stream type | Descriptors | Stream ID |
|---|---|---|---|
| H.264 | 0x1B | none, even with a language set | 0xE0 |
| HEVC | 0x24 | registration `HEVC` | 0xE0 |
| AAC and HE-AAC | 0x0F | language | 0xC0 |
| AC-3 | 0x81 | registration `AC-3`, then language | 0xBD |
| E-AC-3 | 0x87 | registration `EAC3`, then language | 0xBD |
| MP3 at 32, 44.1 and 48 kHz | 0x03 | language | 0xC0 |
| MP3 at 8 to 24 kHz | 0x04 | language | 0xC0 |
| Opus | 0x06 | registration `Opus`, and an extension descriptor | 0xBD |

- **Language descriptor:** ISO 639, the three letters and an audio type of 0. It's written whenever the input gives a language: `und` from an MP4 with none set, nothing from a Matroska file with none set.
- **Several audio streams:** all used stream ID 0xC0, in a file from ffmpeg's plain MPEG-TS muxer.

## Times

- **Every time moves by 1.4 seconds.** With `-copyts`, each PES time is the input's own time plus 126,000 ticks of the 90 kHz clock, wrapped to 33 bits. A frame at 0 is written at 126,000, at 10 s at 1,026,000, and after the seek to 20 s at 1,926,000. With a picture every half second, the first decode time, −1 s, is written as 36,000.
- **Rescaling:** times reach the muxer rescaled from the input's time base to 90 kHz, to the nearest tick. An MP3 decode time of −1,105/48,000 s is written 2,072 ticks early.
- **The 44.1 and 22.05 kHz exception:** these are audio files remuxed to MP4 from Matroska, so their frame times jitter by a millisecond. In 17 of their 25 audio PES packets, the time ffmpeg wrote is 2 to 5 ticks later than the rounded one. Converting the source's times is the caller's job, so the writer isn't concerned. The caller matching ffmpeg has to work this out.
- **Decode time in the PES header:** present only when it differs from the presentation time; audio's never does.
- **Clock reference:** in the first packet of a video PES packet, its base 63,000 ticks (0.7 s) below the PES packet's written decode time; reserved bits set, extension 0. Like the PES times, it wraps: a written decode time of 36,000 gives 2³³ − 27,000.
- **When there's no clock reference:** a frame that isn't a keyframe gets none while its input decode time is below 0. A keyframe always gets one.
  - Before 0: the second frames' input decode times, −42 ms (24 fps), −40 ms (25 fps), −34 ms (30 fps), −17 ms (60 fps), −500 ms (2 fps) and −12 ms (a file starting 30 ms late), got none; the first frame at or after 0 got one.
  - At or after 0: every later video PES packet got one, in every file, whatever its spacing: 2 to 60 frames per second.
- **No packets for the clock alone,** and no clock reference on the audio's packets, even with half a second between pictures.

## Packets

- **Video PES packets:**
  - one per frame;
  - a length of 0;
  - flags byte 0x80 (no data alignment indicator).
- **Audio PES packets:**
  - their length set;
  - frames grouped: a frame starts a new PES packet when adding it would take the data past 2,930 bytes, or when its decode time is 31,500 ticks (0.35 s) or more after that of the packet's first frame.
  - **Size limit:** E-AC-3 frames of 976 and 978 bytes: three totalling 2,930 shared a packet, while 978, 976 and 978 (2,932) went two to a packet. Seven AC-3 frames of 384 bytes (2,688) shared one; an eighth (3,072) didn't.
  - **Time limit:** 17 AAC frames at 48 kHz shared a packet, the last starting 30,720 ticks after the first; an 18th, at 32,640, started a new one. 15 MP3 frames at 48 kHz (30,240) shared one; a 16th, at 32,400, didn't. Any limit between 30,720 and 32,400 fits; 31,500 is half the clock reference's lead.
  - **Chunk end:** the held frames are written at the chunk's end, so no PES packet spans two chunks.
  - **Where a packet lands:** it's written when the frame that doesn't fit arrives, or at the chunk's end. So with frames given in decode order, it lands after the video frames decoded before that frame. That's why ffmpeg's chunks list audio frames a little out of strict decode-time order (`docs/observations/remux-timing.md`).
- **Frame order:** decode-time order across the streams, the video first at a tie.
- **Chunk boundaries:** a chunk starts at each video keyframe; audio frames go into whichever chunk is open when they arrive in that order.
- **Adaptation field, first packet:**
  - **Video keyframe:** random access (0x40) and the clock reference flag (0x10).
  - **Other video frames:** the clock reference flag, when there is one.
  - **Every audio PES packet:** random access.
- **Stuffing:** in the adaptation field of a PES packet's last packet, as 0xFF bytes after a flags byte of 0. A field of length 0 when one byte is short. No packet carries anything after the PES packet's data.

## H.264 access units

The video's NAL units, in each PES packet:

1. **An access unit delimiter,** `00 00 00 01 09 F0`, unless the frame has one of its own. x264's delimiters, which come after its SEI in the first frame, got none added.
2. **For a keyframe, the configuration record's parameter sets,** unless the frame's units start with exactly those bytes: each SPS, then each PPS, after a 4-byte start code. This applies to open-GOP keyframes too: a non-IDR I-slice after a recovery point SEI.
3. **The frame's units.** In a frame with an IDR slice and no SPS and PPS of its own before it, the record's parameter sets go again right before the first IDR slice. That happens once, however many slices: with four slices per picture, once.
   - **Start codes:** the first unit written for the frame (the parameter sets included) and every SPS and PPS get a 4-byte start code. The others get a 3-byte one.

Every frame case observed:

| Frame's units | Keyframe | Written |
|---|---|---|
| SEI, IDR (x264's first) | yes | AUD, SPS, PPS, SEI, SPS, PPS, IDR (3-byte) |
| IDR | yes | AUD, SPS, PPS, IDR (3-byte): the parameter sets put before the slice already start the frame, so none are added before it |
| SEI, I slice (open GOP) | yes | AUD, SPS, PPS, SEI, I (3-byte) |
| P or B slices | no | AUD, first slice (4-byte), the others (3-byte) |
| SEI, AUD, IDR (x264's `aud`) | yes | SPS, PPS, SEI, AUD (3-byte), SPS, PPS, IDR (3-byte) |
| AUD, IDR | yes | SPS, PPS, AUD, SPS, PPS, IDR (3-byte) |
| SPS, PPS, IDR (`repeat-headers`) | yes | AUD, SPS, PPS, IDR (3-byte) |

A frame with an SPS but no PPS before its IDR slice wasn't observed. The writer adds the record's parameter sets unless it has both.

## HEVC access units

Melete copies HEVC into fMP4 only, so its command line has no HEVC case for MPEG-TS. The
observations used its H.264 command with HEVC's conversion in place of H.264's:
`-bsf:v hevc_mp4toannexb,dump_extra=freq=keyframe`. Sources were x265 streams in Matroska,
half a second of 64×48 or 256×128 at 25 fps with B-frames and a keyframe every 6 frames, an
IDR picture then a CRA picture with its RASL pictures:
- the slice alone in each keyframe, the parameter sets and an SEI message in the record;
- the same sets repeated in each keyframe (x265's `repeat-headers`);
- two slices per picture (`slices=2`);
- x265's own access unit delimiters (`aud`), and delimiters added by ffmpeg's `hevc_metadata`
  to the first and the second kind.

In each PES packet:

1. **An access unit delimiter,** `00 00 00 01 46 01 50` (type 35, `pic_type` 2), unless the
   frame has one of its own anywhere.
2. **For a keyframe, every unit of the record's arrays,** in their order (VPS, SPS, PPS, SEI
   here), unless the frame's units start with exactly those bytes. IDR and CRA keyframes alike.
3. **The frame's units,** with every unit of the record again in an IRAP picture (one with a
   slice of types 16 to 23): before the frame's own first VPS, SPS or PPS ahead of that slice,
   else right before the slice. Unlike H.264's, this happens whatever parameter sets the frame
   has of its own. With two slices, once.
   - **Where:** with `repeat-headers`, whose sets equal the record's, the order can't be told
     from the bytes. Two x265 streams of different sizes joined into one Matroska file told it:
     at the second stream's IDR picture ffmpeg wrote the delimiter, the record's (first
     stream's) sets, then the frame's own, then the slice.
   - **Start codes:** every unit, the first and the slices included, gets a 4-byte start code.

| Frame's units | Keyframe | Written |
|---|---|---|
| IDR or CRA | yes | AUD, VPS, SPS, PPS, SEI, slice |
| IDR, IDR | yes | AUD, VPS, SPS, PPS, SEI, IDR, IDR |
| VPS, SPS, PPS, SEI, IDR | yes | AUD, VPS, SPS, PPS, SEI, VPS, SPS, PPS, SEI, IDR |
| AUD, IDR or AUD, CRA | yes | VPS, SPS, PPS, SEI, AUD, VPS, SPS, PPS, SEI, slice |
| AUD, VPS, SPS, PPS, SEI, IDR | yes | VPS, SPS, PPS, SEI, AUD, VPS, SPS, PPS, SEI, VPS, SPS, PPS, SEI, IDR |
| a slice, or two | no | AUD, the slices |
| AUD, slice | no | AUD, slice |

ffmpeg's chunks of the joined file still put the first stream's sets before the second's in
each of its keyframes: its own decoder then decoded only 20 of the second stream's 25 frames
(45 of 50 in all), reporting missing references. So the writer departs from
ffmpeg there: in a frame bringing a VPS, SPS or PPS of its own whose bytes differ from the
record's set of the same kind and ID, that record set is left out, before the frame and inside
it. Pieria's copy of the same frames from AVI then decoded all 50 frames, to the AVI file's
MD5s. Frames with no sets of their own, or the record's very sets, are written as ffmpeg
writes them.

The program map lists HEVC with stream type 0x24 and a registration descriptor `HEVC`; the
tables, times, clock references and packets are otherwise as for H.264. The check: a stream
from x265 through ffmpeg's MPEG-TS muxer, which adds a delimiter to each frame and keeps the
parameter sets in each keyframe, copied into Matroska and into AVI. Pieria's chunks of either
equal ffmpeg's chunks of the Matroska file byte for byte, once its service description table's
packets are taken out (`crates/pieria-cli/tests/remux_hevc.rs`).

## ADTS headers

ffmpeg puts an ADTS header before each raw AAC frame. Its layout is the one `docs/observations/aac-setup-data.md` records. In 892 headers from 5 files (AAC at 44.1 and 48 kHz from Matroska and MP4, HE-AAC from MP4):
- The bit after the sync word is 0, then layer `00` and the no-CRC bit set.
- The profile is the config's object type less 1: 1 for LC and for HE-AAC, whose config gives LC as its core.
- The rate index is the config's: the core's 24 kHz for HE-AAC at 48 kHz. Then a 0 bit.
- The channel configuration is the config's.
- The 4 bits after it are 0; then the frame's length, header included.
- The 11 bits after the length are all 1, and the last 2 bits are 0.

ffmpeg refused to write a 7.1 stream from its own encoder, saying ADTS has no room for a channel configuration above 7. For 2.1 (configuration 0, a program configuration in the config), it wrote configuration 0 and put a program configuration element at the start of the first frame only (1 of 95 frames). The writer refuses both, and object types above 4.

## Opus

ffmpeg writes Opus too: stream type 0x06, registration `Opus`, an extension descriptor, and a header before each packet's data. The writer doesn't write Opus yet.

## The check

For 30 sources, `crates/pieria-ts/examples/hls_chunks.rs` gave the writer the source's frames, read with Pieria's MP4 reader and rescaled to 90 kHz. It got:
- **23 sources** in every layout above, Matroska ones remuxed to MP4 for the reader;
- **6 MP4 files** made directly;
- **Apple's HE-AAC** in MP4.

It split the frames into chunks at each video keyframe, as ffmpeg does, and wrote them. 53 of the 58 chunks equal ffmpeg's byte for byte once its service description table's packets are taken out. The other 5 differ only in the audio PES times described above. `crates/pieria-ts/tests/write.rs` repeats the check on four of the files, which `tests/files/make.sh` makes.
