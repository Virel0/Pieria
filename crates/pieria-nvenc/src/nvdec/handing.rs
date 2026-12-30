//! Where decoded pictures go: read out to host memory, or kept on the GPU for an encoder there.

use pieria_core::Limits;
use pieria_gpu::decode::{DecodeError, Frame};

use super::{Sink, check_statuses};
use crate::sys::{GpuPicture, Nvdec, Target};
use crate::{Error, sys};

/// Takes pictures that stay on the GPU.
pub type Lend = Box<dyn FnMut(GpuPicture)>;

/// Has a decoder keep its pictures on the GPU rather than read them out: each goes to `to`, and then
/// reaches the decoder's sink as a frame of the same size without samples.
pub struct Lending {
    /// The size the stream is said to have, which `size` was chosen for: pictures of another stop the
    /// decoder with [`Error::OtherSize`], none of them put out.
    pub of: [u32; 2],
    /// The even size NVDEC scales pictures to, or none for their own.
    pub size: Option<[u32; 2]>,
    /// The most bits a sample they come with, 8 or 10, or none for their own.
    pub depth: Option<u8>,
    /// Where pictures go.
    pub to: Lend,
}

/// Where a decoder decodes and its pictures go.
pub(super) struct Handing {
    /// The CUDA device's number.
    pub(super) device: u32,
    lent: Option<Lending>,
    /// The picture last read out.
    picture: Vec<u8>,
}

/// What reads or changes a picture's samples in host memory after decoding, given its size.
pub(super) type Mapping<'a> = &'a dyn Fn(&mut Vec<u8>, [u32; 2]);

/// A picture due out: its surface, place there and size, and what its frame says.
pub(super) struct Due {
    pub(super) slot: u8,
    /// Where in the surface it starts.
    pub(super) origin: [u32; 2],
    pub(super) size: [u32; 2],
    pub(super) order: i32,
    pub(super) tag: Option<u64>,
}

impl Handing {
    /// Reads pictures out from the CUDA device numbered `device`.
    pub(super) fn new(device: u32) -> Self {
        Self {
            device,
            lent: None,
            picture: Vec::new(),
        }
    }

    /// Keeps pictures on the GPU as `lending` says, from the next decoder opened on.
    pub(super) fn lend(&mut self, lending: Lending) {
        self.lent = Some(lending);
    }

    /// How a decoder of pictures of `size`, from `origin` in its surfaces, and `depth` bits puts them out, or none where they are read
    /// out. The last column or row of an odd size is left out, as no encoder takes such.
    pub(super) fn target<'l>(
        &self,
        ((origin, size), depth): (([u32; 2], [u32; 2]), u8),
        limits: &'l Limits,
    ) -> Result<Option<(Target, &'l Limits)>, Error> {
        let Some(lending) = &self.lent else {
            return Ok(None);
        };
        if lending.of != size {
            let (said, found) = (lending.of, size);
            return Err(Error::OtherSize { said, found });
        }
        let shown = size.map(|s| s & !1);
        let size = lending.size.unwrap_or(shown);
        let ten_bit = depth.min(lending.depth.unwrap_or(depth)) > 8;
        let target = Target {
            origin,
            shown,
            size,
            ten_bit,
        };
        Ok(Some((target, limits)))
    }

    /// Hands `due` on to `sink`, after the statuses of the decodes done by then are read from
    /// `unchecked`, its samples changed by `mapping` if there's one.
    pub(super) fn hand_on(
        &mut self,
        (nvdec, unchecked): (&mut Nvdec, &mut Vec<u8>),
        due: &Due,
        mapping: Option<Mapping<'_>>,
        sink: &mut Sink<'_>,
    ) -> Result<(), Error> {
        let Due {
            slot,
            origin,
            size,
            order,
            tag,
        } = *due;
        let (size, data) = match &mut self.lent {
            Some(Lending { to, .. }) => {
                let mut picture = nvdec.lend(slot)?;
                check_statuses(nvdec, unchecked, false)?;
                let size = picture.size();
                if let Some(mapping) = mapping {
                    sys::changed(&mut picture, &mut self.picture, &|p| mapping(p, size))?;
                }
                to(picture);
                (size, &[][..])
            }
            None => {
                nvdec.read(slot, (origin, size), &mut self.picture)?;
                check_statuses(nvdec, unchecked, false)?;
                if let Some(mapping) = mapping {
                    mapping(&mut self.picture, size);
                }
                (size, &self.picture[..])
            }
        };
        let frame = Frame {
            size,
            data,
            order,
            tag,
        };
        sink(&frame).map_err(|e| DecodeError::Write(e.kind()).into())
    }
}

#[cfg(test)]
mod tests {
    use pieria_core::Limits;

    use super::{Handing, Lending};
    use crate::Error;
    use crate::sys::Target;

    fn target(size: Option<[u32; 2]>, of: [u32; 2]) -> Option<Target> {
        let mut handing = Handing::new(0);
        handing.lend(Lending {
            of,
            size,
            depth: None,
            to: Box::new(|_| {}),
        });
        let limits = Limits::default();
        let target = handing.target((([0, 0], of), 8), &limits).unwrap();
        target.map(|(t, _)| t)
    }

    #[test]
    fn pictures_kept_on_the_gpu_are_scaled_to_the_size_asked_for_or_keep_their_own() {
        let own = Target {
            origin: [0, 0],
            shown: [1920, 818],
            size: [1920, 818],
            ten_bit: false,
        };
        assert_eq!(target(None, [1920, 818]), Some(own));
        let scaled = Target {
            size: [1690, 720],
            ..own
        };
        assert_eq!(target(Some([1690, 720]), [1920, 818]), Some(scaled));
        // An odd size's last column and row are left out.
        let odd = Target {
            origin: [0, 0],
            shown: [254, 142],
            size: [254, 142],
            ten_bit: false,
        };
        assert_eq!(target(None, [255, 143]), Some(odd));
    }

    #[test]
    fn pictures_read_out_are_put_out_as_they_were_decoded() {
        let handing = Handing::new(0);
        let limits = Limits::default();
        assert_eq!(
            handing.target((([0, 0], [1920, 818]), 10), &limits),
            Ok(None)
        );
    }

    #[test]
    fn pictures_of_another_size_than_said_stop_the_decoder() {
        let mut handing = Handing::new(0);
        let said = [1920, 1080];
        handing.lend(Lending {
            of: said,
            size: Some([1280, 720]),
            depth: None,
            to: Box::new(|_| {}),
        });
        let limits = Limits::default();
        for found in [[640, 360], [1919, 1080]] {
            let refused = Error::OtherSize { said, found };
            assert_eq!(handing.target((([0, 0], found), 8), &limits), Err(refused));
        }
        assert!(
            handing
                .target((([0, 0], said), 8), &limits)
                .unwrap()
                .is_some()
        );
    }

    #[test]
    fn pictures_kept_on_the_gpu_have_the_bits_asked_for_or_keep_their_own() {
        let mut handing = Handing::new(0);
        let limits = Limits::default();
        // Of 8 bits none get more.
        for (depth, of_ten_bits) in [(None, true), (Some(8), false), (Some(10), true)] {
            let to = Box::new(|_| {});
            handing.lend(Lending {
                of: [1920, 818],
                size: None,
                depth,
                to,
            });
            let ten_bit = |of| {
                let target = handing
                    .target((([0, 0], [1920, 818]), of), &limits)
                    .unwrap();
                target.map(|(t, _)| t.ten_bit)
            };
            assert_eq!([ten_bit(8), ten_bit(10)], [Some(false), Some(of_ten_bits)]);
        }
    }
}
