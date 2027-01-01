//! Pictures decoded into host memory through the picture shader: NVDEC and the decoders on the
//! processor hand each picture on there, as NV12 or P010, so where pictures are processed (scaled, tone-mapped, subtitles burned in) each goes through
//! `pieria-gpu`'s processor for pictures from the host ([`PictureProcessor`]) on a Vulkan device,
//! NVDEC's on the same GPU's and the processor's on the one its caller names, a few at once while the next ones decode, and comes back in host memory, as the pictures of Vulkan
//! Video's decoders do (docs/decisions/transcode.md). Without processing the pictures pass as
//! the decoder gave them. The processor's may also be scaled where they are ([`scaling`]),
//! or by the VA-API driver that encodes them ([`driver`]).

use std::cell::{Cell, OnceCell};
use std::io;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use pieria_core::Limits;
use pieria_gpu::decode::{DecodeError, Format, Frame, Stats};
use pieria_gpu::picture::burn::{Bitmap, Overlays};
use pieria_gpu::picture::{Process, Processes, Settings};
use pieria_gpu::{Gpu, PictureProcessor};
use pieria_h264enc::{Chroma, Shared};

use super::cpu::Place;
use super::cpu::held::{Held, HeldSink};
use super::decoder::Decoder;
use super::run::{Backend, Stopped};
use super::{Sink, failure, no_gpu};
use driver::{Driver, Lend};
use scaling::Scaling;

mod driver;
mod scaling;

/// Pictures handed over in buffers of their own rather than copied, between a decoder of the
/// processor's and what takes its frames: where [`Buffers::filled`] is some, the frame just handed
/// on has no `data`.
#[derive(Default)]
pub(crate) struct Buffers {
    /// Room for the next picture, whatever it holds.
    empty: Cell<Vec<u8>>,
    /// The picture just handed on.
    filled: Cell<Option<Vec<u8>>>,
    /// How Cb and Cr lie in it: as the processor's encoder, which takes the pictures made on the
    /// processor, has them either way.
    chroma: Cell<Chroma>,
    /// Instead of `filled`, the picture just handed on where the decoder has it, for that encoder to
    /// read there.
    shared: Cell<Option<Arc<dyn Shared>>>,
    /// Whether what takes the pictures reads them only whole, Cb and Cr in pairs, as a GPU's encoder
    /// does.
    whole: bool,
}

impl Buffers {
    /// Buffers for the processor's encoder, or for a GPU's, which takes pictures only `whole`.
    pub(crate) fn new(whole: bool) -> Self {
        Self {
            whole,
            ..Self::default()
        }
    }

    /// The samples of `frame`, just handed on: its own buffer or a copy; `room` is for the next one,
    /// or the copy.
    pub(crate) fn take(&self, frame: &Frame<'_>, mut room: Vec<u8>) -> Vec<u8> {
        if let Some(filled) = self.filled.take() {
            self.empty.set(room);
            return filled;
        }
        self.chroma.set(Chroma::Pairs);
        room.clear();
        room.extend_from_slice(frame.data);
        room
    }

    /// Has the picture `held` be the one next handed on, if the encoder can read it as it lies.
    fn share(&self, held: &Held<'_>) -> bool {
        let shared = (!self.whole).then(|| held.retain()).flatten();
        let can = shared.is_some();
        self.shared.set(shared);
        can
    }

    /// The picture just handed on, if it is one its decoder holds too: there is nothing to
    /// [`Buffers::take`] then.
    pub(crate) fn take_shared(&self) -> Option<Arc<dyn Shared>> {
        self.shared.take()
    }

    /// How Cb and Cr lie in the picture last taken.
    pub(crate) fn chroma(&self) -> Chroma {
        self.chroma.get()
    }
}

