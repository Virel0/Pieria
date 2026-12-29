Decision: `pieria identify FILE [--full]` prints what a file really is as one line of JSON:
`pieria-identify`'s own types, versioned by `schema`. It reports facts and decides nothing. It
knows no malware, and no field or message calls a file safe, dangerous or fake. `null` is what
wasn't or couldn't be checked.

- **Kind.** `kind` is what the bytes are and `group` what such files are for: `media`,
  `subtitle`, `picture`, `font`, `book`, `comic`, `document`, `text`, `program`, `shortcut`,
  `script`, `installer`, `disk_image`, `archive` or `other`. The containers Pieria reads are told
  by its probe, the rest by signatures (`docs/observations/file-signatures.md`). A ZIP archive is
  told further by the names in its list. RAR, 7z and tar archives aren't, so a comic in one is an
  `archive`. A compound file may be a Windows Installer package or an old Office document, and
  isn't told apart. Text with a script's extension is a script.
- **Name.** `extension` is the name's, `extension_group` what such names promise, and
  `extension_fits` whether files of this kind go by it. An extension not known here gives `null`.
- **Reading.** `problem` is what Pieria's reader found wrong in a container it knows, and
  `unsupported` what it doesn't handle, which says nothing against the file.
- **Whole.** `whole` says whether a media file is all there: `cut_short` and `expected_size` from the
  sizes and counts its headers give, `duration_ns` and `duration_fits` from the length they give,
  and where each audio and video stream's packets end. An end within a fiftieth of the length, no
  less than two seconds and no more than a minute, counts as reaching it, since sound often stops
  before the picture. Where nothing in a file tells, as in a raw stream that ends with a whole
  frame, a field is `null`. By default a Matroska file's last blocks are found through its
  cues, and a file of more than 32 MiB without them gives no stream ends. The frames of
  an MP3 of more than 2 MiB are counted against its header's count only with `--full`.
- **What doesn't belong.** `unaccounted` lists the blocks of data in a media file that no stream or
  header accounts for: before it, after it, between its parts, in declared padding, in a part its
  format doesn't have, in packets of a stream it doesn't list (Matroska only), and among an MP4 or
  AVI file's media data where no index entry points. Each has its place, size and kind. A block
  counts from 64 KiB on, as writers leave small gaps of old data; a smaller one only if it's a
  program, shortcut, script, installer, disk image, archive or document. Zeros never count, nor do
  the tags music files end with, nor a movie atom an editor has freed. A stream missing from a
  transport stream's tables isn't looked for.
- **Zeros.** `empty` lists stretches of a megabyte or more of zeros outside padding, which a download
  leaves for the pieces it lacks. By default only those that end the file are found. Files of
  uncompressed sound aren't looked at, since silence is zeros too.
- **Attachments.** `attachments` lists the files attached to a Matroska file and the pictures in a FLAC,
  MP3 or MP4 file, up to 1,000: the type each claims, what its first bytes say it is, and whether
  the two agree (`type_fits`) and its name's extension does (`extension_fits`). Any font fits any
  font's type, since writers mix them up. A type not known here gives `null`.
- **Subtitle text.** `text` is there for a SubRip, WebVTT, ASS or SSA file, and for another text named
  as a subtitle. It counts the lines outside any cue, header or comment (`untimed`), and lists the
  lines that show more than 1,000 characters (`long`), base64 or hexadecimal of 256 characters or
  more on one line or over several (`encoded`), and commands (`commands`). The commands are a
  short list of common ones, matched as written, so another or a disguised one isn't named, and
  a film can quote one. Text after a blank line in a SubRip cue is the cue's up to ten lines, as
  players show it. Fonts and pictures in an ASS script are counted (`attached`) and not looked
  into. The first 4 MiB are read, or 32 MiB with `--full`. Subtitles inside a media file aren't
  looked at.
- **How much is read.** By default the start and the end, which `read` gives as `start_and_end`; with
  `--full`, everything. Raw audio files whose length only their frames tell are read whole in both,
  as `probe` reads them.
- **Media after other data** at a file's start is looked for within 1 MiB, or 64 MiB with `--full`.
- **Exit status** is 0 for any file that can be read, whatever it is, and 3 for one that can't.

Why: fake releases put an archive, a program or a script behind a film's name, and a host has to
know before it keeps one. Pieria reads the bytes already, so this takes no other library and
nothing on a network. What to do about a finding depends on the host and on where the file came
from, so that stays with the host, and a word like "safe" would promise more than was checked.

Date: 2026-12-28
