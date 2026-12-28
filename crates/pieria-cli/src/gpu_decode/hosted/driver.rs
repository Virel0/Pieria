//! Pictures decoded on the processor, given another size or bit depth by a VA-API driver, for its
//! encoder: each is copied into a surface of the GPU's, and what the driver makes of it stays there.

use pieria_core::Limits;
use pieria_gpu::decode::{DecodeError, Frame};
use pieria_gpu::picture::Process;
use pieria_h264enc::Chroma;
use pieria_vaapi::{HostProcessor, Picture, Vaapi};

use super::super::run::Stopped;
use super::super::{Sink, failure, vaapi};
use super::{Buffers, hand_on};

/// Takes a picture lent on the GPU.
pub(super) type Lend = Box<dyn FnMut(Picture)>;

/// The driver, and who takes its pictures.
pub(super) struct Driver {
    /// The render node's number, or none for the first that does what's asked.
    node: Option<usize>,
    limits: Limits,
    /// Opened for the first picture.
    processor: Option<HostProcessor>,
    /// How many pictures may be held at once, and who holds them; none has them read out.
    lending: Option<(usize, Lend)>,
    /// The picture last read out.
    read: Vec<u8>,
}

impl Driver {
    pub(super) fn new(node: Option<usize>, limits: &Limits) -> Self {
        Self {
            node,
            limits: *limits,
            processor: None,
            lending: None,
            read: Vec::new(),
        }
    }

    /// Has pictures lent to `to`, which holds at most `spare` at once.
    pub(super) fn set_lending(&mut self, spare: usize, to: Lend) {
        self.lending = Some((spare, to));
    }

    /// Hands `frame`, of `depth` bits, to `sink` as `process` says: without samples where it was
    /// lent just before.
    pub(super) fn picture(
        &mut self,
        (frame, depth): (&Frame<'_>, u8),
        process: &Process,
        (buffers, sink): (Option<&Buffers>, &mut Sink<'_>),
    ) -> Result<(), Stopped> {
        let Some(process) = vaapi::process(process) else {
            let why = "a VA-API driver changes a picture's size and bit depth alone";
            return Err(failure(DecodeError::Unsupported(why.to_owned())).into());
        };
        let given = (frame.size, depth);
        let held = self.lending.as_ref().map_or(0, |(spare, _)| *spare);
        let processor = match self.processor.take() {
            Some(open) => open,
            None => Vaapi::open()
                .and_then(|va| va.host_processor(self.node, given, (process, held), &self.limits))
                .map_err(vaapi::failure)?,
        };
        let processor = self.processor.insert(processor);
        let made = processor.picture(frame.data, given, process);
        let mut picture = made.map_err(vaapi::failure)?;
        let frame = Frame {
            size: picture.size(),
            data: &[],
            ..*frame
        };
        let handed = match &mut self.lending {
            Some((_, to)) if processor.spares() => {
                to(picture);
                sink(&frame)
            }
            _ => {
                let read = picture.read(&self.limits, &mut self.read);
                read.map_err(vaapi::failure)?;
                hand_on(&frame, (&mut self.read, Chroma::Pairs), (buffers, sink))
            }
        };
        handed.map_err(|e| failure(DecodeError::Write(e.kind())).into())
    }
}
