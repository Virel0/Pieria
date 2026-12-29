//! One decode of `pieria gpu-decode`'s input through one interface: the input opened as an
//! elementary stream or read from its file ([`super::container`]), its units fed to the decoder,
//! and what the decoder did.

use std::time::{Duration, Instant};

use pieria_core::Limits;
use pieria_gpu::decode::{Codec, Format, Frame, Stats};
use pieria_gpu::picture::Light;

use super::cpu::deep::{self, Ahead};
use super::cpu::held::Held;
use super::run::{Output, Stopped};
use super::{
    Api, Input, Options, burn, container, decoder, nvdec, open_input, process, read_failure, run,
    vp9_choice,
};
use crate::Failure;

/// What one decoder did: the stream's format and what it held, its device, the frames it put
/// out (those passed over included), its setup and decoding time, and its time in the picture
/// shader.
pub(super) struct Attempt {
    pub(super) api: &'static str,
    pub(super) format: Format,
    pub(super) stats: Stats,
    pub(super) device: String,
    pub(super) produced: u64,
    pub(super) setup: Duration,
    pub(super) decode: f64,
    pub(super) shader: Option<f64>,
}

/// Decodes the input, as `input`'s options and chosen video stream say, through `api` on
/// `device` into `output`, passing over the first `skip` frames, with `script` burned in if
/// given.
pub(super) fn attempt(
    (options, chosen): (&Options, Option<&container::Chosen>),
    script: Option<&burn::Script>,
    api: Api,
    device: Option<usize>,
    output: &mut Output,
    skip: u64,
) -> Result<Attempt, Stopped> {
    let limits = Limits::default();
    let target = Target {
        options,
        script,
        api,
        device,
        skip,
    };
    let Some(chosen) = chosen else {
        let (mut units, first, codec) = open_input(&options.input, &limits)?;
        let times = match &units {
            Input::Av1(units) => Some(burn::Times::Ivf(units.stamps.clone())),
            Input::Nal(_) => None,
        };
        let mut next = || units.next_unit().map_err(read_failure);
        let stream = Stream {
            codec,
            first,
            times,
            colour: None,
            light: Light::default(),
        };
        return decode_stream(&target, stream, &mut next, output);
    };
    // With `--dolby-vision 5`, a profile 5 track's base layer is decoded for the pass.
    #[cfg(feature = "dolby-vision-5")]
    let base = super::dovi::as_base_layer(chosen).filter(|_| options.wanted.dolby_vision);
    #[cfg(feature = "dolby-vision-5")]
    let chosen = base.as_ref().unwrap_or(chosen);
    container::read(
        &options.input,
        chosen,
        &limits,
        script.is_some(),
        |next, presented| {
            let stream = Stream::of_file(chosen, next()?, presented);
            decode_stream(&target, stream, next, output)
        },
    )?
}

/// What a decode runs with: the options, the subtitles, the interface and device, and the
/// frames to pass over.
struct Target<'a> {
    options: &'a Options,
    script: Option<&'a burn::Script>,
    api: Api,
    device: Option<usize>,
    skip: u64,
}

/// The stream to decode: its codec, its first unit, its own times, if it has some, and for VP9
/// its container's own colour description, if it has one, and HDR light
/// ([`process::Container`]).
struct Stream {
    codec: Codec,
    first: Option<Vec<u8>>,
    times: Option<burn::Times>,
    colour: Option<pieria_probe::Colour>,
    light: Light,
}

impl Stream {
    /// The stream `chosen` names in its file, starting with `first`, timed by `presented` if
    /// given, with what the container says beside it.
    fn of_file(
        chosen: &container::Chosen,
        first: Option<Vec<u8>>,
        presented: Option<std::rc::Rc<std::cell::RefCell<container::Presented>>>,
    ) -> Self {
        Self {
            codec: chosen.codec,
            first,
            times: presented.map(burn::Times::Container),
            colour: chosen.container.colour,
            light: chosen.container.light,
        }
    }
}

/// Decodes `stream`, its units after the first read by `next`, as `target` says, into
/// `output`: H.264 no GPU takes on the processor where the choice is Pieria's ([`deep`]).
fn decode_stream(
    target: &Target<'_>,
    mut stream: Stream,
    next: &mut container::Next<'_>,
    output: &mut Output,
) -> Result<Attempt, Stopped> {
    let limits = Limits::default();
    let apis = (target.options.api, target.api);
    let exact = || vp9_choice::exact_vulkan(&limits);
    let device = vp9_choice::processed_device(apis, stream.codec, target.device, &exact)?;
    let mut units = Ahead::new(stream.first.take(), next);
    let is_deep = deep::matters(target.api, stream.codec, device) && units.deep(&limits)?;
    let api = deep::settled(target.api, stream.codec, device, is_deep);
    stream.first = units.next_unit()?;
    nvdec::with_decoder((api, stream.codec, device), (None, &limits), |decoder| {
        decode_with(decoder, target, stream, &mut || units.next_unit(), output)
    })
}

/// Decodes `stream` with `decoder`, as [`decode_stream`] does.
fn decode_with(
    decoder: &mut decoder::Decoder<'_>,
    target: &Target<'_>,
    stream: Stream,
    next: &mut container::Next<'_>,
    output: &mut Output,
) -> Result<Attempt, Stopped> {
    let codec = stream.codec;
    let (mut reading, writing) = (Duration::ZERO, output.writing);
    let decoding = Instant::now();
    let mut timed_next = || {
        let start = Instant::now();
        let unit = next();
        reading += start.elapsed();
        unit
    };
    // Raw frames are written from where a decoder on the processor holds them.
    if !output.is_y4m() {
        decoder.set_held();
    }
    let mut sink = |frame: &Frame<'_>, held: Option<&Held<'_>>| output.write(frame, held);
    let (wanted, script) = (&target.options.wanted, target.script);
    let container = process::Container {
        colour: stream.colour,
        bit_depth: None,
        light: stream.light,
    };
    let mut following =
        decoder::Following::new(decoder, wanted, codec, script, stream.times, &container);
    let skip = target.skip;
    let produced = run::feed_held(
        &mut following,
        stream.first,
        &mut timed_next,
        skip,
        &mut sink,
    )?;
    let spent = decoding.elapsed();
    let format = decoder
        .format()
        .ok_or_else(|| Failure::new(5, "the input holds no picture to decode"))?;
    let setup = decoder.setup_time();
    let decode = spent
        .saturating_sub(reading)
        .saturating_sub(output.writing.saturating_sub(writing))
        .saturating_sub(setup)
        .as_secs_f64();
    Ok(Attempt {
        api: decoder.api(),
        format,
        stats: decoder.stats(),
        device: decoder.device_name().unwrap_or_default().to_owned(),
        produced,
        setup,
        decode,
        shader: decoder.shader_time().map(|t| t.as_secs_f64()),
    })
}

#[cfg(test)]
mod tests;
