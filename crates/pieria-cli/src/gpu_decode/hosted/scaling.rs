//! Pictures decoded on the processor, scaled, changed from one bit depth to another, given another
//! matrix and tone-mapped there by `pieria-scale`, and subtitles laid over them, for an encoder that is there
//! too.

use std::num::NonZeroUsize;
use std::ops::Range;

use pieria_core::{Limits, Threads};
use pieria_deinterlace::Maker;
use pieria_gpu::decode::{DecodeError, Frame};
use pieria_gpu::picture::burn::{Bitmap, Burned};
use pieria_gpu::picture::{
    ASSUMED_PEAK, Colour, Filter, Matrix, Process, Settings, Siting, Transfer,
};
use pieria_h264enc::Chroma;
use pieria_scale::Scaler;

use super::super::cpu::held::Held;
use super::super::run::Stopped;
use super::super::{Sink, failure as decoding};
use super::{Buffers, hand_on};
use crate::Failure;

/// Whether `settings` leave pictures as they are.
fn kept(settings: &Settings) -> bool {
    settings.input == settings.output && settings.colour == Colour::Keep
}

/// The exit status and message for `e`, which is no GPU's where the processor says it.
fn failure(e: DecodeError) -> Failure {
    match e {
        DecodeError::Unsupported(why) => Failure::new(4, why),
        e => decoding(e),
    }
}

/// A frame, and where the decoder has it if it stays there.
type Given<'f> = (&'f Frame<'f>, Option<&'f Held<'f>>);

/// The scaler, and the picture it made last.
pub(super) struct Scaling<'g> {
    limits: Limits,
    /// Whether interlaced pictures are made whole first, by the thread that scales them.
    pub(super) after_deinterlacing: bool,
    /// The settings it was made for.
    scaler: Option<(Scaler, Settings)>,
    scaled: Vec<u8>,
    /// What lays subtitles over it, and what it was made for.
    burned: Option<(Burned, Settings, Process)>,
    /// What pictures of Dolby Vision profile 5 are taken by, and the last one's base layer
    /// and itself composed.
    #[cfg(feature = "dolby-vision-5")]
    pub(super) reshaping: Option<Box<dyn pieria_gpu::picture::dovi::Reshaping + 'g>>,
    #[cfg(feature = "dolby-vision-5")]
    base: Vec<u8>,
    #[cfg(feature = "dolby-vision-5")]
    composed: Vec<u8>,
    /// Without them, nothing lives as long as this.
    #[cfg(not(feature = "dolby-vision-5"))]
    of: std::marker::PhantomData<&'g ()>,
}

