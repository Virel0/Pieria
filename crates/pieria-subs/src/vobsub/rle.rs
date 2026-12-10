//! The run-length code of a sub-picture's pixels: each code a run length and a 2-bit pixel
//! value, in 4, 8, 12 or 16 bits as the run needs (1 to 3, 4 to 15, 16 to 63, 64 to 255
//! pixels; a 16-bit code of length 0 runs to the line's end), each line ending on a byte.

/// The `width` × `height` pixels whose top field (lines 0, 2, 4…) starts at `fields[0]` in
/// `unit` and bottom field (lines 1, 3, 5…) at `fields[1]`. Lines the data doesn't reach stay
/// value 0, and runs past a line's end are cut.
pub(super) fn decode(unit: &[u8], fields: [usize; 2], width: usize, height: usize) -> Vec<u8> {
    let mut pixels = vec![0_u8; width.saturating_mul(height)];
    for (first, start) in fields.into_iter().enumerate() {
        let mut nibbles = Nibbles {
            data: unit.get(start..).unwrap_or_default(),
            at: 0,
        };
        for y in (first..height).step_by(2) {
            let line = pixels
                .get_mut(y * width..(y + 1) * width)
                .unwrap_or_default();
            if !nibbles.line(line) {
                break;
            }
        }
    }
    pixels
}

/// Reads data a nibble at a time.
struct Nibbles<'a> {
    data: &'a [u8],
    /// Nibbles read.
    at: usize,
}

impl Nibbles<'_> {
    fn next(&mut self) -> Option<u16> {
        let byte = *self.data.get(self.at / 2)?;
        let nibble = if self.at.is_multiple_of(2) {
            byte >> 4
        } else {
            byte & 0x0F
        };
        self.at += 1;
        Some(u16::from(nibble))
    }

    /// One code: a run length (0 for "to the line's end") and a pixel value.
    fn code(&mut self) -> Option<(usize, u8)> {
        let mut code = self.next()?;
        // Each step down a size has two more zero bits in front.
        for threshold in [0x4, 0x10, 0x40] {
            if code >= threshold {
                break;
            }
            code = code << 4 | self.next()?;
        }
        Some((usize::from(code >> 2), (code & 3) as u8))
    }

    /// Fills one line from the codes; false if the data ran out.
    fn line(&mut self, line: &mut [u8]) -> bool {
        let mut x = 0;
        while x < line.len() {
            let Some((run, value)) = self.code() else {
                return false;
            };
            let end = if run == 0 {
                line.len()
            } else {
                (x + run).min(line.len())
            };
            if let Some(pixels) = line.get_mut(x..end) {
                pixels.fill(value);
            }
            x = end;
        }
        // A line ends on a byte boundary.
        self.at = self.at.div_ceil(2) * 2;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_each_code_size_and_both_fields() {
        // Top field: 2 of value 1 (0x9), 5 of value 2 (0x16), then 9 more of value 3 cut to the
        // line (0x27 = 9 << 2 | 3); bottom field: to the line's end of value 3 (0x0003).
        let unit = [0x91, 0x62, 0x70, 0x00, 0x03];
        let pixels = decode(&unit, [0, 3], 8, 2);
        assert_eq!(pixels, [1, 1, 2, 2, 2, 2, 2, 3, 3, 3, 3, 3, 3, 3, 3, 3]);
        // A 12-bit code: 20 pixels of value 1 (0x051), then a 16-bit one: 70 of value 2 (0x011A).
        let unit = [0x05, 0x10, 0x11, 0xA0];
        let pixels = decode(&unit, [0, 0], 90, 1);
        assert!(pixels[..20].iter().all(|&p| p == 1));
        assert!(pixels[20..].iter().all(|&p| p == 2));
    }

    #[test]
    fn leaves_lines_the_data_does_not_reach() {
        // 2 then 3 (cut to 1) pixels of value 1, and nothing for line 2.
        assert_eq!(decode(&[0x9D], [0, 9], 3, 3), [1, 1, 1, 0, 0, 0, 0, 0, 0]);
    }
}