/// Hands on `frame`, whose samples are `data`, through `buffers` if there are any; `data` is then
/// the next one's room. Only there may `chroma` be other than pairs.
pub(super) fn hand_on(
    frame: &Frame<'_>,
    (data, chroma): (&mut Vec<u8>, Chroma),
    (buffers, sink): (Option<&Buffers>, &mut Sink<'_>),
) -> io::Result<()> {
    let Some(buffers) = buffers else {
        return sink(&Frame { data, ..*frame });
    };
    buffers.filled.set(Some(std::mem::take(data)));
    buffers.chroma.set(chroma);
    // One before may have been passed over by whoever takes them.
    buffers.shared.set(None);
    let handed = sink(&Frame {
        data: &[],
        ..*frame
    });
    *data = buffers.empty.take();
    handed
}

/// NVIDIA's PCI vendor ID.
pub(crate) const NVIDIA: u32 = 0x10DE;

/// A decoder into host memory whose pictures are processed on a Vulkan device where asked.
pub(crate) struct Hosted<'g> {
    inner: Decoder<'g>,
    /// The tag of the units pushed now.
    tag: Option<u64>,
    host: Host<'g>,
}

/// What processes the pictures: everything of [`Hosted`] but its decoder.
struct Host<'g> {
    /// Where Vulkan is opened, once a picture needs processing.
    vulkan: &'g OnceCell<Gpu>,
    /// The Vulkan device that processes, or none for that of the GPU the decoder names.
    device: Option<usize>,
    /// What scales the pictures on the processor instead of either.
    scaling: Option<Scaling<'g>>,
    /// The VA-API driver that processes them instead.
    driver: Option<Driver>,
    limits: Limits,
    /// The picture last taken whole from where the decoder held it.
    whole: Vec<u8>,
    /// Where pictures made or taken whole on the processor are handed over, if not copied.
    buffers: Option<Rc<Buffers>>,
    /// What each picture is processed with, by its tag; without processing, none.
    processes: Processes,
    overlays: Option<Box<dyn Overlays + 'g>>,
    /// What each picture the Vulkan device processes is taken by, where it is Dolby Vision profile 5.
    #[cfg(feature = "dolby-vision-5")]
    reshaping: Option<Box<dyn pieria_gpu::picture::dovi::Reshaping + 'g>>,
    /// The processor, and the settings and processing it was opened for.
    shader: Option<(PictureProcessor<'g>, Settings, Process)>,
    /// The pictures put out so far.
    shown: u64,
}

impl<'g> Hosted<'g> {
    /// `inner`, an NVDEC decoder, with Vulkan opened into `vulkan` if its pictures are to be
    /// processed.
    pub(crate) fn new(inner: Decoder<'g>, vulkan: &'g OnceCell<Gpu>, limits: &Limits) -> Self {
        Self {
            inner,
            tag: None,
            host: Host {
                vulkan,
                device: None,
                scaling: None,
                driver: None,
                limits: *limits,
                whole: Vec::new(),
                buffers: None,
                processes: Processes::default(),
                overlays: None,
                #[cfg(feature = "dolby-vision-5")]
                reshaping: None,
                shader: None,
                shown: 0,
            },
        }
    }

    /// `inner`, a decoder on the processor or VA-API's, its pictures processed at `place`.
    pub(crate) fn placed(
        inner: Decoder<'g>,
        vulkan: &'g OnceCell<Gpu>,
        place: Place,
        limits: &Limits,
    ) -> Self {
        let mut hosted = Self::new(inner, vulkan, limits);
        match place {
            Place::Here => {
                hosted.host.scaling = Some(Scaling::new(limits));
                if let Decoder::Cpu(decoder) = &mut hosted.inner {
                    decoder.set_in_place();
                }
            }
            Place::Device(device) => hosted.host.device = Some(device),
            Place::Vaapi(node) => hosted.host.driver = Some(Driver::new(node, limits)),
        }
        hosted
    }

