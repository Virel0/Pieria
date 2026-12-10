//! PGS's run-length coding of an object's pixels, as US patent 7,912,305 and the community
//! description lay it out: a byte other than 0 is one pixel of that colour; after a 0, the next
//! byte's top two bits say what follows: `00` a run of colour 0 as long as its six low bits,
//! `01` the same with fourteen bits of length (six, then a byte), `10` a run of six bits'
//! length of the colour in the next byte, `11` the same with fourteen bits. `00 00` ends a
//! line.

use pieria_core::Error;

/// The `width` × `height` pixels coded in `data`. A line longer than `width` is cut, a shorter
/// one (or a missing one) filled with colour 0, so a damaged object still shows what it can,
/// as a player would. Refused if `data` stops inside a code.
pub(super) fn decode(data: &[u8], width: usize, height: usize) -> Result<Vec<u8>, Error> {
    let mut pixels = vec![0_u8; width.saturating_mul(height)];
    let (mut x, mut y) = (0_usize, 0_usize);
    let mut i = 0_usize;
    let truncated = |i: usize| Error::Truncated {
        at: u64::try_from(i).unwrap_or(u64::MAX),
    };
    while y < height {
        let Some(&byte) = data.get(i) else {
            break;
        };
        let (colour, run, used) = if byte != 0 {
            (byte, 1, 1)
        } else {
            let flags = *data.get(i + 1).ok_or(truncated(i))?;
            let short = usize::from(flags & 0x3F);
            let long = |next: usize| -> Result<usize, Error> {
                let low = *data.get(next).ok_or(truncated(i))?;
                Ok(short << 8 | usize::from(low))
            };
            match flags >> 6 {
                0 if short == 0 => {
                    // The end of a line.
                    (x, y) = (0, y + 1);
                    i += 2;
                    continue;
                }
                0 => (0, short, 2),
                1 => (0, long(i + 2)?, 3),
                2 => (*data.get(i + 2).ok_or(truncated(i))?, short, 3),
                _ => (*data.get(i + 3).ok_or(truncated(i))?, long(i + 2)?, 4),
            }
        };
        i += used;
        let fits = run.min(width.saturating_sub(x));
        let start = y.saturating_mul(width).saturating_add(x);
        if let Some(line) = pixels.get_mut(start..start + fits) {
            line.fill(colour);
        }
        x = x.saturating_add(run);
    }
    Ok(pixels)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_each_code() {
        // Line 1: one pixel of 5, a run of 2 of colour 0, a run of 3 of 7. Line 2: a long
        // run of 70 of colour 0 cut to the width, then a long run of colour 9 past the end.
        let data = [
            5, 0, 2, 0, 0x83, 7, 0, 0, 0, 0x40, 70, 0, 0xC0, 0x40, 9, 0, 0,
        ];
        let pixels = decode(&data, 6, 2).unwrap();
        assert_eq!(pixels, [5, 0, 0, 7, 7, 7, 0, 0, 0, 0, 0, 0]);
    }

    #[test]
    fn fills_short_lines_and_refuses_cut_codes() {
        assert_eq!(decode(&[3, 0, 0, 4], 2, 2).unwrap(), [3, 0, 4, 0]);
        assert_eq!(decode(&[], 1, 1).unwrap(), [0]);
        assert!(matches!(
            decode(&[0], 1, 1),
            Err(Error::Truncated { at: 0 })
        ));
        assert!(decode(&[0, 0xC1, 2], 4, 1).is_err());
    }
}
