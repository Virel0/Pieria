//! Pictures decoded on the processor, scaled, changed from 10 bits to 8, given another matrix and
//! tone-mapped there by `pieria-scale`, for an encoder that is there too.

use pieria_core::{Limits, Threads};
use pieria_gpu::decode::{DecodeError, Frame};
use pieria_gpu::picture::{ASSUMED_PEAK, Colour, Filter, Matrix, Settings, Siting, Transfer};
use pieria_scale::Scaler;

use super::super::run::Stopped;
use super::super::{Sink, failure};

/// The scaler, and the picture it made last.
pub(super) struct Scaling<'g> {
    limits: Limits,
    /// The settings it was made for.
    scaler: Option<(Scaler, Settings)>,
    scaled: Vec<u8>,
    /// What pictures of Dolby Vision profile 5 are taken by, and the last one composed.
    #[cfg(feature = "dolby-vision-5")]
    pub(super) reshaping: Option<Box<dyn pieria_gpu::picture::dovi::Reshaping + 'g>>,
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
            #[cfg(feature = "dolby-vision-5")]
            reshaping: None,
            #[cfg(feature = "dolby-vision-5")]
            composed: Vec::new(),
            #[cfg(not(feature = "dolby-vision-5"))]
            of: std::marker::PhantomData,
        }
    }

    /// Hands `frame` to `sink` as `settings` say, or as it is where they change nothing. What the
    /// scaler doesn't do is refused (status 4): anything but 8 bits put out, or another range unless
    /// tone-mapped.
    pub(super) fn picture(
        &mut self,
        frame: &Frame<'_>,
        settings: &Settings,
        sink: &mut Sink<'_>,
    ) -> Result<(), Stopped> {
        #[cfg(feature = "dolby-vision-5")]
        if self.reshaping.is_some() {
            return self.reshaped(frame, settings, sink);
        }
        let written = |e: std::io::Error| Stopped::from(failure(DecodeError::Write(e.kind())));
        if settings.input == settings.output && settings.colour == Colour::Keep {
            return sink(frame).map_err(written);
        }
        let scaler = scaler_for(&mut self.scaler, settings, &self.limits)?;
        scaler
            .picture(frame.data, &mut self.scaled)
            .map_err(crate::failure)?;
        let scaled = Frame {
            size: settings.output.size,
            data: &self.scaled,
            ..*frame
        };
        sink(&scaled).map_err(written)
    }

    /// The same for a base layer of Dolby Vision profile 5, `settings` being those of the HDR10 its
    /// pass on a GPU makes of it, which must be tone-mapped. It's composed at its own size, and its
    /// colours are converted after scaling, straight to light.
    #[cfg(feature = "dolby-vision-5")]
    fn reshaped(
        &mut self,
        frame: &Frame<'_>,
        settings: &Settings,
        sink: &mut Sink<'_>,
    ) -> Result<(), Stopped> {
        let Some(reshaping) = self.reshaping.as_mut() else {
            return Ok(());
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
        quick
            .picture(frame.data, size, threads, &self.limits, &mut self.composed)
            .map_err(crate::failure)?;
        let mut settings = *settings;
        settings.input.bit_depth = composed;
        let scaler = scaler_for(&mut self.scaler, &settings, &self.limits)?;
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
        let scaled = Frame {
            size: settings.output.size,
            data: &self.scaled,
            ..*frame
        };
        let written = |e: std::io::Error| Stopped::from(failure(DecodeError::Write(e.kind())));
        sink(&scaled).map_err(written)
    }
}

/// The scaler of `held`, made anew where that is for other settings.
fn scaler_for<'s>(
    held: &'s mut Option<(Scaler, Settings)>,
    settings: &Settings,
    limits: &Limits,
) -> Result<&'s mut Scaler, Stopped> {
    let made = match held.take() {
        Some((made, s)) if s == *settings => made,
        _ => scaler(settings, limits)?,
    };
    Ok(&mut held.insert((made, *settings)).0)
}

/// The scaler that does what `settings` say.
fn scaler(settings: &Settings, limits: &Limits) -> Result<Scaler, Stopped> {
    let Settings {
        input,
        output,
        filter,
        colour,
    } = *settings;
    let refused = || {
        let why = "the processor puts out 8 bits, in the pictures' own range unless tone-mapped";
        Stopped::from(failure(DecodeError::Unsupported(why.to_owned())))
    };
    let full_range = match colour {
        Colour::ToneMap { .. } => false,
        _ => input.full_range,
    };
    if output.bit_depth != 8 || output.full_range != full_range {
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
    let threads = Threads::default();
    Ok(Scaler::threaded(&settings, threads, limits).map_err(crate::failure)?)
}

#[cfg(test)]
mod tests;