impl Scaling<'_> {
    pub(super) fn new(limits: &Limits) -> Self {
        Self {
            limits: *limits,
            after_deinterlacing: false,
            scaler: None,
            scaled: Vec::new(),
            burned: None,
            #[cfg(feature = "dolby-vision-5")]
            reshaping: None,
            #[cfg(feature = "dolby-vision-5")]
            base: Vec::new(),
            #[cfg(feature = "dolby-vision-5")]
            composed: Vec::new(),
            #[cfg(not(feature = "dolby-vision-5"))]
            of: std::marker::PhantomData,
        }
    }

    /// Whether pictures of `settings` are handed on as they are, with nothing to lay over them.
    pub(super) fn keeps(&self, settings: &Settings, process: &Process) -> bool {
        #[cfg(feature = "dolby-vision-5")]
        if self.reshaping.is_some() {
            return false;
        }
        process.burn_in.is_none() && kept(settings)
    }

    /// Hands `frame` to `sink` as `settings` say, `bitmaps` laid over it as `process` does, or as it
    /// is where neither changes anything. What the
    /// scaler doesn't do is refused (status 4): 10 bits put out but for the processor's encoder with
    /// colours kept, or another range unless tone-mapped. A frame `held` where the decoder has it is read there, a row at a time.
    pub(super) fn picture(
        &mut self,
        (frame, held): Given<'_>,
        (settings, process): (&Settings, &Process),
        bitmaps: Vec<Bitmap>,
        (buffers, sink): (Option<&Buffers>, &mut Sink<'_>),
    ) -> Result<(), Stopped> {
        let written = |e: std::io::Error| Stopped::from(failure(DecodeError::Write(e.kind())));
        let encoded_here = buffers.is_some_and(|b| !b.whole);
        // Subtitles are laid over pairs.
        let planes = encoded_here && bitmaps.is_empty();
        let mut chroma = Chroma::Pairs;
        if !self.reshaped((frame, held), settings)? {
            if kept(settings) {
                let shared = |held| buffers.is_some_and(|buffers| buffers.share(held));
                match held {
                    Some(held) if bitmaps.is_empty() && shared(held) => {
                        return sink(frame).map_err(written);
                    }
                    Some(held) => held.pack(&mut self.scaled),
                    None if bitmaps.is_empty() => return sink(frame).map_err(written),
                    None => {
                        self.scaled.clear();
                        self.scaled.extend_from_slice(frame.data);
                    }
                }
            } else {
                if settings.output.bit_depth > 8 && !encoded_here {
                    return Err(refused());
                }
                let scaler = scaler_for(
                    &mut self.scaler,
                    settings,
                    (&self.limits, self.after_deinterlacing),
                )?;
                if scaler.set_planes(planes) {
                    chroma = Chroma::Planes;
                }
                match held {
                    Some(held) => scaler.rows(held, &mut self.scaled),
                    None => scaler.picture(frame.data, &mut self.scaled),
                }
                .map_err(crate::failure)?;
            }
        }
        let to = (buffers, sink);
        self.finish((frame, chroma), (settings, process), bitmaps, to)
    }

    /// Lays `bitmaps` over the picture made last, whose Cb and Cr lie as `chroma` says, and hands it on as
    /// `frame`.
    fn finish(
        &mut self,
        (frame, chroma): (&Frame<'_>, Chroma),
        (settings, process): (&Settings, &Process),
        bitmaps: Vec<Bitmap>,
        to: (Option<&Buffers>, &mut Sink<'_>),
    ) -> Result<(), Stopped> {
        if !bitmaps.is_empty() {
            self.burn((settings, process), bitmaps)?;
        }
        let scaled = Frame {
            size: settings.output.size,
            ..*frame
        };
        let handed = hand_on(&scaled, (&mut self.scaled, chroma), to);
        handed.map_err(|e| failure(DecodeError::Write(e.kind())).into())
    }

    /// The lines of luma asked for of each part of a picture that `settings` scale while it is made whole;
    /// none where that can't be asked for in parts.
    pub(super) fn parts(
        &mut self,
        settings: &Settings,
    ) -> Result<Option<Vec<Range<usize>>>, Stopped> {
        #[cfg(feature = "dolby-vision-5")]
        if self.reshaping.is_some() {
            return Ok(None);
        }
        if kept(settings) || settings.output.bit_depth > 8 {
            return Ok(None);
        }
        let with = (&self.limits, self.after_deinterlacing);
        Ok(scaler_for(&mut self.scaler, settings, with)?.parts())
    }

    /// As [`Scaling::picture`] of a frame made whole in `parts`, as many as [`Scaling::parts`] says.
    pub(super) fn making(
        &mut self,
        (frame, parts): (&Frame<'_>, Vec<Maker<'_, '_>>),
        (settings, process): (&Settings, &Process),
        bitmaps: Vec<Bitmap>,
        (buffers, sink): (Option<&Buffers>, &mut Sink<'_>),
    ) -> Result<(), Stopped> {
        let with = (&self.limits, self.after_deinterlacing);
        let scaler = scaler_for(&mut self.scaler, settings, with)?;
        // Subtitles are laid over pairs.
        let planes = buffers.is_some_and(|b| !b.whole) && bitmaps.is_empty();
        let chroma = match scaler.set_planes(planes) {
            true => Chroma::Planes,
            false => Chroma::Pairs,
        };
        let parts = parts.into_iter().map(Part).collect();
        let made = scaler.made(parts, &mut self.scaled);
        made.map_err(crate::failure)?;
        let to = (buffers, sink);
        self.finish((frame, chroma), (settings, process), bitmaps, to)
    }

    /// Lays `bitmaps` over the picture made last.
    fn burn(
        &mut self,
        (settings, process): (&Settings, &Process),
        bitmaps: Vec<Bitmap>,
    ) -> Result<(), Stopped> {
        let Some(coding) = process.burn_in else {
            return Ok(());
        };
        let (mut burned, ..) = match self.burned.take() {
            Some(made) if (made.1, made.2) == (*settings, *process) => made,
            _ => {
                let Settings { output, colour, .. } = settings;
                let hdr = process.burn_in_hdr;
                let burned = match (output.bit_depth, colour) {
                    (10, Colour::Keep) => Burned::deep(output, coding, hdr),
                    _ => Burned::new(output, *colour, coding, hdr),
                };
                (burned.map_err(failure)?, *settings, *process)
            }
        };
        burned.burn(&mut self.scaled, bitmaps).map_err(failure)?;
        self.burned = Some((burned, *settings, *process));
        Ok(())
    }

    /// Without Dolby Vision profile 5, every picture is what it was decoded as.
    #[cfg(not(feature = "dolby-vision-5"))]
    fn reshaped(&mut self, _: Given<'_>, _: &Settings) -> Result<bool, Stopped> {
        Ok(false)
    }

    /// Makes the picture where `frame` is a base layer of Dolby Vision profile 5, and says whether
    /// it is; `settings` are those of the HDR10 its pass on a GPU makes of it, which must be
    /// tone-mapped. It's composed at its own size, and its colours are converted after scaling,
    /// straight to light.
    #[cfg(feature = "dolby-vision-5")]
    fn reshaped(&mut self, (frame, held): Given<'_>, settings: &Settings) -> Result<bool, Stopped> {
        let Some(reshaping) = self.reshaping.as_mut() else {
            return Ok(false);
        };
        let step = reshaping.step(frame.tag).map_err(failure)?;
        let quick = pieria_dolby_vision::Quick::new(&step.composer);
        let [given, composed] = quick.depths();
        let tone_mapped = matches!(settings.colour, Colour::ToneMap { .. });
        if (given, settings.input.bit_depth) != (10, 10) || !tone_mapped {
            let why = "Dolby Vision profile 5 on the processor is of 10 bits and is tone-mapped";
            return Err(failure(DecodeError::Unsupported(why.to_owned())).into());
        }
        let threads = Threads::default();
        let size = frame.size;
        let base = match held {
            Some(held) => {
                held.pack(&mut self.base);
                &self.base
            }
            None => frame.data,
        };
        quick
            .picture(base, size, threads, &mut self.composed)
            .map_err(crate::failure)?;
        let mut settings = *settings;
        settings.input.bit_depth = composed;
        let scaler = scaler_for(
            &mut self.scaler,
            &settings,
            (&self.limits, self.after_deinterlacing),
        )?;
        let parts = step.conversion.parts();
        let coding = pieria_scale::Coding {
            zeros: parts.offset.map(|o| o * parts.scale),
            signals: parts.ycc,
            light: parts.lms_to_rgb,
        };
        scaler.code(&coding).map_err(crate::failure)?;
        scaler
            .picture(&self.composed, &mut self.scaled)
            .map_err(crate::failure)?;
        Ok(true)
    }
}

/// A part of a picture that is made whole as the scaler reads it.
struct Part<'m, 'p>(Maker<'m, 'p>);

impl<'p> pieria_scale::Making<'p> for Part<'_, 'p> {
    fn lent(&self, plane: usize, y: usize) -> Option<&'p [u8]> {
        self.0.lent(plane, y)
    }

    fn make(&mut self, plane: usize, y: usize, out: &mut [u8]) {
        self.0.make(plane, y, out);
    }
}

/// The scaler of `held`, made anew where that is for other settings.
fn scaler_for<'s>(
    held: &'s mut Option<(Scaler, Settings)>,
    settings: &Settings,
    with: (&Limits, bool),
) -> Result<&'s mut Scaler, Stopped> {
    let made = match held.take() {
        Some((made, s)) if s == *settings => made,
        _ => scaler(settings, with)?,
    };
    Ok(&mut held.insert((made, *settings)).0)
}

/// What another encoder than the processor's, or none, isn't given.
fn refused() -> Stopped {
    let why = "the processor puts out 8 bits, or 10 for its own encoder where colours are kept, in \
               the pictures' own range unless tone-mapped";
    failure(DecodeError::Unsupported(why.to_owned())).into()
}

/// How many threads a picture is scaled on where that is all that happens to it: one for every four
/// `processors`, at most four. The decoder and the encoder keep four processors busy, and threads
/// started beside them cost time there.
fn scaling_alone(processors: usize) -> Threads {
    Threads::new((processors / 4).clamp(1, Threads::DEFAULT_MAX))
}

/// The same where pictures are made whole as well ([`super::deinterlacing`]), for either: two at least from
/// four processors on. On one thread the two take longer than the decoder and encoder leave for them there.
fn scaling_whole(processors: usize) -> Threads {
    let least = if processors < 4 { 1 } else { 2 };
    Threads::new(scaling_alone(processors).get().max(least))
}

/// [`scaling_alone`] for the processors there are, or [`scaling_whole`] with `deinterlacing`.
pub(super) fn beside_coding(deinterlacing: bool) -> Threads {
    let processors = std::thread::available_parallelism().map_or(1, NonZeroUsize::get);
    match deinterlacing {
        true => scaling_whole(processors),
        false => scaling_alone(processors),
    }
}

/// The scaler that does what `settings` say, of pictures made whole first with `deinterlacing`.
fn scaler(
    settings: &Settings,
    (limits, deinterlacing): (&Limits, bool),
) -> Result<Scaler, Stopped> {
    let Settings {
        input,
        output,
        filter,
        colour,
    } = *settings;
    let full_range = match colour {
        Colour::ToneMap { .. } => false,
        _ => input.full_range,
    };
    let deep = output.bit_depth == 10 && colour == Colour::Keep;
    if !(deep || output.bit_depth == 8) || output.full_range != full_range {
        return Err(refused());
    }
    let coefficients = |matrix: Matrix| {
        let [kr, kb] = matrix.coefficients();
        pieria_scale::Matrix { kr, kb }
    };
    let settings = pieria_scale::Settings {
        input: input.size,
        output: output.size,
        depth: input.bit_depth,
        full_range: input.full_range,
        siting: [input.siting, output.siting].map(Siting::offset),
        filter: match filter {
            Filter::Bilinear => pieria_scale::Filter::Bilinear,
            Filter::Bicubic => pieria_scale::Filter::Bicubic,
        },
        colour: match colour {
            Colour::Keep => pieria_scale::Colour::Keep,
            Colour::Matrix { from, to } => pieria_scale::Colour::Matrix {
                from: coefficients(from),
                to: coefficients(to),
            },
            Colour::ToneMap {
                transfer,
                light,
                target,
            } => {
                let (transfer, range) = match transfer {
                    Transfer::Pq => (pieria_scale::Transfer::Pq, light.range(target)),
                    Transfer::Hlg => (pieria_scale::Transfer::Hlg, [0.0, ASSUMED_PEAK]),
                };
                pieria_scale::Colour::ToneMap {
                    transfer,
                    range,
                    target,
                }
            }
        },
    };
    // The decoder was allowed the picture given, so the scaler is.
    let [w, h] = input.size.map(u64::from);
    let given = 2 * (w * h + 2 * w.div_ceil(2) * h.div_ceil(2));
    let limits = &Limits {
        max_allocation: limits.max_allocation.max(given),
        ..*limits
    };
    let threads = match colour {
        Colour::Keep => beside_coding(deinterlacing),
        _ => Threads::default(),
    };
    let made = match deep {
        true => Scaler::deep_threaded(&settings, threads, limits),
        false => Scaler::threaded(&settings, threads, limits),
    };
    Ok(made.map_err(crate::failure)?)
}

#[cfg(test)]
mod tests;