    /// The interface the decoder inside decodes through.
    pub(crate) fn api(&self) -> &'static str {
        self.inner.api()
    }

    /// The decoder inside, to change.
    pub(crate) fn inner_mut(&mut self) -> &mut Decoder<'g> {
        &mut self.inner
    }

    pub(crate) fn format(&self) -> Option<Format> {
        self.inner.format()
    }

    pub(crate) fn stats(&self) -> Stats {
        self.inner.stats()
    }

    pub(crate) fn setup_time(&self) -> Duration {
        self.inner.setup_time()
    }

    pub(crate) fn device_name(&self) -> Option<&str> {
        self.inner.device_name()
    }

    /// Tags the units pushed from now on.
    pub(crate) fn set_tag(&mut self, tag: Option<u64>) {
        self.tag = tag;
        self.inner.set_tag(tag);
    }

    /// Has each picture processed as `process` says before it's handed on: those of the units
    /// tagged as now and after, while those before keep what was given for them ([`Processes`]).
    pub(crate) fn set_process(&mut self, process: Process) {
        self.host.processes.set(self.tag, process);
    }

    /// What a picture of the units tagged `tag` is processed with.
    #[cfg(test)]
    pub(crate) fn process_of(&self, tag: Option<u64>) -> Option<Process> {
        self.host.processes.of(tag)
    }

    /// Has each picture taken as Dolby Vision profile 5 by what `reshaping` gives for it, by the
    /// processor or the Vulkan device, whichever processes them; a VA-API driver refuses.
    #[cfg(feature = "dolby-vision-5")]
    pub(crate) fn set_reshaping(
        &mut self,
        reshaping: Box<dyn pieria_gpu::picture::dovi::Reshaping + 'g>,
    ) -> Result<(), DecodeError> {
        let host = &mut self.host;
        if host.driver.is_some() {
            return Err(DecodeError::Unsupported(super::dovi::NO_PASS.to_owned()));
        }
        let held = match host.scaling.as_mut() {
            Some(scaling) => &mut scaling.reshaping,
            None => &mut host.reshaping,
        };
        *held = Some(reshaping);
        Ok(())
    }

    /// Has pictures made or taken whole on the processor handed over through `buffers`.
    pub(crate) fn set_buffers(&mut self, buffers: Rc<Buffers>) {
        self.host.buffers = Some(buffers);
    }

    /// Has the pictures a VA-API driver processes lent to `to`, which holds at most `spare` at once.
    /// Whether one does.
    pub(crate) fn set_lending(&mut self, spare: usize, to: Lend) -> bool {
        let driver = self.host.driver.as_mut();
        driver.map(|d| d.set_lending(spare, to)).is_some()
    }

    /// Has `overlays`' bitmaps burned into each picture processed.
    pub(crate) fn set_overlays(&mut self, overlays: Box<dyn Overlays + 'g>) {
        self.host.overlays = Some(overlays);
    }

    /// The GPU's time in the picture shader so far, where pictures are processed.
    pub(crate) fn shader_time(&self) -> Option<Duration> {
        self.host
            .shader
            .as_ref()
            .and_then(|(p, ..)| p.shader_time())
    }

    /// Runs `step` of the decoder, its pictures processed on their way to `sink`.
    fn through(
        &mut self,
        sink: &mut Sink<'_>,
        step: impl FnOnce(&mut Decoder<'g>, &mut HeldSink<'_>) -> Result<(), Stopped>,
    ) -> Result<(), Stopped> {
        let Self { inner, host, .. } = self;
        if host.processes.of(None).is_none() {
            return step(inner, &mut |frame, held| {
                host.unprocessed(frame, held, sink)
            });
        }
        let name = inner.device_name().map(str::to_owned);
        // 9 bits lie in P010's top bits, so its pictures are of 10 whose last is 0. The processor's
        // decoders name their first picture's alone, and a later sequence's may be another.
        let format = inner.format().filter(|_| inner.api() != "cpu");
        let depth = format.map(|f| f.bit_depth.next_multiple_of(2));
        let mut stopped = None;
        let mut processed = |frame: &Frame<'_>, held: Option<&Held<'_>>| {
            let name = name.as_deref().unwrap_or_default();
            host.picture((frame, held), (name, depth), sink)
                .map_err(|s| {
                    stopped = Some(s);
                    io::Error::other("processing stopped")
                })
        };
        let result = step(inner, &mut processed);
        // The processor's own failure, not the decoder's report that its sink refused.
        if let Some(stopped) = stopped {
            return Err(stopped);
        }
        if result.is_err() {
            // The pictures before the one the decoder failed on are handed on, as without
            // processing.
            host.drain(sink)?;
        }
        result
    }
}

