### Changed

- `pieria pcm` decodes on a thread of its own while it converts and writes. On a low-power machine,
  20 minutes of MP3 take 45 % less time, AC-3 40 % and DTS 35 %. The bytes written are the same.
- `pieria convert --to flac` encodes on several threads (`--threads`), and takes about half the
  time by default. The files are the same.
- MP3 and DTS decode in about 15 % less time. Link-time optimization had slowed MP3 down by 12 %.
