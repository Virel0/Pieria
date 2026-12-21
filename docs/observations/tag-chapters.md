# Chapters in music files' tags, as ffprobe reads them

ffprobe 9.0.2 was run with `-show_chapters` on files ffmpeg 9.0.2 wrote and on tags written by
hand (`crates/pieria-probe/tests/files/make.sh`, `chapters.*` and `chapters-v23.mp3`).

## ID3v2 chapter frames (MP3)

- ffmpeg's MP3 writer puts chapters in an ID3v2.4 tag as `CHAP` frames, each holding a `TIT2`
  title frame, after a `CTOC` table of contents listing them, as id3.org's ID3v2 Chapter Frame
  Addendum lays them out. Their byte offsets are 0xFFFFFFFF, unused.
- ffprobe gives each chapter its `CHAP` frame's start and end in milliseconds, in the order the
  tag holds the frames, not sorted: frames for 0.8, 0 and 1.5 s came out in that order. It read
  ID3v2.3's frames, with plain sizes, the same way.
- A `CHAP` frame without a title frame was titled by its element ID (`c2`).
- A `CHAP` frame was left out when one of its own frames had a whole header but a size running
  past the `CHAP` frame's end. One whose own frames area held only 7 bytes of anything, or zeros
  after its title, was kept; a frame of its own with an ID of `ab!@` was stepped over.
- A `CHAP` frame ending before it started was left out, with a warning (`Chapter end time 500
  before start 1000`). Pieria keeps it without an end, as its unit test asserts.

## Vorbis comment chapters (FLAC, Ogg)

- `CHAPTER001=00:00:00.000` and `CHAPTER001NAME=Opening` gave a chapter at 0 s titled
  `Opening`, in FLAC and Ogg Vorbis files alike; names in lower case (`chapter001`) too; a
  chapter without a `NAME` comment had no title; numbers needn't follow on (`CHAPTER010`).
- Each chapter ended where the next started, the last where the file did. The comments weren't
  listed among the stream's tags.
- Chapters ran in time order, not number order: `CHAPTER002` at 0.5 s and `CHAPTER001` at
  1.2 s gave chapter 2 first, ending at 1.2 s, then chapter 1, ending where the file did.
- A number given twice made one chapter, the later comment counting, not the two joined: two
  `CHAPTER001` starts gave the second's time, two `CHAPTER001NAME` comments the second's title
  (FLAC files written by hand, `chapters-twice.flac` among them).
- `CHAPTER1` (one digit) wasn't read as a start, though `CHAPTER1NAME` titled chapter 1; and
  a `NAME` comment before its chapter's start stayed a tag, not a title. Pieria reads both as
  chapter comments.
- The fraction of a second was read as a count of milliseconds, not a decimal fraction:
  `00:00:02.5` gave 2.005 s, `00:00:01.250` 1.25 s.
- ffmpeg's Opus writer wrote chapters given at 0, 0.8 and 1.5 s as `CHAPTER000=00:00:00.000`,
  `CHAPTER001=00:00:01.800` and `CHAPTER002=00:00:02.500`, a second late after the first, so
  no test reads chapters from it.
