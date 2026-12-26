//! Pictures decoded on the processor, scaled, changed from 10 bits to 8, given another matrix and
//! tone-mapped there by `pieria-scale`, for an encoder that is there too.

use pieria_core::{Limits, Threads};
use pieria_gpu::decode::{DecodeError, Frame};
use pieria_gpu::picture::{ASSUMED_PEAK, Colour, Filter, Matrix, Settings, Siting, Transfer};
use pieria_scale::Scaler;

use super::super::run::Stopped;
use super::super::{Sink, failure};

/// The scaler, and the picture it made last.
pub(super) struct Scaling {
    limits: Limits,
    /// The settings it was made for.
    scaler: Option<(Scaler, Settings)>,
    scaled: Vec<u8>,
}

impl Scaling {
    pub(super) fn new(limits: &Limits) -> Self {
        Self {
            limits: *limits,
            scaler: None,
            scaled: Vec::new(),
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
        let written = |e: std::io::Error| Stopped::from(failure(DecodeError::Write(e.kind())));
        if settings.input == settings.output && settings.colour == Colour::Keep {
            return sink(frame).map_err(written);
        }
        if self.scaler.as_ref().is_none_or(|(_, s)| s != settings) {
            let scaler = scaler(settings, &self.limits)?;
            self.scaler = Some((scaler, *settings));
        }
        let Some((scaler, _)) = self.scaler.as_mut() else {
            return Ok(());
        };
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
