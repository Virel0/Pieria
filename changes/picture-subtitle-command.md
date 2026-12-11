### Added

- `pieria subtitles FILE [STREAM] --pictures DIR` saves a picture subtitle stream's pictures as
  PNG files and lists them with their times as JSON, each ending no later than the next starts: PGS from Matroska and Blu-ray transport
  streams, DVB from Matroska and transport streams, VobSub from Matroska and MP4.
- The probe names PGS in Blu-ray transport streams (stream type 0x90) and VobSub in MP4
  (`mp4s`, object type 0xE0) as picture subtitles, and `pieria-mp4` reads an `mp4s` sample
  entry's atoms.
