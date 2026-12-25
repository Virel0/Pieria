use super::*;

/// Bits put together: numbers of a given width, and Exp-Golomb codes.
#[derive(Default)]
struct Bits(Vec<bool>);

impl Bits {
    fn u(mut self, width: u32, value: u32) -> Self {
        self.0.extend((0..width).rev().map(|b| value >> b & 1 == 1));
        self
    }

    fn ue(self, value: u32) -> Self {
        let width = 32 - (value + 1).leading_zeros();
        self.u(width - 1, 0).u(width, value + 1)
    }

    /// A NAL unit of these after `header`, closed by the stop bit.
    fn unit(self, header: &[u8]) -> Vec<u8> {
        let bits = self.u(1, 1).0;
        let bytes = bits.chunks(8).map(|c| {
            let byte = c.iter().fold(0, |byte, &bit| byte << 1 | u8::from(bit));
            byte << (8 - c.len())
        });
        header.iter().copied().chain(bytes).collect()
    }
}

/// H.264's sequence parameter set `id` for pictures of `width` by `height` macroblocks, of pixels
/// of `pixels` if given.
fn sps(id: u32, [width, height]: [u32; 2], pixels: Option<[u32; 2]>) -> Vec<u8> {
    let bits = Bits::default().u(8, 66).u(8, 0).u(8, 30).ue(id);
    let bits = bits.ue(0).ue(2).ue(1).u(1, 0);
    let bits = bits.ue(width - 1).ue(height - 1).u(3, 0b110);
    let bits = match pixels {
        None => bits.u(1, 0),
        Some([w, h]) => bits.u(1, 1).u(1, 1).u(8, 255).u(16, w).u(16, h).u(8, 0),
    };
    bits.unit(&[0x67])
}

fn pps(id: u32, sequence: u32) -> Vec<u8> {
    Bits::default().ue(id).ue(sequence).unit(&[0x68])
}

fn slice(picture: u32) -> Vec<u8> {
    Bits::default().ue(0).ue(7).ue(picture).unit(&[0x65])
}

#[test]
fn a_frame_has_the_shape_of_the_sequence_its_slices_name() {
    let mut shapes = Shapes::new(Codec::H264, true);
    // Two sizes from the start, as a stream may hold sequences it uses later or never.
    let sets = [sps(0, [80, 45], None), sps(1, [45, 36], Some([64, 45]))];
    shapes.read(0, &[&sets[0], &sets[1], &pps(0, 0), &pps(3, 1)]);
    assert_eq!(shapes.of(Some(0)), None, "no frame yet");
    for frame in 0..3 {
        shapes.read(frame, &[slice(0)]);
    }
    shapes.read(3, &[slice(3)]);
    // The first sequence replaced.
    shapes.read(4, &[sps(0, [45, 36], None), slice(0)]);
    let hd = ([1280, 720], [1, 1]);
    let wide = ([720, 576], [64, 45]);
    let square = ([720, 576], [1, 1]);
    let got = [0, 2, 3, 4, 9].map(|n| shapes.of(Some(n)).unwrap());
    assert_eq!(got, [hd, hd, wide, square, square]);
    assert_eq!(shapes.of(None), None);
}

#[test]
fn pixels_the_container_shapes_arent_the_streams() {
    let mut shapes = Shapes::new(Codec::H264, false);
    let first = sps(0, [45, 36], Some([64, 45]));
    shapes.read(0, &[first, pps(0, 0), slice(0)]);
    assert_eq!(shapes.of(Some(0)), Some(([720, 576], [1, 1])));
}

#[test]
fn many_changes_forget_the_oldest() {
    let mut shapes = Shapes::new(Codec::H264, true);
    shapes.read(0, &[pps(0, 0)]);
    for frame in 0..200 {
        let size = [10 + frame as u32 % 2, 9];
        shapes.read(frame, &[sps(0, size, None), slice(0)]);
    }
    assert_eq!(shapes.changes.len(), MOST);
    assert_eq!(shapes.of(Some(199)), Some(([176, 144], [1, 1])));
    assert_eq!(shapes.of(Some(0)), None);
}
