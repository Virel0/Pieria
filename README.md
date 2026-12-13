# Pieria

A media engine in Rust for [Melete](https://github.com/Virel0/Melete),
[Mneme](https://github.com/Virel0/Mneme) and [Aoide](https://github.com/Virel0/Aoide), written
from the published specifications. It reads, repackages, decodes and encodes the media those apps
use, and nothing more.

Nothing is built yet: this is the groundwork. The first parts will read Matroska, MP4 and MPEG-TS
files, describe what is in them, and repackage them as HLS, so Melete can stop calling ffprobe
and ffmpeg for that.

- No network code, no telemetry, no logging: the app using Pieria hands it the bytes and decides
  what to show ([`SECURITY.md`](SECURITY.md)).
- Every file is treated as hostile: no panics on input, limits on what a file can make large,
  fuzzing for every parser.
- Video work goes to the GPU first, on NVIDIA, AMD and Intel.
- The rules and the reasons for them are in [`docs/decisions/`](docs/decisions).

## Licence

GPL-3.0-or-later ([`LICENSE`](LICENSE)), with an additional permission to ship through app stores
whose terms add usage restrictions ([`LICENSE-EXCEPTION`](LICENSE-EXCEPTION)). Dependencies are
permissively licensed only. The font built in for burned-in subtitles, Noto Sans, is under the
SIL Open Font License 1.1 ([`crates/pieria-ass/fonts/OFL.txt`](crates/pieria-ass/fonts/OFL.txt));
[`docs/decisions/dependency-licences.md`](docs/decisions/dependency-licences.md) lists what is
built in and translated, with its licence.

## Patents

The licence covers copyright only: it grants no patent licence. Some formats Pieria handles,
such as H.264, HEVC, VC-1, AAC and the DTS extensions, are covered by patents in some countries;
others, such as AV1, VP9 and Opus, come with royalty-free patent grants. Patent law differs from
country to country, and whether a use needs a licence depends on where and how it happens.
Whoever builds, ships or uses Pieria is responsible for any patent licence that use needs. This
isn't legal advice; the reasoning is in
[`docs/decisions/patents.md`](docs/decisions/patents.md).
