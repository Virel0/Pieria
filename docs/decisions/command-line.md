Decision: Hosts run Pieria as the `pieria` command (crate `pieria-cli`). `pieria probe FILE`
prints the file's report as one line of JSON on standard output: `pieria-probe`'s own types,
serialized with serde through that crate's optional `serde` feature, so a host can read them back
into the same types. Codecs, containers and stream kinds are lower-case names (`h264`,
`matroska`, `"kind": "video"`), profiles snake_case (`aac_lc`), a codec Pieria doesn't name is
`{"other": "…"}`, times are whole nanoseconds, and what isn't known is `null`. `pieria remux
FILE DIR --video N [--audio N] --starts NS,... [--from SEGMENT] [--format fmp4|ts]
[--offset-ms MS] [--dolby-vision] [--dolby-vision-81]` copies a video stream and one audio
stream, chosen by their places in the report, into HLS segments in DIR that start at the
keyframes shown at `--starts` (nanoseconds, as `pieria keyframes` prints them), from segment
`--from` on (`docs/decisions/remux.md`); `--dolby-vision-81` copies Dolby Vision profile 7 as
profile 8.1 (`docs/decisions/dolby-vision-conversion.md`). Without `--video`, `pieria remux FILE
DIR --audio N --starts NS,... [--from SEGMENT] [--format ts] [--offset-ms MS]` copies the audio
stream alone into MPEG-TS segments, each starting at the first frame shown at or after its start
(`docs/decisions/ts-audio-only.md`); `--format fmp4` gives status 4, the Dolby Vision options
status 2, and `--threads` changes nothing. In either form, a start that would leave its segment
missing gives status 5. `pieria remux FILE OUT --format mkv [--streams N,N,...]` copies streams
into one Matroska file instead (`docs/decisions/matroska-copy.md`), and prints `{"streams": [...],
"chapters": N, "attachments": N, "bytes": N}`. The exit status
tells a file to hand to another tool from one nothing can read: 2 for arguments not understood,
3 for a file that can't be read, 4 for one Pieria doesn't describe, 5 for one it reads but finds
damaged or past its limits, 1 for output that can't be written. A one-line message on standard
error says what happened, never the file's path or contents. JSON comes from serde 1.0.229 and
serde_json 1.0.154, the versions Melete pins, vetted as `docs/decisions/dependencies.md` asks:
permissive licences (MIT or Apache-2.0, with their own dependencies' allowed alternatives), one
long-standing maintainer with releases through 2026, no network, file or environment access in
their code, build scripts that only read Cargo's variables and the compiler's version, and unsafe
code only in number formatting, byte search (memchr) and the macro parser (syn).

`pieria subtitles FILE [STREAM] --to webvtt|ass|original` writes a text subtitle track to
standard output as WebVTT, as ASS, or, for an ASS or SSA track, as its own script (what Melete
gets from ffmpeg's `-c:s copy -f ass`). FILE is a subtitle file (SubRip, ASS, SSA or WebVTT,
told by its first lines), whose only stream is 0, or a Matroska or MP4 file, where STREAM is the
stream's place in the probe's report, as `keyframes` takes it, and by default its first
subtitle stream; its times count from the file's start (`Report::start_ns`), as ffmpeg's
conversion gives them. A stream that isn't text subtitles, or `original` for a track that isn't
ASS or SSA, gives status 4. `pieria subtitles FILE [STREAM] --pictures DIR` decodes a picture
subtitle stream instead (PGS from Matroska or a Blu-ray transport stream, DVB from Matroska or
a transport stream, VobSub from Matroska or MP4; by default the first picture subtitle stream),
saves each picture's rectangles in DIR, which must exist, as PNG files named
`{picture}-{rect}.png`, and prints `{"pictures": [...], "skipped": N, "skipped_pictures": M}`:
each picture's `start_ns`, `end_ns`, `width`, `height` and `rects` (`x`, `y`, `width`,
`height`, `forced`, `file`), its times from the file's start, the packets the decoder refused as
damaged, and the pictures too large to save as PNG within the limits (their RGBA size is checked
before it's made); both are passed over, and the job goes on. A picture ends when the next
starts if its own end (a DVB time-out, a container's duration) would run past it, as a list of
cues needs, so `end_ns` is `null` only for a last picture lasting until the next; a picture
left out still ends the one before. A text stream gives status 4, a missing DIR status 1, and
`--pictures` with `--to` status 2. `pieria fonts FILE [DIR]` prints the fonts attached to a Matroska
file as a JSON array of `index`, `file_name`, `mime_type` and `size`, the fields of Melete's own
list, and with DIR also saves each there as `font{index}`; a file without attachments gives
`[]`. `pieria licences` prints the copyright notice and licence of what is built into the
program under its own licence: Noto Sans, the fallback font for burned-in subtitles, under the
SIL Open Font License 1.1 (`fallback-font.md`), then the libraries linked in and the headers
translated into its sources (`dependency-licences.md`).

`pieria loudness FILE [STREAM]` measures an audio stream by EBU R 128, the stream at that place in
the report or the first audio stream, as Melete's `-map 0:a:0` picks it, and prints one line of
JSON: `integrated_lufs`, `range_lu`, `true_peak_dbtp`, `sample_peak_dbfs`, ReplayGain 2.0's
`replaygain_gain_db` and `replaygain_peak` (the true peak as a fraction of full scale), and
`samples`, the samples per channel measured; a value the audio doesn't have, such as silence's
loudness, is `null`. `pieria loudness --album FILE...` measures each file's first audio stream
and prints `{"tracks": [...], "album": {...}}`, the album measured as its tracks played one after
another (`Meter::album`), for ReplayGain's album gain. A stream Pieria doesn't decode
(`docs/decisions/audio-decoding.md`) gives status 4, so the host runs ffmpeg instead; in an
album, any file that fails stops the whole with its status, as an album gain from some of its
tracks would be wrong for all of them.

`pieria convert [--threads N] FILE OUT --to alac [--channels 1|2|6] [--levels CENTRE,SURROUND,LFE]
[--compress OPTIONS] [--tag KEY=VALUE]...` writes the first audio stream as ALAC in an M4A file at
OUT, with the tags given (`audio-conversion.md`), folded down to 1, 2 or 6 channels as ffmpeg's
`-ac` does, or to stereo at the levels given as Melete's `aresample` downmix does (`downmix.md`),
then compressed with `acompressor`'s options, as `threshold=0.063:ratio=3` (`compressor.md`); a
format other than `alac`, a stream Pieria doesn't decode or a layout ALAC can't take without
mixing gives status 4. The output is left as far as it got when the conversion fails.

`pieria convert [--threads N] FILE OUT --to eac3|ac3 [--stream N] [--bitrate KBPS] [--dialnorm DB]
[--format raw|mp4]` encodes an audio stream, the one at `--stream`'s place in the report or the
first, to E-AC-3 or AC-3 (`ac3-encoder.md`): a raw stream by default, or with `--format mp4` an
MP4 file made by the same writer as ALAC's M4A, its sample description from the first frame, an
edit list skipping the encoder's 256 samples of priming and the last frame only as long as the
audio left, as ffmpeg writes them (`docs/observations/m4a-writing.md`). The bit rate is in kbit/s,
ffmpeg's default for the channels when not given, and `--dialnorm` the dialogue level from 1 to 31
dB below full scale, 31 by default. Channels are put in AC-3's order by the speakers the stream
names; without names, one channel is mono, two stereo and six 5.1 in WAV's order. A rate other
than 32, 44.1 or 48 kHz is resampled to the lowest of those above it, or to 48 kHz, as ffmpeg
picked for every rate tried. A layout AC-3 has no place for, such as 7.1, 6.1 or 7.0, is folded
into 5.1 or 5.0 with the side pair as ffmpeg folds it (`downmix.md`), as are 7 and 8 channels
whose speakers aren't named, taken as 6.1 and 7.1; anything that doesn't fold gives status 4, and
settings the encoder refuses, such as a bit rate AC-3 doesn't have, status 2. Frames are made on
the threads given (`threads.md`), with the same bytes as on one. Transport streams aren't written
by `convert`: `pieria-ts` writes HLS segments, which `pieria remux` makes.

`pieria convert [--threads N] FILE OUT --to mp3 [--bitrate KBPS] [--channels 1|2] [--tag
KEY=VALUE]...` writes the first audio stream as an MP3 file at OUT (`mp3-conversion.md`): its rate
the nearest MP3 has, its bit rate in kbit/s the nearest the rate takes (LAME's default when not
given), more than two channels folded into stereo, an ID3v2.4 tag with the tags given and an Info
frame with the encoder's delay and padding. Frames are made on the threads given, with the same
bytes as on one. A stream Pieria doesn't decode, or fewer channels than `--channels` asks for,
gives status 4.

`pieria convert [--threads N] FILE OUT --to aac [--bitrate KBPS | --quality Q] [--channels 1|2]
[--format m4a|adts] [--tag KEY=VALUE]...` writes the first audio stream as AAC LC at OUT
(`aac-conversion.md`): an M4A file with the tags given and an edit list past the encoder's delay,
or with `--format adts` a raw stream. Its rate is the nearest AAC has, its bit rate an average one
in kbit/s (ffmpeg's default for the channels when not given) or a quality from 0 (best) to 9,
mono to 5.1 kept as they are, more channels folded into 5.1 and `--channels` folding into mono or
stereo. Frames are made on the threads given, with the same bytes as on one. A stream Pieria
doesn't decode, a layout it doesn't code or fold (quad, 2.1), or fewer channels than `--channels`
asks for, gives status 4; a bit rate and a quality together give status 2.

`pieria silence [--threads N] [--noise LEVEL] [--duration SECONDS] FILE [STREAM]` prints an audio
stream's silences as ffmpeg's `silencedetect` finds them, as one line of JSON (`silence.md`).

`pieria trickplay FILE DIR --width W [--height H] [--interval SECONDS] [--columns N] [--rows N]
[--stream N] [--api auto|vulkan|vaapi|nvdec|cpu] [--threads N]` writes seek-bar previews from a
video's keyframes into DIR as JPEG sheets and prints Melete's index of them as one line of JSON
(`trickplay.md`). `pieria black-frames FILE [STREAM] [--start SECONDS] [--length SECONDS]
[--threshold LEVEL] [--width W] [--api auto|vulkan|vaapi|nvdec|cpu] [--threads N]` prints each
second's share of black over a window of a video as ffmpeg's `blackframe` measures it
(`black-frames.md`). Both refuse a stream they don't decode with status 4. `--api cpu` decodes
H.264, H.265 and AV1 on the processor (`h264-cpu-path.md`, `hevc-cpu-path.md`,
`av1-cpu-path.md`).

`pieria audio-check [--start-ms N] [--duration-ms N] FILE [STREAM]` prints times and channels
worth listening to in a file's sound: brief mutes, sudden steps, short loops, sustained peaks,
and gaps or overlaps in the timeline (`audio-check.md`).

`pieria check [--max-bytes N] [--max-ms N] FILE` samples a file within those limits and prints one
line of JSON: its tracks, which are silent, damaged, the same as another or cut off at a lossy
source's frequency, whether subtitles hold dialogue, and what it couldn't tell. `pieria check-source`
does it through a host's ranged reads (`check-source.md`).

`pieria identify FILE [--full]` prints what a file really is and whether that fits its name, for
any file that can be read (`identify.md`).

`pieria nvenc-encode IN OUT --width W --height H --fps N[/D] --codec h264 [--qp N | --bitrate B
[--rate-control cbr|vbr]] [--device N] [--gop N] [--pixel-format nv12|yuv420p] [--preset p1..p7]
[--tuning high-quality|low-latency|ultra-low-latency] [--lookahead N] [--aq] [--frames N]` encodes
raw 4:2:0 pictures to an H.264 Annex B file with NVIDIA's NVENC (`nvenc.md`). Its options and
summary are `pieria gpu-encode`'s, so the two encoders compare directly: QP 23 by default,
`--bitrate` in bits per second (or with `k` or `M`) and VBR unless `--rate-control cbr`, segments
of two seconds of pictures by default, and one line of JSON with the settings, `segments`,
`frames`, `bytes`, `wall_seconds`, `setup_seconds` and `encode_seconds` (the time spent in the
encoder, without reading the input or writing the output). `--device` numbers CUDA devices, not
Vulkan's, and `--quality-level` isn't taken, as NVENC has no such setting; NVIDIA's preset (P4 by
default), tuning (high-quality by default), lookahead and adaptive quantisation are NVENC's own
options. No NVIDIA driver, no such CUDA device or an older driver gives status 4, settings NVENC
can't take status 2, and a driver that refuses or fails status 5.

`pieria transcode FILE DIR --video N --starts NS,... --codec h264|h265 ...` decodes, processes
and encodes a video stream on the GPU and converts an audio stream to AAC, into HLS segments
starting at `--starts` (`docs/decisions/transcode.md`), and prints one line of JSON: the
decoder's and encoder's interfaces and devices, the codec and format, the pictures' size and
depth, and `segments`, `pictures`, `video_bytes`, `audio_frames` and `wall_seconds`. With
`--format mp4|mkv` it writes one file instead, OUT, and takes no `--starts`. `--speed live` has the
processor's H.265 encoder keep up with playing, with `--encoder cpu` and a `--bitrate`; `usual` is
the default.

On Linux the command locks itself in before it reads a file (`locked-in.md`). `pieria lock` prints
which parts of the lock are on, as one line of JSON, and `--require-lock` before any command gives
status 6, which nothing else does, unless all of them are.

Why: Melete starts Pieria as a separate process, as it does ffmpeg, so a crash or a hostile file
can't take the server down, and it needs to tell from the status alone whether to fall back to
ffprobe or ffmpeg. The subtitle and font commands take the places of Melete's ffmpeg runs one
for one, so their output is what Melete already stores and serves. The loudness command takes
the place of Melete's `loudnorm` run for ReplayGain at import, and gives what Melete reads from
it (integrated loudness and true peak) with the gain and peak Melete writes, in units a host
needn't guess; the album form measures what Melete approximates from its tracks' loudness and
lengths. Writing JSON by hand for
every type would duplicate serde, which Melete already depends on, and the same types on both
sides keep the server and the engine agreeing on one description.

Date: 2026-12-07