impl Backend for Hosted<'_> {
    fn push(&mut self, unit: &[u8], sink: &mut Sink<'_>) -> Result<(), Stopped> {
        // The decoder's device and format are asked before each push. A decoder that opens
        // and puts a picture out in one push (AV1's, VP9's) has no name for its first picture
        // yet, which then goes to the only NVIDIA device Vulkan lists.
        self.through(sink, |decoder, sink| match decoder {
            Decoder::Cpu(d) => d.push_held(unit, sink),
            d => d.push(unit, &mut |frame| sink(frame, None)),
        })
    }

    fn finish(&mut self, sink: &mut Sink<'_>) -> Result<(), Stopped> {
        self.through(sink, |decoder, sink| match decoder {
            Decoder::Cpu(d) => d.finish_held(sink),
            d => d.finish(&mut |frame| sink(frame, None)),
        })?;
        self.host.drain(sink)
    }
}

impl<'g> Host<'g> {
    /// Hands `frame` on as it was decoded, taken whole from where it is `held`.
    fn unprocessed(
        &mut self,
        frame: &Frame<'_>,
        held: Option<&Held<'_>>,
        sink: &mut Sink<'_>,
    ) -> io::Result<()> {
        let Some(held) = held else {
            return sink(frame);
        };
        let buffers = self.buffers.as_deref();
        if buffers.is_some_and(|buffers| buffers.share(held)) {
            return sink(frame);
        }
        held.pack(&mut self.whole);
        hand_on(frame, (&mut self.whole, Chroma::Pairs), (buffers, sink))
    }

    /// Processes `frame`, decoded on the device named `name` at `depth` bits (from its bytes
    /// where the decoder doesn't say); results go to `sink` in order, with their frames' tags, this
    /// one's in a later call or [`Host::drain`]. Only for the scaler on the processor is it `held`
    /// where the decoder has it.
    fn picture(
        &mut self,
        (frame, held): (&Frame<'_>, Option<&Held<'_>>),
        (name, depth): (&str, Option<u8>),
        sink: &mut Sink<'_>,
    ) -> Result<(), Stopped> {
        let Some(process) = self.processes.of(frame.tag) else {
            let handed = self.unprocessed(frame, held, sink);
            return handed.map_err(|e| failure(DecodeError::Write(e.kind())).into());
        };
        let of_frame = || held.map_or_else(|| depth_of(frame), Held::depth);
        let depth = depth.unwrap_or_else(of_frame);
        if let Some(driver) = self.driver.as_mut() {
            return driver.picture((frame, depth), &process, (self.buffers.as_deref(), sink));
        }
        let settings = process.settings(frame.size, depth);
        if self.scaling.is_some() {
            let bitmaps = self.bitmaps(frame, &settings)?;
            return match self.scaling.as_mut() {
                Some(scaling) => {
                    let sink = (self.buffers.as_deref(), sink);
                    scaling.picture((frame, held), (&settings, &process), bitmaps, sink)
                }
                None => Ok(()),
            };
        }
        let opened = self.shader.as_ref().map(|(_, s, p)| (*s, *p));
        if opened != Some((settings, process)) {
            // The old processor goes, its pictures handed on, before a new one is made.
            self.drain(sink)?;
            self.shader = None;
            self.shader = Some((self.open(name, &process, &settings)?, settings, process));
        }
        let bitmaps = self.bitmaps(frame, &settings)?;
        let Some((processor, ..)) = self.shader.as_mut() else {
            return Err(failure(DecodeError::Internal("no picture processor")).into());
        };
        #[cfg(feature = "dolby-vision-5")]
        if let Some(reshaping) = self.reshaping.as_mut() {
            let step = reshaping.step(frame.tag).map_err(failure)?;
            processor.set_reshaped(Some(&step)).map_err(failure)?;
        }
        processor
            .queue(frame, &bitmaps, sink)
            .map_err(|e| failure(e).into())
    }

