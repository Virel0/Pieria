# Display matrices, as observed

How ffmpeg and ffprobe 9.0.2 read the matrix a file shows its pictures with, and what ffmpeg does
with it when it transcodes and copies. Both were run as black boxes on files made for this; their
source wasn't read. Apple's QuickTime File Format lays out the matrix (`a b u c d v x y w`) and
RFC 9559 Matroska's projection; what ffprobe calls "rotation" is neither's term.

## What ffprobe reports

- **Rotation** is `-atan2(b / hypot(b, d), a / hypot(a, c))` in degrees, its fraction left out:
  `-display_rotation 30` is written as 56756 and 32768 and read as 29. It counts counterclockwise,
  90 for a picture to be turned a quarter to the left, and half a turn is -180. Scaling doesn't
  change it, and `u`, `v`, `w`, `x` and `y` don't either. A matrix with a column of zeros gives 0.
- **No matrix** is listed for the identity. The identity with a move or a scale is listed, with
  rotation 0.
- **The movie header's matrix** is applied after the track header's: 90 in both is listed as -180.
- **Mirror images** have a negative determinant `ad - bc`. ffprobe names them only through the
  matrix it prints: flipped left to right is rotation -180, top to bottom 0.
- **Matroska** projections are read when rectangular, with pitch 0 and yaw 0 or ±180. Yaw 180 flips
  the picture left to right, then the roll turns it. Any other pitch or yaw gives no matrix. A roll
  of 270, outside RFC 9559's range, is read as -90, where Pieria leaves the projection out
  (`docs/decisions/matroska-reader.md`).

## What the picture becomes

A picture is shown right when it's flipped top to bottom if the determinant is negative, then turned
counterclockwise by the rotation. That gives ffmpeg's own pictures to the byte for the three turns
and four mirror images of a lossless decode (`crates/pieria-cli/tests/files/turned-176x144.crcs`).

- ffmpeg turns the picture **before the filters** it's given: a 128x72 picture turned by 90 degrees
  and `scale=-2:64` gives 36x64, `scale=64:-2` gives 64x114.
- A quarter turn swaps the **pixel shape**: 4:3 becomes 3:4.
- The **chroma location** tag stays as it was, though the samples were turned with the picture.
- **Angles between quarters** are drawn turned within the picture's own size, corners cut off.

## What copies keep

- **MP4 and HLS in fMP4** keep the matrix's values, the movie header's folded in.
- **HLS in MPEG-TS** loses it: nothing in the stream says it, so players show the picture unturned.
- **Matroska** gets a projection with roll 90, 180 or -90, or the angle itself (29.9996 for 30). A
  mirror image gets yaw 180, and the roll that is left:

  | ffprobe's rotation, mirrored | Yaw | Roll |
  |---|---|---|
  | -180 | 180 | 0 |
  | 90 | 180 | -90 |
  | -90 | 180 | 90 |
  | 0 | 180 | 180 |

  A matrix that also scales the picture gets none, so its turn is lost.
