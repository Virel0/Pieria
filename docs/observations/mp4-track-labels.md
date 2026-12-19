# MP4 track names and roles, as observed

ffmpeg 9.0.2's MP4 writer was run with `-metadata:s:… title=…` and `-disposition:…` on video,
audio and timed text tracks, the atoms it wrote dumped, and the files read back with ffprobe
9.0.2 (`crates/pieria-probe/tests/files/make.sh`, `labels.mp4`).

## What ffmpeg writes

- A track's title as a `name` atom in the track's user data (`trak`'s `udta`): its body is the
  title's bytes, with no length, language or terminating zero (`Main audio`, 10 bytes).
  Apple's QuickTime File Format lists `name` among user data types as the name of the object.
- Each role as a `kind` atom beside it: four bytes of version and flags (zero), then a scheme
  and a value, each ended by a zero. The scheme was always `urn:mpeg:dash:role:2011`; the values
  for each disposition were:

  | Disposition | Value |
  |---|---|
  | `comment` | `commentary` |
  | `hearing_impaired`, `captions` | `caption` |
  | `visual_impaired`, `descriptions` | `description` |
  | `forced` | `forced-subtitle` |
  | `dub` | `dub` |

  `original`, `karaoke`, `lyrics` and `clean_effects` wrote no `kind` atom. A track with two
  dispositions got two atoms.
- Copying the file to QuickTime (`.mov`) dropped the `kind` atoms.

## What ffprobe reads

- Each `kind` atom as its disposition: `commentary` as `comment`, `caption` as
  `hearing_impaired` and `captions`, `description` as `visual_impaired` and `descriptions`,
  `forced-subtitle` as `forced`.
- No `title` tag from the `name` atom, in MP4 or QuickTime files: ffprobe lists the handler's
  name (`SoundHandler`) and the language only.