    /// The bitmaps to lay over `frame`, the next picture put out.
    fn bitmaps(&mut self, frame: &Frame<'_>, settings: &Settings) -> Result<Vec<Bitmap>, Stopped> {
        let index = self.shown;
        self.shown += 1;
        let Some(overlays) = self.overlays.as_mut() else {
            return Ok(Vec::new());
        };
        let bitmaps = overlays.tagged_bitmaps(index, frame.tag, settings.output.size);
        Ok(bitmaps.map_err(failure)?)
    }

    /// Hands on the pictures still in the processor.
    fn drain(&mut self, sink: &mut Sink<'_>) -> Result<(), Stopped> {
        match self.shader.as_mut() {
            Some((processor, ..)) => processor.finish(sink).map_err(|e| failure(e).into()),
            None => Ok(()),
        }
    }

    /// Opens the processor for `settings` on the device settled, else on the Vulkan device of the
    /// GPU named `name`, opening Vulkan first if nothing has; refused (status 4) where Vulkan lists no device of
    /// that GPU, rather than process on another one.
    fn open(
        &self,
        name: &str,
        process: &Process,
        settings: &Settings,
    ) -> Result<PictureProcessor<'g>, Stopped> {
        let vulkan = match self.vulkan.get() {
            Some(vulkan) => vulkan,
            None => {
                let opened = Gpu::open(&self.limits).map_err(no_gpu)?;
                self.vulkan.get_or_init(|| opened)
            }
        };
        let of_decoder = || vulkan_device(name, &vulkan.devices());
        let device = self.device.or_else(of_decoder).ok_or_else(|| {
            failure(DecodeError::Unsupported(
                "Vulkan lists no device of the GPU NVDEC decodes on, to process its pictures"
                    .to_owned(),
            ))
        })?;
        let mut processor = vulkan
            .picture_processor(Some(device), settings, &self.limits)
            .map_err(failure)?;
        if process.burn_in.is_some() {
            processor
                .set_burn_in_hdr(process.burn_in, process.burn_in_hdr)
                .map_err(failure)?;
        }
        Ok(processor)
    }
}

/// The Vulkan device, among `listed` (each device's name and PCI vendor ID, in `pieria gpu`'s
/// order), of the NVIDIA GPU that CUDA names `name`: the one NVIDIA device of that name, else
/// the one NVIDIA device there is. None where neither tells: never a device of another vendor,
/// and never a guess between two.
pub(crate) fn vulkan_device(name: &str, listed: &[(String, u32)]) -> Option<usize> {
    let one = |found: &dyn Fn(&(String, u32)) -> bool| {
        let mut matching = listed.iter().enumerate().filter(|(_, d)| found(d));
        match (matching.next(), matching.next()) {
            (Some((i, _)), None) => Some(i),
            _ => None,
        }
    };
    one(&|(n, vendor)| *vendor == NVIDIA && n == name).or_else(|| one(&|(_, v)| *v == NVIDIA))
}

/// The bit depth of a picture, from its bytes: two a sample are P010's.
pub(crate) fn depth_of(frame: &Frame<'_>) -> u8 {
    let [w, h] = frame.size.map(|v| v as usize);
    let samples = w * h + 2 * w.div_ceil(2) * h.div_ceil(2);
    if frame.data.len() >= 2 * samples {
        10
    } else {
        8
    }
}

#[cfg(test)]
mod tests;
