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
  cues, and a file of more than 32 MiB without them gives no stream ends. An MP3's frames are
  counted against its header's count only with `--full`.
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
