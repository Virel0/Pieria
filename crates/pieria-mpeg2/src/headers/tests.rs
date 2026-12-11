use super::*;

/// Bits written most significant first.
struct Writer(Vec<u8>, u32);

impl Writer {
    fn put(&mut self, n: u32, v: u32) {
        for i in (0..n).rev() {
            if self.1.is_multiple_of(8) {
                self.0.push(0);
            }
            if (v >> i) & 1 == 1 {
                *self.0.last_mut().unwrap() |= 0x80 >> (self.1 % 8);
            }
            self.1 += 1;
        }
    }
}

#[test]
fn reads_a_sequence_header_and_its_extensions() {
    let mut w = Writer(Vec::new(), 0);
    w.put(12, 720);
    w.put(12, 576);
    w.put(4, 2); // 3:4 display
    w.put(4, 3); // 25 frames a second
    w.put(18, 0x3FFFF);
    w.put(1, 1);
    w.put(10, 112);
    w.put(1, 0);
    w.put(1, 0); // default intra matrix
    w.put(1, 1); // non-intra matrix: 17 everywhere
    for _ in 0..64 {
        w.put(8, 17);
    }
    let body = w.0;
    let (s, m) = sequence_header(&body, 0).unwrap();
    assert_eq!(
        (s.width, s.height, s.aspect_ratio, s.frame_rate_code),
        (720, 576, 2, 3)
    );
    assert_eq!(m.0[0], DEFAULT_INTRA);
    assert_eq!((m.0[1], m.0[3]), ([17; 64], [17; 64]));
    assert_eq!(s.frame_rate(), Some((25, 1)));
    assert_eq!(s.sample_aspect_ratio(), Some((16, 15)));

    let mut w = Writer(Vec::new(), 0);
    w.put(8, 0x48); // Main profile, Main level
    w.put(1, 0); // interlaced
    w.put(2, 2); // 4:2:2
    w.put(2, 1); // width + 4096
    w.put(2, 0);
    w.put(12, 0);
    w.put(1, 1);
    w.put(8, 0);
    w.put(1, 1); // low delay
    w.put(2, 1);
    w.put(5, 0);
    let mut s2 = s;
    sequence_extension(&mut Bits::new(&w.0), &mut s2, 0).unwrap();
    assert_eq!(
        (s2.width, s2.chroma, s2.progressive, s2.low_delay),
        (720 + 4096, ChromaFormat::Yuv422, false, true)
    );
    assert_eq!(s2.frame_rate(), Some((50, 1)));
    assert_eq!(s2.coded_height(), 576);
}

#[test]
fn refuses_what_it_does_not_decode() {
    let ext = [0x48, 0x60, 0x00, 0x00, 0x00, 0x00];
    let mut s = sequence_header(&[0x2D, 0x02, 0x40, 0x23, 0, 0, 0, 0], 0)
        .unwrap()
        .0;
    assert!(matches!(
        sequence_extension(&mut Bits::new(&ext), &mut s, 0),
        Err(Error::Unsupported { .. })
    ));
    assert!(matches!(
        sequence_header(&[0, 0, 0, 0x23, 0, 0, 0, 0], 0),
        Err(Error::Invalid { .. })
    ));
    assert!(matches!(
        sequence_header(&[0x2D, 0x02], 0),
        Err(Error::Truncated { .. })
    ));
    assert!(matches!(
        picture_header(&[0, 0x20, 0, 0], 0),
        Err(Error::Unsupported { .. })
    ));
}

#[test]
fn takes_a_display_size_of_zero_as_none() {
    let mut s = sequence_header(&[0x2D, 0x02, 0x40, 0x23, 0, 0, 0, 0], 0)
        .unwrap()
        .0;
    // Video format 5, no colour description, display size 0 × 576.
    let mut w = Writer(Vec::new(), 0);
    w.put(3, 5);
    w.put(1, 0);
    w.put(14, 0);
    w.put(1, 1);
    w.put(14, 576);
    display_extension(&mut Bits::new(&w.0), &mut s, 0).unwrap();
    assert_eq!(s.display_size, None);
    // 720 × 576 at 3:4 display: 16:15 samples, from the picture's size.
    assert_eq!(s.sample_aspect_ratio(), Some((16, 15)));
}
