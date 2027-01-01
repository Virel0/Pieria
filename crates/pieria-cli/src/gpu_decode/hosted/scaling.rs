//! Pictures decoded on the processor, scaled, changed from one bit depth to another, given another
//! matrix and tone-mapped there by `pieria-scale`, and subtitles laid over them, for an encoder that is there
//! too.

use std::num::NonZeroUsize;

use pieria_core::{Limits, Threads};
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
            let kept = settings.input == settings.output && settings.colour == Colour::Keep;
            if kept {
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
                let scaler = scaler_for(&mut self.scaler, settings, scaler, &self.limits)?;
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
        if !bitmaps.is_empty() {
            self.burn((settings, process), bitmaps)?;
        }
        let scaled = Frame {
            size: settings.output.size,
            ..*frame
        };
        hand_on(&scaled, (&mut self.scaled, chroma), (buffers, sink)).map_err(written)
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
    /// tone-mapped or stay as it is at 10 bits. It's composed at its own size, and its colours are
    /// converted after scaling, straight to light.
    #[cfg(feature = "dolby-vision-5")]
    fn reshaped(&mut self, (frame, held): Given<'_>, settings: &Settings) -> Result<bool, Stopped> {
        let Some(reshaping) = self.reshaping.as_mut() else {
            return Ok(false);
        };
        let step = reshaping.step(frame.tag).map_err(failure)?;
        let quick = pieria_dolby_vision::Quick::new(&step.composer);
        let [given, composed] = quick.depths();
        let put_out = match settings.colour {
            Colour::ToneMap { .. } => 8,
            Colour::Keep => 10,
            Colour::Matrix { .. } => 0,
        };
        let depths = (given, settings.input.bit_depth, settings.output.bit_depth);
        if depths != (10, 10, put_out) {
            let why = "Dolby Vision profile 5 on the processor is of 10 bits, and is tone-mapped to 8 \
                       or put out as HDR10 at 10";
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
        let scaler = scaler_for(&mut self.scaler, &settings, composed_scaler, &self.limits)?;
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

/// The scaler of `held`, made anew where that is for other settings.
fn scaler_for<'s>(
    held: &'s mut Option<(Scaler, Settings)>,
    settings: &Settings,
    scaler: fn(&Settings, &Limits) -> Result<Scaler, Stopped>,
    limits: &Limits,
) -> Result<&'s mut Scaler, Stopped> {
    let made = match held.take() {
        Some((made, s)) if s == *settings => made,
        _ => scaler(settings, limits)?,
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

/// The scaler that does what `settings` say of the HDR10 that pictures of Dolby Vision profile 5
/// become, given them composed. Where their size stays, chroma lies between its samples as the pass
/// on a GPU has it, on straight lines.
#[cfg(feature = "dolby-vision-5")]
fn composed_scaler(settings: &Settings, limits: &Limits) -> Result<Scaler, Stopped> {
    if settings.colour != Colour::Keep {
        return scaler(settings, limits);
    }
    let Settings { input, output, .. } = *settings;
    let filter = match settings.filter {
        Filter::Bicubic if input.size != output.size => pieria_scale::Filter::Bicubic,
        _ => pieria_scale::Filter::Bilinear,
    };
    let settings = pieria_scale::Settings {
        input: input.size,
        output: output.size,
        depth: input.bit_depth,
        full_range: false,
        siting: [input.siting, output.siting].map(Siting::offset),
        filter,
        colour: pieria_scale::Colour::Hdr10,
    };
    let limits = &allowed(input.size, limits);
    let made = Scaler::threaded(&settings, Threads::default(), limits);
    Ok(made.map_err(crate::failure)?)
}

/// `limits` with room for a picture of `size`: the decoder was allowed it, so the scaler is.
fn allowed(size: [u32; 2], limits: &Limits) -> Limits {
    let [w, h] = size.map(u64::from);
    let given = 2 * (w * h + 2 * w.div_ceil(2) * h.div_ceil(2));
    Limits {
        max_allocation: limits.max_allocation.max(given),
        ..*limits
    }
}

/// The scaler that does what `settings` say.
fn scaler(settings: &Settings, limits: &Limits) -> Result<Scaler, Stopped> {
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
    let limits = &allowed(input.size, limits);
    let threads = match colour {
        Colour::Keep => {
            let processors = std::thread::available_parallelism().map_or(1, NonZeroUsize::get);
            scaling_alone(processors)
        }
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
